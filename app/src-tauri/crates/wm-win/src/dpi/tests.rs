//! DPI 映射与初始化判定单测：真实系统设置只在主管隔离环境执行，
//! 这里用 fake 后端覆盖全部判定分支与清单读取的错误路径。

use std::path::PathBuf;

use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
    DPI_AWARENESS_CONTEXT_UNAWARE, DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
};

use super::manifest::decode_manifest_bytes;
use super::{ensure_and_verify_with, read_embedded_manifest, verify_exe_manifest_pm_v2};
use super::{DpiAwarenessLevel, DpiBackend, DpiInitOutcome, ManifestReadError};
use wm_core::dpi::manifest_declares_pm_v2;

const ACCESS_DENIED: u32 = 0x8007_0005;

/// 按预置 HRESULT 与回读级别替身，隔离真实 `SetProcessDpiAwarenessContext`。
struct FakeBackend {
    set_hresult: u32,
    level: DpiAwarenessLevel,
}

impl DpiBackend for FakeBackend {
    fn set_pm_v2_hresult(&self) -> u32 {
        self.set_hresult
    }

    fn current_level(&self) -> DpiAwarenessLevel {
        self.level
    }
}

fn run_fake(set_hresult: u32, level: DpiAwarenessLevel) -> super::DpiInitReport {
    ensure_and_verify_with(&FakeBackend { set_hresult, level })
}

#[test]
fn 全部已知上下文映射到对应级别() {
    use super::native::level_from_context;
    let cases = [
        (
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            DpiAwarenessLevel::PerMonitorAwareV2,
        ),
        (
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
            DpiAwarenessLevel::PerMonitorAware,
        ),
        (
            DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
            DpiAwarenessLevel::SystemAware,
        ),
        (DPI_AWARENESS_CONTEXT_UNAWARE, DpiAwarenessLevel::Unaware),
        (
            DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
            DpiAwarenessLevel::UnawareGdiScaled,
        ),
    ];
    for (context, expected) in cases {
        assert_eq!(level_from_context(context), expected);
    }
}

#[test]
fn 未知上下文一律_fail_closed() {
    use super::native::level_from_context;
    // 0x1234 不是任何已知上下文句柄，应落到 Unknown 而不是误认某一级。
    let bogus = DPI_AWARENESS_CONTEXT(std::ptr::without_provenance_mut(0x1234));
    assert_eq!(level_from_context(bogus), DpiAwarenessLevel::Unknown);
}

#[test]
fn 设置成功且回读_pm_v2_为刚配置() {
    let report = run_fake(0, DpiAwarenessLevel::PerMonitorAwareV2);
    assert_eq!(report.outcome, DpiInitOutcome::ConfiguredNow);
    assert!(report.is_pm_v2_verified());
    assert_eq!(report.set_hresult, 0);
}

#[test]
fn 同码被拒但回读_pm_v2_为已配置() {
    // 清单已声明 PMv2 时系统拒绝重复设置，靠回读才能认出这是正常态。
    let report = run_fake(ACCESS_DENIED, DpiAwarenessLevel::PerMonitorAwareV2);
    assert_eq!(report.outcome, DpiInitOutcome::AlreadyConfigured);
    assert!(report.is_pm_v2_verified());
}

#[test]
fn 同码被拒且回读非_pm_v2_为降级() {
    for level in [
        DpiAwarenessLevel::SystemAware,
        DpiAwarenessLevel::PerMonitorAware,
        DpiAwarenessLevel::Unaware,
        DpiAwarenessLevel::UnawareGdiScaled,
    ] {
        let report = run_fake(ACCESS_DENIED, level);
        assert_eq!(report.outcome, DpiInitOutcome::Degraded);
        assert!(!report.is_pm_v2_verified());
    }
    // 设置调用「成功」却回读到非 PMv2 同样是降级，不轻信成功码。
    let report = run_fake(0, DpiAwarenessLevel::Unaware);
    assert_eq!(report.outcome, DpiInitOutcome::Degraded);
}

#[test]
fn 回读未知一律失败() {
    for hresult in [0, ACCESS_DENIED] {
        let report = run_fake(hresult, DpiAwarenessLevel::Unknown);
        assert_eq!(report.outcome, DpiInitOutcome::FailedUnknown);
        assert!(!report.is_pm_v2_verified());
    }
}

