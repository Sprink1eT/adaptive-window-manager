use super::{PlatformFailure, WriteApi};
use crate::window_snapshot::{
    read_window_snapshot, verify_window_identity, SnapshotError, WindowIdentity, WindowSnapshot,
};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER, SW_RESTORE,
};
use wm_core::frame_geometry::Rect;

pub(super) struct Win32Write;

impl WriteApi for Win32Write {
    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError> {
        verify_window_identity(hwnd, identity)
    }

    fn read_snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        read_window_snapshot(hwnd)
    }

    fn is_visible(&self, hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd) }.as_bool()
    }

    fn show_restore(&self, hwnd: HWND) -> Result<(), PlatformFailure> {
        // ShowWindow 的返回值是「此前是否可见」，不是成功标志，所以不能拿它判成败；
        // 改为先清零错误码，调用后有码才算失败。还原是否真的生效，
        // 由上层重读快照确认状态，返回值不可信时状态闸口会拦下。
        unsafe {
            SetLastError(ERROR_SUCCESS);
            let _previous_visible = ShowWindow(hwnd, SW_RESTORE);
            let last_error = GetLastError().0;
            if last_error != 0 {
                return Err(PlatformFailure {
                    api: "ShowWindow",
                    last_error,
                });
            }
        }
        Ok(())
    }

    fn set_window_pos(&self, hwnd: HWND, outer: Rect) -> Result<(), PlatformFailure> {
        // 外框已由 74 纯几何把目标可见边框补偿好；标志与旧版一致：
        // 不改 Z 序、不激活，避免写入抢焦点。失败时取调用紧后的错误码。
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            SetWindowPos(
                hwnd,
                None,
                outer.x,
                outer.y,
                outer.width,
                outer.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        result.map_err(|_| PlatformFailure {
            api: "SetWindowPos",
            last_error: unsafe { GetLastError() }.0,
        })
    }
}
