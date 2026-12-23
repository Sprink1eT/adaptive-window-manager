use super::{ArrangeError, Desktop, Selection};
use crate::elevation::ElevationCheck;
use crate::monitor::MonitorInfo;
use crate::process_privacy::PrivacyCheckVerdict;
use crate::window_actions::{
    check_snapshot_elevation, check_snapshot_privacy, restore_snapshot_no_restore,
    snapshot_for_identity, snapshot_monitor_info, write_snapshot_rect_no_restore,
};
use crate::window_observation::ForegroundSource;
use crate::window_restore::{RestoreFailureReason, RestoreOutcome, WindowRestoreLogger};
use crate::window_snapshot::{
    verify_window_identity, FrameSource, WindowFrame, WindowIdentity, WindowSnapshot, WindowState,
};
use crate::window_write::{
    WindowWriteLogEntry, WindowWriteLogger, WriteOutcome, WriteRejectReason,
};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetDpiForWindow, GetWindowDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetGUIThreadInfo, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible,
    SendMessageTimeoutW, GUITHREADINFO, GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE,
    GUI_SYSTEMMENUMODE, GWL_STYLE, MINMAXINFO, SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT,
    WM_GETMINMAXINFO, WS_THICKFRAME,
};
use wm_core::frame_geometry::Rect;
use wm_core::layout::Size;

pub(super) struct Windows<'a> {
    apps: &'a [String],
    write_logger: Option<&'a dyn WindowWriteLogger>,
    restore_logger: Option<&'a dyn WindowRestoreLogger>,
}

impl<'a> Windows<'a> {
    pub(super) fn read_only(apps: &'a [String]) -> Self {
        Self {
            apps,
            write_logger: None,
            restore_logger: None,
        }
    }

    pub(super) fn with_loggers(
        apps: &'a [String],
        write_logger: &'a dyn WindowWriteLogger,
        restore_logger: &'a dyn WindowRestoreLogger,
    ) -> Self {
        Self {
            apps,
            write_logger: Some(write_logger),
            restore_logger: Some(restore_logger),
        }
    }
}

impl Desktop for Windows<'_> {
    fn snapshot(
        &self,
        (instance, identity): Selection,
    ) -> Result<(WindowSnapshot, Rect), ArrangeError> {
        let snapshot = snapshot_for_identity(&identity).map_err(ArrangeError::Snapshot)?;
        let visible =
            permitted(&snapshot, self.apps).ok_or(ArrangeError::Ineligible(instance.window_id))?;
        Ok((snapshot, visible))
    }

    fn monitor(&self, snapshot: &WindowSnapshot) -> Result<MonitorInfo, ArrangeError> {
        snapshot_monitor_info(snapshot).map_err(ArrangeError::Monitor)
    }

    fn minimum(&self, snapshot: &WindowSnapshot, monitor: &MonitorInfo) -> Option<Size> {
        let visible = permitted(snapshot, self.apps)?;
        let identity = snapshot.identity;
        let hwnd = identity.hwnd();
        let WindowFrame::Current(frame) = snapshot.frame else {
            return None;
        };
        let dpi = u32::try_from(monitor.dpi?).ok()?;
        let resize_style = unsafe {
            SetLastError(ERROR_SUCCESS);
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            (style != 0 || GetLastError() == ERROR_SUCCESS) && (style as u32 & WS_THICKFRAME.0 != 0)
        };
        if !resize_style || dpi == 0 || snapshot_monitor_info(snapshot).ok()? != *monitor {
            return None;
        }
        if !unsafe {
            AreDpiAwarenessContextsEqual(
                GetWindowDpiAwarenessContext(hwnd),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
        }
        .as_bool()
            || unsafe { GetDpiForWindow(hwnd) } != dpi
        {
            return None;
        }
        verify_window_identity(hwnd, &identity).ok()?;
        // WM_GETMINMAXINFO 是由系统封送的消息。零初值只采信应用明确填入的值。
        // 有界同步查询；不探测移动或缩放，不采用默认屏幕最小尺寸猜测应用下限。
        let mut info = MINMAXINFO::default();
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETMINMAXINFO,
                WPARAM(0),
                LPARAM(std::ptr::from_mut(&mut info) as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                40,
                None,
            )
        };
        if sent.0 == 0
            || snapshot_for_identity(&identity).ok()? != *snapshot
            || unsafe { GetDpiForWindow(hwnd) } != dpi
        {
            return None;
        }
        let width = info
            .ptMinTrackSize
            .x
            .checked_sub(frame.margins.left)?
            .checked_sub(frame.margins.right)?;
        let height = info
            .ptMinTrackSize
            .y
            .checked_sub(frame.margins.top)?
            .checked_sub(frame.margins.bottom)?;
        (width > 0 && width <= visible.width && height > 0 && height <= visible.height)
            .then_some(Size { width, height })
    }

    fn write(&self, snapshot: &WindowSnapshot, target: Rect) -> WriteOutcome {
        let Some(logger) = self.write_logger else {
            return WriteOutcome::Rejected {
                reason: WriteRejectReason::UnverifiedTopLevel,
            };
        };
        write_snapshot_rect_no_restore(
            snapshot,
            target,
            &PositionGuard {
                apps: self.apps,
                logger,
                expected: Some(snapshot),
            },
        )
    }

    fn restore(&self, snapshot: &WindowSnapshot, actual: Rect) -> RestoreOutcome {
        let (Some(write), Some(restore)) = (self.write_logger, self.restore_logger) else {
            return RestoreOutcome::Failed {
                reason: RestoreFailureReason::StateMismatch,
            };
        };
        let Some(current) = snapshot_for_identity(&snapshot.identity)
            .ok()
            .filter(|current| permitted(current, self.apps) == Some(actual))
        else {
            return RestoreOutcome::Failed {
                reason: RestoreFailureReason::StateMismatch,
            };
        };
        restore_snapshot_no_restore(
            snapshot,
            &PositionGuard {
                apps: self.apps,
                logger: write,
                expected: Some(&current),
            },
            restore,
        )
    }
}

