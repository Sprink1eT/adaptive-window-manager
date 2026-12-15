//! M3a 参考状态机意图处理（仅测试）：撤销/悬停/开主窗响应与本地点击、
//! 鼠标进入离开、定时器触发，与 TS 侧 consumer-intents 分工对应。

use serde_json::Value;

use super::super::shapes::{
    parse_hold_response, parse_open_main_response, parse_undo_response, AutoFitHoldAction,
    AutoFitToastPhase, AutoFitToastSnapshot,
};
use super::sync::{accept_toast, consider_toast, Decision};
use super::{gate, step_u64, ConsumerState, PendingHover, PendingUndo};

fn result_string<T: serde::Serialize>(result: T) -> String {
    serde_json::to_value(result)
        .expect("应可序列化")
        .as_str()
        .expect("应为字符串")
        .to_owned()
}

fn apply_response_toast(
    state: &mut ConsumerState,
    incoming: Option<AutoFitToastSnapshot>,
    target: Option<(String, u64)>,
) {
    let Some(toast) = incoming else {
        let is_target = state.toast.as_ref().is_some_and(|current| {
            target.as_ref().is_some_and(|(toast_id, seq)| {
                current.toast_id == *toast_id && current.toast_seq == *seq
            })
        });
        if is_target {
            state.toast = None;
        } else if state.toast.is_some() {
            state.preserved_toast_on_null_response += 1;
        }
        return;
    };
    if consider_toast(state, &toast, false) == Decision::Accept {
        accept_toast(state, toast);
    } else {
        state.dropped_stale_toast_response_snapshot += 1;
    }
}

pub(super) fn handle_undo_response(state: &mut ConsumerState, step: &Value) {
    if !gate(state, step, "undoResponse") {
        return;
    }
    let target = state
        .pending_undo
        .as_ref()
        .map(|pending| (pending.toast_id.clone(), pending.toast_seq));
    let response = parse_undo_response(&step["response"]).expect("场景撤销响应应合形状");
    state.pending_undo = None;
    state.last_undo_result = Some(result_string(response.result));
    apply_response_toast(state, response.toast, target);
}

pub(super) fn handle_hover_response(state: &mut ConsumerState, step: &Value) {
    if !gate(state, step, "hoverResponse") {
        return;
    }
    let target = state
        .pending_hover
        .as_ref()
        .map(|pending| (pending.toast_id.clone(), pending.toast_seq));
    let response = parse_hold_response(&step["response"]).expect("场景悬停响应应合形状");
    state.pending_hover = None;
    state.last_hover_result = Some(result_string(response.result));
    apply_response_toast(state, response.toast, target);
}

pub(super) fn handle_open_main_response(state: &mut ConsumerState, step: &Value) {
    if !gate(state, step, "openMainResponse") {
        return;
    }
    let target = state
        .pending_open_main
        .as_ref()
        .map(|pending| (pending.toast_id.clone(), pending.toast_seq));
    let response = parse_open_main_response(&step["response"]).expect("场景开主窗响应应合形状");
    state.pending_open_main = None;
    state.last_open_main_result = Some(result_string(response.result));
    apply_response_toast(state, response.toast, target);
}

pub(super) fn handle_click(state: &mut ConsumerState, step: &Value) {
    state.now_ms = step_u64(step, "nowMs");
    let ready = state.available
        && state.toast.as_ref().is_some_and(|toast| {
            toast.phase == AutoFitToastPhase::Shown
                && toast
                    .expires_at_ms
                    .is_some_and(|expires| state.now_ms < expires)
        })
        && state.pending_undo.is_none();
    if ready {
        state.pending_undo = state.toast.as_ref().map(|toast| PendingUndo {
            toast_id: toast.toast_id.clone(),
            toast_seq: toast.toast_seq,
        });
    } else {
        state.ignored_clicks += 1;
    }
}

fn shown_toast(state: &ConsumerState) -> Option<&AutoFitToastSnapshot> {
    state
        .toast
        .as_ref()
        .filter(|toast| toast.phase == AutoFitToastPhase::Shown)
}

pub(super) fn handle_mouse_enter(state: &mut ConsumerState, step: &Value) {
    state.now_ms = step_u64(step, "nowMs");
    match shown_toast(state) {
        Some(toast) if state.available && !toast.held => {
            state.pending_hover = Some(PendingHover {
                toast_id: toast.toast_id.clone(),
                toast_seq: toast.toast_seq,
                action: AutoFitHoldAction::Hold,
            });
        }
        _ => state.ignored_clicks += 1,
    }
}

pub(super) fn handle_mouse_leave(state: &mut ConsumerState, step: &Value) {
    state.now_ms = step_u64(step, "nowMs");
    match shown_toast(state) {
        Some(toast) if state.available => {
            state.pending_hover = Some(PendingHover {
                toast_id: toast.toast_id.clone(),
                toast_seq: toast.toast_seq,
                action: AutoFitHoldAction::Release,
            });
        }
        _ => state.ignored_clicks += 1,
    }
}

pub(super) fn handle_click_open_main(state: &mut ConsumerState, step: &Value) {
    state.now_ms = step_u64(step, "nowMs");
    let ready = state.available
        && state
            .toast
            .as_ref()
            .is_some_and(|toast| toast.phase == AutoFitToastPhase::UndoFailed)
        && state.pending_open_main.is_none();
    if ready {
        state.pending_open_main = state.toast.as_ref().map(|toast| PendingUndo {
            toast_id: toast.toast_id.clone(),
            toast_seq: toast.toast_seq,
        });
    } else {
        state.ignored_clicks += 1;
    }
}

pub(super) fn handle_timer_fire(state: &mut ConsumerState, step: &Value) {
    state.now_ms = step_u64(step, "nowMs");
    let toast_id = step["toastId"].as_str().expect("应有 toastId");
    let revision = step_u64(step, "revision");
    let expires: Option<u64> = if step["expiresAtMs"].is_null() {
        None
    } else {
        step["expiresAtMs"].as_u64()
    };
    let matches = state.toast.as_ref().is_some_and(|toast| {
        toast.toast_id == toast_id && toast.revision == revision && toast.expires_at_ms == expires
    });
    if matches {
        state.hidden_by_timer_revision = state.toast.as_ref().map(|toast| toast.revision);
    } else {
        state.ignored_stale_timer += 1;
    }
}
