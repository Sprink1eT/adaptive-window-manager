//! Windows 适配层。
//!
//! 入口先设置 DPI，再做新旧版单实例检查；窗口枚举、DWM、UIA、截图等
//! 按迁移计划在 M1+ 逐步进到这里，绑定层不直接散写 Win32 调用。

#[cfg(windows)]
mod single_instance;
#[cfg(windows)]
mod win32_common;

/// 查询 DWM `DWMWA_CLOAKED` 状态：查询失败返回 `None`，由各调用方显式决定
/// fail-closed 或 fail-open 策略，避免各模块重复实现且语义漂移。
#[cfg(windows)]
pub(crate) fn window_cloaked(hwnd: windows::Win32::Foundation::HWND) -> Option<bool> {
    let mut cloaked: u32 = 0;
    let result = unsafe {
        windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,
            std::ptr::from_mut(&mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    result.ok().map(|()| cloaked != 0)
}

/// 绑定已在失败时捕获错误。只解包 Win32 来源的 HRESULT，其余保留原码（含无码的 0）。
#[cfg(windows)]
fn win32_error_code(error: windows::core::Error) -> u32 {
    windows::Win32::Foundation::WIN32_ERROR::from_error(&error)
        .map_or(error.code().0 as u32, |code| code.0)
}

#[cfg(windows)]
#[test]
fn captured_errors_preserve_win32_codes_and_unrelated_hresult_values() {
    use windows::core::{Error, HRESULT};
    for code in [5, 87, 122, 1409] {
        let error = Error::from_hresult(HRESULT::from_win32(code));
        assert_eq!(win32_error_code(error), code);
    }
    // 低位恰好是 5，也不能将其他来源的错误判成拒绝访问。
    let other = 0x8004_0005u32;
    assert_eq!(
        win32_error_code(Error::from_hresult(HRESULT(other as i32))),
        other
    );
    assert_eq!(win32_error_code(Error::empty()), 0);
}

/// PMv2 初始化核验与嵌入清单核对；非 Windows 平台不编译本模块（无平台依赖可替身）。
#[cfg(windows)]
pub mod dpi;

#[cfg(windows)]
pub mod window_snapshot;

#[cfg(windows)]
pub mod window_write;

#[cfg(windows)]
pub mod window_restore;

#[cfg(windows)]
mod auto_fit_target;
/// 只读窗口观察：新窗识别、手动调整结束与交互/来源冲突判定（#167）。
#[cfg(windows)]
pub mod window_observation;

#[cfg(windows)]
pub mod process_privacy;

/// 这两个共享宿主的进程名不能证明窗口对应的应用，旧授权也不能沿用。
#[cfg(any(windows, test))]
fn is_shared_app_host(basename: &str) -> bool {
    basename.eq_ignore_ascii_case("applicationframehost.exe")
        || basename.eq_ignore_ascii_case("wwahost.exe")
}

#[cfg(windows)]
pub mod monitor;

/// 开机自启：HKCU Run 注册表读写与系统禁用态识别。
#[cfg(windows)]
pub mod autostart;

#[cfg(windows)]
pub mod elevation;

#[cfg(windows)]
pub mod hotkey;

#[cfg(windows)]
pub mod selection;

#[cfg(any(windows, test))]
pub mod smart_tray;

pub mod tray_session;

#[cfg(windows)]
pub mod window_actions;

/// 不激活浮层窗显示/隐藏（#170 提示窗托管）：样式标记与不激活 SetWindowPos。
#[cfg(windows)]
pub mod window_overlay;

#[cfg(windows)]
pub use single_instance::{show_running_instance_notice, SingleInstanceGuard};

/// DPI 核验的便利符号转发到 `dpi` 子模块，避免调用方改动既有导入路径。
#[cfg(windows)]
pub use dpi::{
    current_thread_dpi_awareness, ensure_and_verify_pm_v2, read_embedded_manifest,
    verify_exe_manifest_pm_v2, DpiAwarenessLevel, DpiInitOutcome, DpiInitReport, ManifestReadError,
};

/// 在创建任何窗口前把进程设为每显示器 V2 感知。
///
/// 返回 HRESULT 的位模式（成功为 0；`error.code()` 即 HRESULT，
/// 取其 `.0` 位字段转 u32 便于写日志）。调用失败不视为致命错误：Tauri 生成的
/// 嵌入清单可能已声明每显示器 V2，此时系统拒绝重复设置，托盘空壳仍可运行，
/// 但失败的 HRESULT 会写进本机日志供真机排查。
#[cfg(windows)]
pub fn ensure_per_monitor_v2_aware() -> u32 {
    // 必须在主线程创建窗口之前调用，且只能成功设置一次（系统约束）；
    // 合同不变（只回 HRESULT 位模式），内部改走带回读的核验实现，
    // 这样旧调用方与新 `ensure_and_verify_pm_v2` 不会两套语义。
    dpi::ensure_and_verify_pm_v2().set_hresult
}

/// 非 Windows 平台的占位实现：返回 0，让 workspace 在其他平台也能编译检查。
#[cfg(not(windows))]
pub fn ensure_per_monitor_v2_aware() -> u32 {
    0
}
