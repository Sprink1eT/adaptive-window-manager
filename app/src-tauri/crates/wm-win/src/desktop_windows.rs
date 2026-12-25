//! 桌面只读可见独立顶层窗枚举（001-A 空间判断专用）。
//!
//! 只读取几何、显示状态与显示器键，绝不读取窗口标题、进程路径或暴露裸句柄。
//! 枚举或核实过程中任何无法确认的可见独立顶层窗一律 Fail-Closed 返回 `None`，
//! 避免把不可读窗口误判为“桌面空闲”而错摆新窗。

use windows::Win32::Foundation::{SetLastError, BOOL, ERROR_SUCCESS, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetDesktopWindow, GetShellWindow, GetWindowThreadProcessId,
    IsWindow, IsWindowVisible,
};
use wm_core::auto_fit_policy::DisplayState;
use wm_core::frame_geometry::Rect;

use crate::monitor::{window_monitor_info, MonitorError, MonitorInfo};
use crate::window_actions::is_current_thread_pm_v2;
use crate::window_snapshot::{
    read_window_snapshot, FrameSource, SnapshotError, WindowFrame, WindowIdentity, WindowSnapshot,
    WindowState,
};

/// 桌面只读可见独立顶层窗摘要（001-A 空间判断专用：无标题/无路径/无句柄暴露）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopWindowSnapshot {
    pub identity: WindowIdentity,
    pub monitor_key: String,
    pub work_area: Rect,
    pub visible_frame: Rect,
    pub display_state: DisplayState,
}

/// 仅接受 DWM 可见框且四边不可见边距非负的快照；外框回退或异常边距一律拒绝（Fail-Closed）。
pub fn snapshot_has_trusted_dwm_frame(snapshot: &WindowSnapshot) -> bool {
    match snapshot.frame {
        WindowFrame::Current(bounds) => {
            bounds.source == FrameSource::Dwm
                && [
                    bounds.margins.left,
                    bounds.margins.top,
                    bounds.margins.right,
                    bounds.margins.bottom,
                ]
                .into_iter()
                .all(|v| v >= 0)
        }
        WindowFrame::Minimized { .. } => false,
    }
}

/// 只读枚举桌面上可见、未遮蔽、未最小化的独立顶层普通窗（不含自身进程与系统壳桌面窗）。
/// 返回 `None` 表示当前线程非 PMv2 或枚举/核实过程中存在不可确认的可见顶层窗（Fail-Closed）。
pub fn enumerate_desktop_windows() -> Option<Vec<DesktopWindowSnapshot>> {
    enumerate_desktop_windows_with(&Win32DesktopWindowApi)
}

