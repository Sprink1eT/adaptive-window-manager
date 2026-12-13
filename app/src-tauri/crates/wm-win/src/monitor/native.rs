use super::{rect_from_work_area_edges, MonitorApi, MonitorError};
use crate::window_snapshot::{verify_window_identity, SnapshotError, WindowIdentity};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use wm_core::frame_geometry::Rect;

pub(super) struct Win32Monitor;

impl MonitorApi for Win32Monitor {
    fn is_pm_v2(&self) -> bool {
        unsafe {
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
            .as_bool()
        }
    }

    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError> {
        verify_window_identity(hwnd, identity)
    }

    fn work_area(&self, hwnd: HWND) -> Result<Rect, MonitorError> {
        // 窗口跨多屏时以其所属（最近）显示器为准，与任务书指定的
        // MONITOR_DEFAULTTONEAREST 语义一致。
        let monitor = unsafe {
            SetLastError(ERROR_SUCCESS);
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        };
        if monitor.0.is_null() {
            return Err(MonitorError::ApiFailure {
                api: "MonitorFromWindow",
                last_error: unsafe { GetLastError() }.0,
            });
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let ok = unsafe {
            SetLastError(ERROR_SUCCESS);
            GetMonitorInfoW(monitor, &mut info)
        }
        .as_bool();
        if !ok {
            return Err(MonitorError::ApiFailure {
                api: "GetMonitorInfoW",
                last_error: unsafe { GetLastError() }.0,
            });
        }
        let work = info.rcWork;
        rect_from_work_area_edges([work.left, work.top, work.right, work.bottom])
    }
}
