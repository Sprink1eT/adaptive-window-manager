//! M3a 参考状态机同步应用（仅测试）：推送/拉取进入基线前的判序与接受逻辑，
//! 与 TS 侧侧对应函数逐字段一致；判序用 (sessionId, toastSeq, revision)。

use super::super::shapes::{AutoFitSnapshot, AutoFitToastPhase, AutoFitToastSnapshot};
use super::ConsumerState;

/// 提示高水位：只保留判序所需字段。
#[derive(Clone)]
pub(super) struct ToastHighWater {
    pub(super) session_id: String,
    pub(super) toast_id: String,
    pub(super) toast_seq: u64,
    pub(super) revision: u64,
    pub(super) terminal: bool,
}

#[derive(PartialEq, Eq)]
pub(super) enum Decision {
    Accept,
    Duplicate,
    Stale,
    WrongSession,
    Resurrect,
}

pub(super) fn consider_toast(
    state: &ConsumerState,
    incoming: &AutoFitToastSnapshot,
    allow_reset: bool,
) -> Decision {
    let Some(high) = &state.toast_high_water else {
        return match state.known_session_id() {
            Some(session) if incoming.session_id != session => Decision::WrongSession,
            _ => Decision::Accept,
        };
    };
    if incoming.session_id != high.session_id {
        return if allow_reset {
            Decision::Accept
        } else {
            Decision::WrongSession
        };
    }
    if incoming.toast_id == high.toast_id && incoming.toast_seq == high.toast_seq {
        if high.terminal && incoming.phase == AutoFitToastPhase::Shown {
            return Decision::Resurrect;
        }
        if incoming.revision < high.revision {
            return Decision::Stale;
        }
        return if incoming.revision == high.revision {
            Decision::Duplicate
        } else {
            Decision::Accept
        };
    }
    if incoming.toast_seq <= high.toast_seq {
        Decision::Stale
    } else {
        Decision::Accept
    }
}

pub(super) fn accept_toast(state: &mut ConsumerState, incoming: AutoFitToastSnapshot) {
    state.toast_high_water = Some(ToastHighWater {
        session_id: incoming.session_id.clone(),
        toast_id: incoming.toast_id.clone(),
        toast_seq: incoming.toast_seq,
        revision: incoming.revision,
        terminal: incoming.phase != AutoFitToastPhase::Shown,
    });
    state.toast = Some(incoming);
    state.hidden_by_timer_revision = None;
}

pub(super) fn apply_toast_push(state: &mut ConsumerState, incoming: AutoFitToastSnapshot) {
    match consider_toast(state, &incoming, false) {
        Decision::Accept => {
            accept_toast(state, incoming);
            if state.pending_toast_pull_token.is_some() {
                state.push_advanced_during_sync = true;
            }
        }
        Decision::Duplicate => state.dropped_duplicate_toast_push += 1,
        Decision::Stale => state.dropped_stale_toast_push += 1,
        Decision::WrongSession => state.dropped_wrong_session_push += 1,
        Decision::Resurrect => state.dropped_terminal_resurrect += 1,
    }
}

pub(super) fn apply_toast_pull(state: &mut ConsumerState, incoming: Option<AutoFitToastSnapshot>) {
    let Some(incoming) = incoming else {
        if state.pending_toast_pull_token.is_some() && state.push_advanced_during_sync {
            state.dropped_stale_toast_pull += 1;
        } else {
            state.toast = None;
        }
        state.pending_toast_pull_token = None;
        state.push_advanced_during_sync = false;
        return;
    };
    match consider_toast(state, &incoming, true) {
        Decision::Accept | Decision::Duplicate => {
            let session_id = incoming.session_id.clone();
            accept_toast(state, incoming);
            let stale_auto_fit = state
                .auto_fit_high_water
                .as_ref()
                .is_some_and(|(session, _)| *session != session_id);
            if stale_auto_fit {
                state.auto_fit = None;
                state.auto_fit_high_water = None;
            }
        }
        _ => state.dropped_stale_toast_pull += 1,
    }
    state.pending_toast_pull_token = None;
    state.push_advanced_during_sync = false;
}

pub(super) fn clear_old_session_toast(state: &mut ConsumerState, new_session_id: &str) {
    let stale = state
        .toast_high_water
        .as_ref()
        .is_some_and(|high| high.session_id != new_session_id);
    if stale {
        state.toast = None;
        state.toast_high_water = None;
        state.pending_undo = None;
        state.pending_toast_pull_token = None;
        state.push_advanced_during_sync = false;
    }
}

pub(super) fn accept_auto_fit(state: &mut ConsumerState, incoming: AutoFitSnapshot) {
    let previous = state
        .auto_fit_high_water
        .as_ref()
        .map(|(session, _)| session.clone());
    state.auto_fit_high_water = Some((incoming.session_id.clone(), incoming.state_version));
    state.auto_fit = Some(incoming.clone());
    if let Some(previous) = previous {
        if previous != incoming.session_id {
            clear_old_session_toast(state, &incoming.session_id);
        }
    }
}

pub(super) fn apply_auto_fit_push(state: &mut ConsumerState, incoming: AutoFitSnapshot) {
    let Some((session, version)) = state.auto_fit_high_water.clone() else {
        match state.known_session_id() {
            Some(known) if incoming.session_id != known => state.dropped_wrong_session_push += 1,
            _ => accept_auto_fit(state, incoming),
        }
        return;
    };
    if incoming.session_id != session {
        state.dropped_wrong_session_push += 1;
    } else if incoming.state_version < version {
        state.dropped_stale_auto_fit_push += 1;
    } else if incoming.state_version == version {
        state.dropped_duplicate_auto_fit_push += 1;
    } else {
        accept_auto_fit(state, incoming);
    }
}

pub(super) fn apply_auto_fit_pull(state: &mut ConsumerState, incoming: AutoFitSnapshot) {
    let stale = state
        .auto_fit_high_water
        .as_ref()
        .is_some_and(|(session, version)| {
            incoming.session_id == *session && incoming.state_version < *version
        });
    if stale {
        state.dropped_stale_auto_fit_pull += 1;
    } else {
        accept_auto_fit(state, incoming);
    }
}