struct PositionGuard<'a> {
    apps: &'a [String],
    logger: &'a dyn WindowWriteLogger,
    expected: Option<&'a WindowSnapshot>,
}

impl WindowWriteLogger for PositionGuard<'_> {
    fn record_window_write(&self, entry: &WindowWriteLogEntry) {
        self.logger.record_window_write(entry);
    }

    fn before_position_attempt(&self, identity: &WindowIdentity) -> bool {
        snapshot_for_identity(identity)
            .ok()
            .is_some_and(|snapshot| {
                self.expected.is_none_or(|expected| *expected == snapshot)
                    && permitted(&snapshot, self.apps).is_some()
            })
            && self.logger.before_position_attempt(identity)
    }
}

fn permitted(snapshot: &WindowSnapshot, apps: &[String]) -> Option<Rect> {
    let WindowFrame::Current(frame) = snapshot.frame else {
        return None;
    };
    let margins = frame.margins;
    if snapshot.state != WindowState::Normal
        || frame.source != FrameSource::Dwm
        || [margins.left, margins.top, margins.right, margins.bottom]
            .into_iter()
            .any(|v| v < 0)
    {
        return None;
    }

    let identity = snapshot.identity;
    let hwnd = identity.hwnd();
    let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if identity.pid() == std::process::id()
        || !identity.matches_thread(tid)
        || ForegroundSource::excluded_surface(hwnd, tid)
        || crate::auto_fit_target::query(hwnd) != Some(true)
        || check_snapshot_privacy(snapshot, apps) != PrivacyCheckVerdict::Allowed
        || check_snapshot_elevation(snapshot) != ElevationCheck::Writable
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
    {
        return None;
    }

    let mut cloaked = 0u32;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            std::ptr::from_mut(&mut cloaked).cast(),
            std::mem::size_of_val(&cloaked) as u32,
        )
    }
    .ok()?;
    if cloaked != 0 {
        return None;
    }

    if !interaction_idle(&identity) {
        return None;
    }
    verify_window_identity(hwnd, &identity).ok()?;
    Some(frame.visible)
}

pub fn interaction_idle(identity: &WindowIdentity) -> bool {
    let tid = unsafe { GetWindowThreadProcessId(identity.hwnd(), None) };
    if tid == 0 || !identity.matches_thread(tid) {
        return false;
    }
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(tid, &mut gui) }.is_ok() && idle_flags(&gui)
}

fn idle_flags(gui: &GUITHREADINFO) -> bool {
    let busy = GUI_INMOVESIZE | GUI_INMENUMODE | GUI_SYSTEMMENUMODE | GUI_POPUPMENUMODE;
    gui.flags.0 & busy.0 == 0 && gui.hwndMoveSize.0.is_null() && gui.hwndCapture.0.is_null()
}

#[test]
fn drag_or_menu_blocks_restore() {
    let mut gui = GUITHREADINFO::default();
    assert!(idle_flags(&gui));
    for flag in [
        GUI_INMOVESIZE,
        GUI_INMENUMODE,
        GUI_SYSTEMMENUMODE,
        GUI_POPUPMENUMODE,
    ] {
        gui.flags = flag;
        assert!(!idle_flags(&gui));
    }
}
