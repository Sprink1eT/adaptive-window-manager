//! 新窗自动适配只写一次。其他写入仍走原有回读和重试策略。
use super::{
    acceptance_denied, failed_after_change, readback_after_write, reject_from_platform,
    verify_auto_fit_target, FrameBounds, WindowFrame, WindowIdentity, WindowState,
    WindowWriteLogger, WriteApi, WriteOutcome, WriteRejectReason,
};
use crate::window_snapshot::FrameSource;
use crate::window_write::AutoFitPositionFailure;
use windows::Win32::Foundation::HWND;
use wm_core::frame_geometry::Rect;
use wm_core::window_write::{classify_readback, ReadbackVerdict};

pub(in crate::window_write) fn trusted_start(original: WindowFrame, frame: FrameBounds) -> bool {
    let m = frame.margins;
    // 不限制屏幕原点。可见框越出外框时，不能确认两次读取来自同一布局。
    original == WindowFrame::Current(frame)
        && frame.source == FrameSource::Dwm
        && [m.left, m.top, m.right, m.bottom]
            .into_iter()
            .all(|v| v >= 0)
}

pub(super) fn write_once(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    outer: Rect,
    before: FrameBounds,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    if let Err(reason) = verify_auto_fit_target(api, hwnd, identity) {
        return WriteOutcome::Rejected { reason };
    }
    if !logger.before_position_attempt(identity) {
        return WriteOutcome::Rejected {
            reason: acceptance_denied(),
        };
    }
    if let Err(reason) = logger.before_auto_fit_position(identity) {
        return WriteOutcome::Rejected { reason };
    }
    // 从发起请求开始，即使返回错误也不能据此证明原窗未动。
    let unknown = |reason| failed_after_change(true, false, reason, None);
    match api.set_auto_fit_window_pos(hwnd, outer, logger) {
        Ok(()) => {}
        Err(AutoFitPositionFailure::NotAttempted(reason)) => {
            return WriteOutcome::Rejected { reason };
        }
        Err(AutoFitPositionFailure::Attempted(error)) => {
            return unknown(reject_from_platform(error))
        }
    }
    let after = match readback_after_write(api, hwnd, identity) {
        Ok(snapshot) => snapshot,
        Err(reason) => return unknown(reason),
    };
    if let Err(reason) = verify_auto_fit_target(api, hwnd, identity) {
        return unknown(reason);
    }
    if after.state != WindowState::Normal || !api.is_visible(hwnd) || api.is_cloaked(hwnd) {
        return unknown(WriteRejectReason::StateChangedDuringWrite);
    }
    let WindowFrame::Current(frame) = after.frame else {
        return unknown(WriteRejectReason::UnverifiedFramePair);
    };
    if frame.source != FrameSource::Dwm || frame.margins != before.margins {
        return unknown(WriteRejectReason::UnverifiedFramePair);
    }
    let actual = frame.visible;
    if classify_readback(outer, frame.outer) == ReadbackVerdict::WithinTolerance
        && classify_readback(target, actual) == ReadbackVerdict::WithinTolerance
    {
        WriteOutcome::Succeeded {
            actual,
            changed: true,
        }
    } else {
        // 配对可信但应用没有接受请求，保留实际值和撤销责任，不争抢位置。
        WriteOutcome::Partial { actual }
    }
}