trait DesktopWindowApi {
    fn is_pm_v2(&self) -> bool;
    fn enum_top_level_windows(&self) -> Option<Vec<HWND>>;
    fn self_pid(&self) -> u32;
    fn is_desktop_or_shell_window(&self, hwnd: HWND) -> bool;
    fn window_pid(&self, hwnd: HWND) -> Option<u32>;
    fn is_visible(&self, hwnd: HWND) -> bool;
    fn is_cloaked(&self, hwnd: HWND) -> Option<bool>;
    fn is_window(&self, hwnd: HWND) -> bool;
    fn is_independent_regular(&self, hwnd: HWND) -> Option<bool>;
    fn read_snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError>;
    fn monitor_info(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Result<MonitorInfo, MonitorError>;
}

/// 系统壳桌面窗类名判定：
/// - `Progman` 是桌面壁纸与图标宿主窗口，在部分环境未必与 `GetShellWindow()` 完全重合；
/// - `WorkerW` 是资源管理器创建的壁纸分层或桌面辅助窗，并非用户应用窗口；
/// - `Shell_TrayWnd` / `Shell_SecondaryTrayWnd` 是主副屏任务栏，显式排除以避免依赖扩展样式。
///
/// 仅比对 Win32 类名（绝不读标题或硬编码应用名）。
fn is_shell_desktop_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

fn enumerate_desktop_windows_with(
    api: &impl DesktopWindowApi,
) -> Option<Vec<DesktopWindowSnapshot>> {
    if !api.is_pm_v2() {
        return None;
    }
    let handles = api.enum_top_level_windows()?;
    let self_pid = api.self_pid();
    let mut result = Vec::new();

    for hwnd in handles {
        if api.is_desktop_or_shell_window(hwnd) {
            continue;
        }
        let pid = match api.window_pid(hwnd) {
            Some(pid) => pid,
            None if !api.is_window(hwnd) => continue,
            None => return None,
        };
        if pid == self_pid {
            continue;
        }
        if !api.is_visible(hwnd) {
            continue;
        }
        match api.is_cloaked(hwnd) {
            Some(true) => continue,
            Some(false) => {}
            None if !api.is_window(hwnd) => continue,
            None => return None,
        }
        match api.is_independent_regular(hwnd) {
            Some(false) => continue,
            Some(true) => {}
            None if !api.is_window(hwnd) => continue,
            None => return None,
        }
        let snapshot = match api.read_snapshot(hwnd) {
            Ok(snapshot) => snapshot,
            Err(SnapshotError::WindowGone) => continue,
            Err(_) => return None,
        };
        let display_state = match snapshot.state {
            WindowState::Minimized => continue,
            WindowState::Normal => DisplayState::Normal,
            WindowState::Maximized => DisplayState::Maximized,
        };
        if !snapshot_has_trusted_dwm_frame(&snapshot) {
            return None;
        }
        let visible_frame = match snapshot.frame {
            WindowFrame::Current(bounds) => bounds.visible,
            WindowFrame::Minimized { .. } => return None,
        };
        let monitor = match api.monitor_info(hwnd, &snapshot.identity) {
            Ok(info) => info,
            Err(MonitorError::WindowGone) => continue,
            Err(_) => return None,
        };
        result.push(DesktopWindowSnapshot {
            identity: snapshot.identity,
            monitor_key: monitor.monitor_key,
            work_area: monitor.work_area,
            visible_frame,
            display_state,
        });
    }

    Some(result)
}

struct Win32DesktopWindowApi;

impl DesktopWindowApi for Win32DesktopWindowApi {
    fn is_pm_v2(&self) -> bool {
        is_current_thread_pm_v2()
    }

    fn enum_top_level_windows(&self) -> Option<Vec<HWND>> {
        unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let list = unsafe { &mut *(lparam.0 as *mut Vec<usize>) };
            list.push(hwnd.0 as usize);
            BOOL(1)
        }
        let mut raw_handles: Vec<usize> = Vec::new();
        let status = unsafe {
            EnumWindows(
                Some(collect),
                LPARAM(std::ptr::from_mut(&mut raw_handles) as isize),
            )
        };
        if status.is_err() {
            return None;
        }
        Some(
            raw_handles
                .into_iter()
                .map(|raw| HWND(raw as *mut std::ffi::c_void))
                .collect(),
        )
    }

    fn self_pid(&self) -> u32 {
        std::process::id()
    }

    fn is_desktop_or_shell_window(&self, hwnd: HWND) -> bool {
        if hwnd == unsafe { GetDesktopWindow() } || hwnd == unsafe { GetShellWindow() } {
            return true;
        }
        // 只用固定栈缓冲读 Win32 类名（足以容纳 Progman/WorkerW），绝不读窗口标题。
        let mut buf = [0u16; 32];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len <= 0 {
            return false;
        }
        let class_name = String::from_utf16_lossy(&buf[..len as usize]);
        is_shell_desktop_class(&class_name)
    }

    fn window_pid(&self, hwnd: HWND) -> Option<u32> {
        let mut pid = 0u32;
        let tid = unsafe {
            SetLastError(ERROR_SUCCESS);
            GetWindowThreadProcessId(hwnd, Some(&mut pid))
        };
        (tid != 0 && pid != 0).then_some(pid)
    }

    fn is_visible(&self, hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd) }.as_bool()
    }

    fn is_cloaked(&self, hwnd: HWND) -> Option<bool> {
        let mut cloaked: u32 = 0;
        let status = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                std::ptr::from_mut(&mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        status.ok().map(|()| cloaked != 0)
    }

    fn is_window(&self, hwnd: HWND) -> bool {
        unsafe { IsWindow(hwnd) }.as_bool()
    }

    fn is_independent_regular(&self, hwnd: HWND) -> Option<bool> {
        crate::auto_fit_target::query(hwnd)
    }

    fn read_snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        read_window_snapshot(hwnd)
    }

    fn monitor_info(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Result<MonitorInfo, MonitorError> {
        window_monitor_info(hwnd, identity)
    }
}

#[cfg(test)]
#[path = "desktop_windows_tests.rs"]
mod tests;
