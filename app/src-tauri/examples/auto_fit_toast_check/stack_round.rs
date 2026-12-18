use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};

pub(crate) fn same_round(expected: &AutoFitToastSnapshot, actual: &AutoFitToastSnapshot) -> bool {
    actual.session_id == expected.session_id
        && actual.toast_id == expected.toast_id
        && actual.toast_seq == expected.toast_seq
}

pub(crate) fn shown_round(expected: &AutoFitToastSnapshot, actual: &AutoFitToastSnapshot) -> bool {
    same_round(expected, actual) && actual.phase == AutoFitToastPhase::Shown
}

pub(crate) fn refresh_layout(
    sampled: &AutoFitToastSnapshot,
    current: &AutoFitToastSnapshot,
) -> Result<bool, &'static str> {
    if !shown_round(sampled, current) {
        return Err("stack_layout_round_or_phase_changed");
    }
    Ok(sampled.revision != current.revision)
}

pub(crate) fn second_launch_due(issued_at: u64, now: u64) -> Result<bool, &'static str> {
    let age = now.checked_sub(issued_at).ok_or("stack_clock_regressed")?;
    if age > 5000 {
        return Err("stack_second_launch_window");
    }
    Ok(age >= 4500)
}