#[test]
fn 清单解码剥_bom_且拒绝坏编码() {
    let xml = "<dpiAwareness>PerMonitorV2</dpiAwareness>";
    let mut bombed = vec![0xEF, 0xBB, 0xBF];
    bombed.extend_from_slice(xml.as_bytes());
    assert_eq!(
        decode_manifest_bytes(&bombed).expect("带 BOM 应可解码"),
        xml
    );
    assert_eq!(
        decode_manifest_bytes(xml.as_bytes()).expect("无 BOM 应可解码"),
        xml
    );
    let err = decode_manifest_bytes(&[0xFF, 0xFE, 0x41]).expect_err("坏 UTF-8 应被拒");
    assert_eq!(err, ManifestReadError::InvalidManifestEncoding);
    assert_eq!(err.reason_code(), "invalid_manifest_encoding");
}

fn temp_exe_path(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    std::env::temp_dir().join(format!("awm-dpi-{tag}-{}-{nanos}.exe", std::process::id()))
}

/// 错误文本不得出现临时文件的完整路径或文件名（隐私硬规则）。
fn assert_no_path_leak(err: ManifestReadError, path: &std::path::Path) {
    let text = format!("{err:?} {err} {}", err.reason_code());
    assert!(
        !text.contains(&path.to_string_lossy().into_owned()),
        "{text}"
    );
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        assert!(!text.contains(name), "{text}");
    }
}

#[test]
fn 读取缺失文件为加载失败且不泄漏路径() {
    let path = temp_exe_path("missing");
    let _ = std::fs::remove_file(&path);
    let err = read_embedded_manifest(&path).expect_err("缺失文件应失败");
    assert!(matches!(err, ManifestReadError::LoadLibraryFailed { .. }));
    assert_eq!(err.reason_code(), "load_library_failed");
    assert_no_path_leak(err, &path);

    let err = verify_exe_manifest_pm_v2(&path).expect_err("缺失文件核对应失败");
    assert_eq!(err.reason_code(), "load_library_failed");
}

#[test]
fn 嵌入_nul_路径被拒绝且不截断加载() {
    // 用真实存在的测试 exe 拼 \0evil：若静默截断，LoadLibraryExW 会成功打开它
    // 并返回清单结果，而不是 InvalidPath，所以这条能证明没有截断加载。
    let exe = std::env::current_exe().expect("当前测试进程应有路径");
    let mut poisoned = exe.as_os_str().to_os_string();
    poisoned.push("\0evil");
    let path = PathBuf::from(poisoned);
    let err = read_embedded_manifest(&path).expect_err("嵌入 NUL 应被拒绝");
    assert_eq!(err, ManifestReadError::InvalidPath);
    assert_eq!(err.reason_code(), "invalid_path");
    assert_no_path_leak(err, &path);

    let err = verify_exe_manifest_pm_v2(&path).expect_err("嵌入 NUL 核对应被拒绝");
    assert_eq!(err, ManifestReadError::InvalidPath);
}

#[test]
fn 真实测试进程清单仅为合法文本或清单缺失() {
    // cargo test 的 exe 通常无清单：允许 Ok（恰带清单）或 ManifestResourceMissing，
    // 任何其它错误都说明真实 PE 读取路径有问题；Ok 分支须与纯判定函数一致。
    let exe = std::env::current_exe().expect("当前测试进程应有路径");
    match read_embedded_manifest(&exe) {
        Ok(xml) => {
            assert_eq!(
                verify_exe_manifest_pm_v2(&exe),
                Ok(manifest_declares_pm_v2(&xml))
            );
        }
        Err(error @ ManifestReadError::ManifestResourceMissing) => {
            assert_eq!(error.reason_code(), "manifest_resource_missing");
            assert_eq!(
                verify_exe_manifest_pm_v2(&exe),
                Err(ManifestReadError::ManifestResourceMissing)
            );
        }
        Err(other) => panic!(
            "真实 PE 应仅返回清单或清单缺失，实际 {}",
            other.reason_code()
        ),
    }
}

#[test]
fn 读取非_pe_文件为加载失败且不泄漏路径() {
    let path = temp_exe_path("not-pe");
    std::fs::write(&path, b"this is not a PE file").expect("写临时文件");
    let result = read_embedded_manifest(&path);
    let _ = std::fs::remove_file(&path);
    let err = result.expect_err("非 PE 文件应失败");
    assert!(matches!(
        err,
        ManifestReadError::LoadLibraryFailed { last_error } if last_error != 0
    ));
    assert_no_path_leak(err, &path);
}
