use super::{
    auto_fit_position_at, AutoFitPositionFailure, PlatformFailure, WindowWriteLogger, WriteApi,
};
use crate::elevation::{check_process_elevation, ElevationCheck};
use crate::window_snapshot::{
    read_window_snapshot, verify_window_identity, SnapshotError, WindowIdentity, WindowSnapshot,
};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    SW_RESTORE,
};
use wm_core::frame_geometry::Rect;

pub(super) struct Win32Write;

impl WriteApi for Win32Write {
    fn independent_top_level(&self, hwnd: HWND) -> Option<bool> {
        crate::auto_fit_target::query(hwnd)
    }

    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError> {
        verify_window_identity(hwnd, identity)
    }

    fn read_snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        read_window_snapshot(hwnd)
    }

    fn is_visible(&self, hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd) }.as_bool()
    }

    fn is_cloaked(&self, hwnd: HWND) -> bool {
        // cloaked 表示窗口在其它虚拟桌面或被 DWM 后台隐藏，样式上仍是可见；
        // 查不到（查询本身失败）时按未隐藏处理，身份刚复核过，后续读写
        // 失败会在结果里暴露，不因一次查询失败就误判跳过正常窗口。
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

    fn show_restore(&self, hwnd: HWND) {
        // ShowWindow 的返回值只是「此前是否可见」，GetLastError 也没有文档化
        // 的成功/失败语义，靠错误码判失败不可靠。所以这里只发起不判成败，
        // 一律交给上层重读快照：还原成普通态才算成功，仍非普通态按已改动后
        // 失败处理（旧版返回 Result 的失败分支在真实实现中永远不可达，已清理）。
        // 注意 SW_RESTORE 可能激活窗口，这与 SetWindowPos 的不激活不同。
        let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
    }

    fn check_elevation(&self, identity: &WindowIdentity) -> ElevationCheck {
        // 身份已由上层复核，令牌里的 PID 可信；只读令牌，不动任何窗口。
        check_process_elevation(identity.pid())
    }

    fn set_auto_fit_window_pos(
        &self,
        hwnd: HWND,
        outer: Rect,
        logger: &dyn WindowWriteLogger,
    ) -> Result<(), AutoFitPositionFailure> {
        auto_fit_position_at(logger, crate::window_actions::monotonic_ms(), || {
            self.set_window_pos(hwnd, outer)
        })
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
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
        };
        result.map_err(|_| PlatformFailure {
            api: "SetWindowPos",
            last_error: unsafe { GetLastError() }.0,
        })
    }
}
