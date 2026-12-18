use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};

pub(crate) fn shown_round(expected: &AutoFitToastSnapshot, actual: &AutoFitToastSnapshot) -> bool {
    actual.session_id == expected.session_id
        && actual.toast_id == expected.toast_id
        && actual.toast_seq == expected.toast_seq
        && actual.phase == AutoFitToastPhase::Shown
        && !actual.held
        && actual.expires_at_ms == expected.expires_at_ms
}

pub(crate) fn refresh_layout(
    sampled: &AutoFitToastSnapshot,
    current: &AutoFitToastSnapshot,
) -> Result<bool, &'static str> {
    if sampled == current {
        Ok(false)
    } else {
        Err("stack_layout_basis_changed")
    }
}
