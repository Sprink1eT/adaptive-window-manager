//! 本地短期桌面几何快照。只读前台显示器及可见窗口矩形。
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetShellWindow, IsIconic,
};
use wm_core::frame_geometry::Rect;
use wm_core::layout::new_window::intersection;

use super::native::{top_level_windows_checked, NativeObservationApi};
use super::ObservationApi;
use crate::monitor::{window_monitor_info, MonitorInfo};
use crate::window_actions::is_current_thread_pm_v2;
use crate::window_snapshot::{read_window_snapshot, WindowIdentity};

#[derive(Clone, PartialEq, Eq)]
pub struct DesktopGeometry {
    pub monitor: MonitorInfo,
    obstacles: Vec<(usize, Rect)>,
}

impl DesktopGeometry {
    /// 两份安静期采样应一致，随后才可在后台准备候选。
    pub fn capture_idle() -> Option<Self> {
        let api = NativeObservationApi;
        let age = (api.tick_ms() as u32).wrapping_sub(api.last_input_tick()?);
        if age < 150 {
            return None;
        }
        Self::capture(None)
    }

    /// 复核仍在本工作屏，且从缓存源起除了新窗以外没有窗口遮挡变化。
    pub fn matches(&self, new_window: &WindowIdentity) -> bool {
        Self::capture(Some(new_window)).as_ref() == Some(self)
    }

    pub fn obstacles(&self) -> impl Iterator<Item = Rect> + '_ {
        self.obstacles.iter().map(|(_, rect)| *rect)
    }

    fn capture(exclude: Option<&WindowIdentity>) -> Option<Self> {
        if !is_current_thread_pm_v2() {
            return None;
        }
        let api = NativeObservationApi;
        let active = unsafe { GetForegroundWindow() };
        let identity = read_window_snapshot(active).ok()?.identity;
        if api.gui_signals(active)?.in_move_size {
            return None;
        }
        let monitor = window_monitor_info(active, &identity).ok()?;
        monitor.dpi?;
        let shell = unsafe { GetShellWindow() };
        let shell_pid = api.owner_pid(shell);
        let mut obstacles = Vec::new();
        for hwnd in top_level_windows_checked()? {
            if exclude.is_some_and(|window| window.hwnd() == hwnd)
                || !api.is_visible(hwnd)
                || unsafe { IsIconic(hwnd) }.as_bool()
                || is_shell_background(hwnd, shell, shell_pid)
                || api.is_cloaked(hwnd)?
            {
                continue;
            }
            if let Some(rect) = window_frame(hwnd)
                .ok()?
                .and_then(|frame| intersection(frame, monitor.work_area))
            {
                if obstacles.len() == 128 {
                    return None;
                }
                obstacles.push((hwnd.0 as usize, rect));
            }
        }
        if unsafe { GetForegroundWindow() } != active {
            return None;
        }
        obstacles.sort_unstable_by_key(|(handle, _)| *handle);
        Some(Self { monitor, obstacles })
    }
}

fn is_shell_background(hwnd: HWND, shell: HWND, shell_pid: u32) -> bool {
    if hwnd == shell {
        return true;
    }
    if shell_pid == 0 || NativeObservationApi.owner_pid(hwnd) != shell_pid {
        return false;
    }
    let mut class = [0u16; 16];
    let len = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    ["Progman", "WorkerW"]
        .into_iter()
        .any(|name| len == name.len() && class[..len].iter().copied().eq(name.encode_utf16()))
}

fn window_frame(hwnd: HWND) -> Result<Option<Rect>, ()> {
    let mut frame = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut frame).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .map_err(|_| ())?;
    let width = frame.right.checked_sub(frame.left).ok_or(())?;
    let height = frame.bottom.checked_sub(frame.top).ok_or(())?;
    Ok((width > 0 && height > 0).then_some(Rect {
        x: frame.left,
        y: frame.top,
        width,
        height,
    }))
}
