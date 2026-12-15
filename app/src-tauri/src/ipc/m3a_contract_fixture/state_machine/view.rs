//! M3a 参考状态机视图组装（仅测试）：把内部状态投影为与 TS 侧 consumerView
//! 同键同值的 JSON 对象，供夹具逐步断言。字段可见性：本模块是
//! `state_machine` 的子模块，可读取其私有字段。

use serde_json::{json, Map, Value};

use super::ConsumerState;

pub(super) fn build(state: &ConsumerState) -> Map<String, Value> {
    let mut view = Map::new();
    put_subscription(state, &mut view);
    put_auto_fit(state, &mut view);
    put_toast(state, &mut view);
    put_counters(state, &mut view);
    view
}

fn put_subscription(state: &ConsumerState, view: &mut Map<String, Value>) {
    view.insert("generation".into(), json!(state.generation));
    view.insert("begunGeneration".into(), json!(state.begun_generation));
    view.insert(
        "liveListenerGenerations".into(),
        json!(state.live_listeners),
    );
    view.insert(
        "closedStaleListeners".into(),
        json!(state.closed_stale_listeners),
    );
    view.insert("autoFitAvailable".into(), json!(state.available));
    view.insert("autoFitDisplay".into(), json!(state.display()));
    view.insert("ignoredClicks".into(), json!(state.ignored_clicks));
}

fn put_auto_fit(state: &ConsumerState, view: &mut Map<String, Value>) {
    let snapshot = state.auto_fit.as_ref();
    view.insert(
        "sessionId".into(),
        json!(state
            .toast
            .as_ref()
            .map(|toast| toast.session_id.as_str())
            .or_else(|| snapshot.map(|s| s.session_id.as_str()))),
    );
    view.insert(
        "switchEnabled".into(),
        json!(snapshot.map(|s| s.switch_enabled)),
    );
    view.insert("paused".into(), json!(snapshot.map(|s| s.paused)));
    view.insert(
        "effectiveEnabled".into(),
        json!(snapshot.map(|s| s.effective_enabled)),
    );
    view.insert(
        "autoFitStateVersion".into(),
        json!(snapshot.map(|s| s.state_version)),
    );
}

fn put_toast(state: &ConsumerState, view: &mut Map<String, Value>) {
    let toast = state.toast.as_ref();
    view.insert("toastId".into(), json!(toast.map(|t| t.toast_id.as_str())));
    view.insert("toastSeq".into(), json!(toast.map(|t| t.toast_seq)));
    view.insert(
        "toastPhase".into(),
        json!(toast.map(|t| serde_json::to_value(t.phase).expect("应可序列化"))),
    );
    view.insert("toastRevision".into(), json!(toast.map(|t| t.revision)));
    view.insert(
        "affectedCount".into(),
        json!(toast.map(|t| t.affected_count)),
    );
    view.insert("promptVisible".into(), json!(state.prompt_visible()));
    view.insert(
        "pendingUndoToastId".into(),
        json!(state
            .pending_undo
            .as_ref()
            .map(|pending| pending.toast_id.as_str())),
    );
    view.insert(
        "pushAdvancedDuringSync".into(),
        json!(state.push_advanced_during_sync),
    );
    let last = state.last_undo_state.as_ref();
    view.insert(
        "lastUndoResult".into(),
        json!(state.last_undo_result.as_deref()),
    );
    view.insert(
        "undoPhase".into(),
        json!(last.map(|s| serde_json::to_value(s.phase).expect("应可序列化"))),
    );
    view.insert("canUndo".into(), json!(last.map(|s| s.can_undo)));
    view.insert(
        "undoHistoryDepth".into(),
        json!(last.map(|s| s.history_depth)),
    );
    view.insert(
        "undoFailedCount".into(),
        json!(last.map(|s| s.failed_count)),
    );
    view.insert(
        "preservedToastOnNullResponse".into(),
        json!(state.preserved_toast_on_null_response),
    );
}

fn put_counters(state: &ConsumerState, view: &mut Map<String, Value>) {
    view.insert(
        "droppedOldSubAutoFitPush".into(),
        json!(state.dropped_old_sub_auto_fit_push),
    );
    view.insert(
        "droppedOldSubToastPush".into(),
        json!(state.dropped_old_sub_toast_push),
    );
    view.insert(
        "droppedOldSubPull".into(),
        json!(state.dropped_old_sub_pull),
    );
    view.insert(
        "droppedDuplicateAutoFitPush".into(),
        json!(state.dropped_duplicate_auto_fit_push),
    );
    view.insert(
        "droppedStaleAutoFitPush".into(),
        json!(state.dropped_stale_auto_fit_push),
    );
    view.insert(
        "droppedStaleAutoFitPull".into(),
        json!(state.dropped_stale_auto_fit_pull),
    );
    view.insert(
        "droppedDuplicateToastPush".into(),
        json!(state.dropped_duplicate_toast_push),
    );
    view.insert(
        "droppedStaleToastPush".into(),
        json!(state.dropped_stale_toast_push),
    );
    view.insert(
        "droppedStaleToastPull".into(),
        json!(state.dropped_stale_toast_pull),
    );
    view.insert(
        "droppedWrongSessionPush".into(),
        json!(state.dropped_wrong_session_push),
    );
    view.insert(
        "droppedTerminalResurrect".into(),
        json!(state.dropped_terminal_resurrect),
    );
    view.insert(
        "droppedWhileUnavailable".into(),
        json!(state.dropped_while_unavailable),
    );
    view.insert(
        "droppedStaleUndoResponse".into(),
        json!(state.dropped_stale_undo_response),
    );
    view.insert(
        "droppedStaleToastResponseSnapshot".into(),
        json!(state.dropped_stale_toast_response_snapshot),
    );
}
