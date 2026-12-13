//! Windows 适配层。
//!
//! 入口先设置 DPI，再做新旧版单实例检查；窗口枚举、DWM、UIA、截图等
//! 按迁移计划在 M1+ 逐步进到这里，绑定层不直接散写 Win32 调用。

#[cfg(windows)]
mod single_instance;

#[cfg(windows)]
pub mod window_snapshot;

#[cfg(windows)]
pub mod window_write;

#[cfg(windows)]
pub mod window_restore;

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
pub mod window_actions;

#[cfg(windows)]
pub use single_instance::{show_running_instance_notice, SingleInstanceGuard};

/// 在创建任何窗口前把进程设为每显示器 V2 感知。
///
/// 返回 HRESULT 的位模式（成功为 0；`error.code()` 即 HRESULT，
/// 取其 `.0` 位字段转 u32 便于写日志）。调用失败不视为致命错误：Tauri 生成的
/// 嵌入清单可能已声明每显示器 V2，此时系统拒绝重复设置，托盘空壳仍可运行，
/// 但失败的 HRESULT 会写进本机日志供真机排查。
#[cfg(windows)]
pub fn ensure_per_monitor_v2_aware() -> u32 {
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    // 必须在主线程创建窗口之前调用，且只能成功设置一次（系统约束）。
    let result =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    match result {
        Ok(()) => 0,
        Err(error) => error.code().0 as u32,
    }
}

/// 非 Windows 平台的占位实现：返回 0，让 workspace 在其他平台也能编译检查。
#[cfg(not(windows))]
pub fn ensure_per_monitor_v2_aware() -> u32 {
    0
}
