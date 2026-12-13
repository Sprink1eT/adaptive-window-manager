//! PMv2 初始化核验与嵌入清单核对（任务 84a）。
//!
//! 为什么必须回读级别：清单已声明 PMv2 与兼容性垫片锁定非 PMv2
//! 都可能让 `SetProcessDpiAwarenessContext` 返回 `0x80070005`，单看
//! HRESULT 分不出「已配置」与「已降级」；判定细节在 `wm_core::dpi`
//! 的纯函数里，本模块只把真实系统调用结果喂给它。

mod manifest;
mod native;
#[cfg(test)]
mod tests;

use std::fmt;
use std::path::Path;

use native::Win32DpiBackend;
use wm_core::dpi::{evaluate_dpi_init, manifest_declares_pm_v2};

/// 复用纯逻辑层的级别与报告类型，方便调用方只依赖 `wm_win::dpi` 一处。
pub use wm_core::dpi::{DpiAwarenessLevel, DpiInitOutcome, DpiInitReport};

/// 读取嵌入清单失败的结构化结论；不保存路径，避免日志泄漏完整路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestReadError {
    /// 路径含嵌入 NUL，传给 Win32 会被静默截断，故直接拒绝（不回显路径）。
    InvalidPath,
    /// `LoadLibraryExW` 拒绝打开文件（如不存在或不是 PE）。
    LoadLibraryFailed { last_error: u32 },
    /// 文件可打开，但没有 `RT_MANIFEST` 资源。
    ManifestResourceMissing,
    /// 资源存在但字节数为 0，无清单可核对，按错误处理。
    ManifestResourceEmpty,
    /// 资源存在但系统调用取不到内容。
    ResourceAccessFailed { api: &'static str, last_error: u32 },
    /// 清单字节不是合法 UTF-8（剥 BOM 后仍无法解码）。
    InvalidManifestEncoding,
}

impl ManifestReadError {
    /// 稳定蛇形码，供日志字段使用；不含路径或文件名。
    pub fn reason_code(&self) -> &'static str {
        match self {
            Self::InvalidPath => "invalid_path",
            Self::LoadLibraryFailed { .. } => "load_library_failed",
            Self::ManifestResourceMissing => "manifest_resource_missing",
            Self::ManifestResourceEmpty => "manifest_resource_empty",
            Self::ResourceAccessFailed { .. } => "resource_access_failed",
            Self::InvalidManifestEncoding => "invalid_manifest_encoding",
        }
    }
}

impl fmt::Display for ManifestReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath => formatter.write_str("invalid_path"),
            Self::LoadLibraryFailed { last_error } => {
                write!(formatter, "load_library_failed last_error={last_error}")
            }
            Self::ManifestResourceMissing => formatter.write_str("manifest_resource_missing"),
            Self::ManifestResourceEmpty => formatter.write_str("manifest_resource_empty"),
            Self::ResourceAccessFailed { api, last_error } => {
                write!(formatter, "{api} failed last_error={last_error}")
            }
            Self::InvalidManifestEncoding => formatter.write_str("invalid_manifest_encoding"),
        }
    }
}

impl std::error::Error for ManifestReadError {}

/// 平台操作面；真实实现见 `native`，单测用 fake 后端锁住判定分支。
pub(crate) trait DpiBackend {
    /// 调用 `SetProcessDpiAwarenessContext(PMv2)` 并回传 HRESULT 位模式。
    fn set_pm_v2_hresult(&self) -> u32;
    /// 回读当前调用线程的实际 DPI 感知级别。
    fn current_level(&self) -> DpiAwarenessLevel;
}

/// 查询当前线程的实际 DPI 感知级别；未知上下文按 Fail-Closed 返回 `Unknown`。
pub fn current_thread_dpi_awareness() -> DpiAwarenessLevel {
    Win32DpiBackend.current_level()
}

/// 设置进程为 PMv2 后立即回读本线程级别并给出结构化核验报告。
///
/// 必须在创建任何窗口前调用；回读与设置紧邻，中间不做其他系统调用，
/// 避免别的线程或垫片在此期间改变状态。
pub fn ensure_and_verify_pm_v2() -> DpiInitReport {
    ensure_and_verify_with(&Win32DpiBackend)
}

pub(crate) fn ensure_and_verify_with(backend: &impl DpiBackend) -> DpiInitReport {
    let set_hresult = backend.set_pm_v2_hresult();
    let actual_level = backend.current_level();
    evaluate_dpi_init(set_hresult, actual_level)
}

/// 只读提取指定 exe 的 `RT_MANIFEST` 资源文本（剥可选 UTF-8 BOM）。
///
/// 以数据文件方式加载、不执行目标文件；读完即释放模块句柄。
/// 错误不含完整路径，调用方打印时也不要补路径。
pub fn read_embedded_manifest(exe_path: &Path) -> Result<String, ManifestReadError> {
    manifest::read_embedded_manifest(exe_path)
}

/// 指定 exe 的嵌入清单是否真实声明 `PerMonitorV2`。
pub fn verify_exe_manifest_pm_v2(exe_path: &Path) -> Result<bool, ManifestReadError> {
    let manifest_xml = read_embedded_manifest(exe_path)?;
    Ok(manifest_declares_pm_v2(&manifest_xml))
}
