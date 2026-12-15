use super::RestoreApi;
use crate::elevation::{check_identity_elevation, ElevationCheck};
use crate::window_snapshot::{
    read_window_snapshot, verify_window_identity, SnapshotError, WindowIdentity, WindowPlacement,
    WindowSnapshot,
};
use crate::window_write::{
    write_window_rect, write_window_rect_no_restore, PlatformFailure, WindowWriteLogger,
    WriteOutcome,
};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, SetWindowPlacement, WINDOWPLACEMENT, WINDOWPLACEMENT_FLAGS,
};
use wm_core::frame_geometry::Rect;

pub(super) struct Win32Restore;

impl RestoreApi for Win32Restore {
    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError> {
        verify_window_identity(hwnd, identity)
    }

    fn read_snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        read_window_snapshot(hwnd)
    }

    fn check_elevation(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Result<ElevationCheck, SnapshotError> {
        check_identity_elevation(hwnd, identity)
    }

    fn is_visible(&self, hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd) }.as_bool()
    }

    fn is_cloaked(&self, hwnd: HWND) -> bool {
        // 与写入路径同一语义：查询失败按未隐藏，后续读写失败会在结果里暴露。
        let mut cloaked: u32 = 0;
        let result = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                std::ptr::from_mut(&mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        result.is_ok() && cloaked != 0
    }

    fn write_rect(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
        target: Rect,
        logger: &dyn WindowWriteLogger,
    ) -> WriteOutcome {
        write_window_rect(hwnd, identity, target, logger)
    }

    fn write_rect_no_restore(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
        target: Rect,
        logger: &dyn WindowWriteLogger,
    ) -> WriteOutcome {
        write_window_rect_no_restore(hwnd, identity, target, logger)
    }

    fn set_placement(
        &self,
        hwnd: HWND,
        placement: &WindowPlacement,
    ) -> Result<(), PlatformFailure> {
        // 原样保留写前快照的 flags/showCmd/min/max/normal_rect（任务 83b 契约），
        // 调用前清零 last error，保证失败码是本次调用紧后的码。
        let native = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            flags: WINDOWPLACEMENT_FLAGS(placement.flags),
            showCmd: placement.show_cmd,
            ptMinPosition: windows::Win32::Foundation::POINT {
                x: placement.min_pos[0],
                y: placement.min_pos[1],
            },
            ptMaxPosition: windows::Win32::Foundation::POINT {
                x: placement.max_pos[0],
                y: placement.max_pos[1],
            },
            rcNormalPosition: windows::Win32::Foundation::RECT {
                left: placement.normal_rect[0],
                top: placement.normal_rect[1],
                right: placement.normal_rect[2],
                bottom: placement.normal_rect[3],
            },
        };
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            SetWindowPlacement(hwnd, std::ptr::addr_of!(native))
        };
        result.map_err(|_| PlatformFailure {
            api: "SetWindowPlacement",
            last_error: unsafe { GetLastError() }.0,
        })
    }
}
