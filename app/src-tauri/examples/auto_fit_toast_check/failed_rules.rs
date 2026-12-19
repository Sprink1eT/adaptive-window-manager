//! 失败卡同轮状态与授权动作窗口的纯判据。
use adaptive_wm::ipc::auto_fit::{
    failure_category_for_reason_code, AutoFitToastPhase, AutoFitToastSnapshot, FailureCategory,
};
use adaptive_wm::ipc::types::{UndoPhase, UndoState};
use wm_core::frame_geometry::Rect;

use super::stack_rules::same_anchor;

pub(crate) fn same_round(initial: &AutoFitToastSnapshot, current: &AutoFitToastSnapshot) -> bool {
    initial.session_id == current.session_id
        && initial.toast_id == current.toast_id
        && initial.toast_seq == current.toast_seq
        && initial.undo_token == current.undo_token
}

pub(crate) fn failed_round(
    initial: &AutoFitToastSnapshot,
    current: &AutoFitToastSnapshot,
    undo: &UndoState,
) -> bool {
    same_round(initial, current)
        && current.revision > initial.revision
        && current.phase == AutoFitToastPhase::UndoFailed
        && current.expires_at_ms.is_none()
        && current.failure_category == Some(FailureCategory::WindowClosed)
        && current.affected_count == 1
        && !current.held
        && undo.phase == UndoPhase::RetryRequired
        && undo.history_depth == 0
        && undo.active_item_count == 0
        && undo.failed_count == 1
        && undo.last_failure.as_ref().is_some_and(|item| {
            failure_category_for_reason_code(Some(&item.reason_code))
                == FailureCategory::WindowClosed
        })
}

pub(crate) fn failed_hit_probe(outside: bool, card: bool) -> Result<(), &'static str> {
    if !outside {
        return Err("failed_outside_hit_probe");
    }
    if !card {
        return Err("failed_card_hit_probe");
    }
    Ok(())
}

pub(crate) fn beyond_original_expiry(now: u64, expiry: u64) -> bool {
    now > expiry
}

pub(crate) fn delivery_observed(effect: bool, paired: bool) -> bool {
    effect && paired
}

pub(crate) fn dispatch_before_focus<T: Ord>(
    dispatch_bound: Option<T>,
    focus_loss: Option<T>,
) -> bool {
    dispatch_bound
        .zip(focus_loss)
        .is_some_and(|(dispatch, loss)| dispatch <= loss)
}

pub(crate) fn failed_surface_ready(
    former: Rect,
    current: Rect,
    visible: bool,
) -> Result<bool, &'static str> {
    if !visible || !same_anchor(former, current) || current.height > former.height {
        return Err("failed_host_shrink_unverified");
    }
    Ok(current.height < former.height)
}

#[cfg(test)]
mod delivery_tests {
    #[test]
    fn consumed_undo_failed_and_visible_main_do_not_prove_delivery() {
        for effect in ["consumed", "undo_failed", "main_visible"] {
            assert!(!super::delivery_observed(true, false), "{effect}");
        }
    }

    #[test]
    fn main_activation_must_follow_proven_dispatch() {
        assert!(super::dispatch_before_focus(Some(10), Some(11)));
        assert!(!super::dispatch_before_focus(Some(10), Some(9)));
        assert!(!super::dispatch_before_focus::<u32>(None, Some(11)));
        assert!(!super::dispatch_before_focus(Some(10), None));
    }
}
