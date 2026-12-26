//! Windows 适配层。
//!
//! 入口先设置 DPI，再做新旧版单实例检查；窗口枚举、DWM、UIA、截图等
//! 按迁移计划在 M1+ 逐步进到这里，绑定层不直接散写 Win32 调用。

#[cfg(windows)]
mod single_instance;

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
