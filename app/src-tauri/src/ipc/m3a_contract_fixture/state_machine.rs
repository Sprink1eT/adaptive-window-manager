//! M3a 消费端状态语义参考状态机（仅测试，模拟）：订阅代次、本地时钟、
//! 待发撤销意图、高水位与丢弃计数只活在本文件，与 TS 侧
//! m3a-auto-fit-state-machine.test.ts 逐字段对应。真实运行时不在此声明。

use serde_json::{json, Map, Value};

use super::fixture;
use super::shapes::{
    parse_auto_fit, parse_auto_fit_toast, parse_undo_response, AutoFitSnapshot, AutoFitToastPhase,
    AutoFitToastSnapshot,
};
use crate::ipc::types::UndoState;

#[derive(Clone)]
struct ToastHighWater {
    session_id: String,
    toast_id: String,
    revision: u64,
    issued_at_ms: u64,
    terminal: bool,
}

#[derive(Default)]
struct ConsumerState {
    generation: u64,
    available: bool,
    now_ms: u64,
    auto_fit: Option<AutoFitSnapshot>,
    auto_fit_high_water: Option<(String, u64)>,
    toast: Option<AutoFitToastSnapshot>,
    toast_high_water: Option<ToastHighWater>,
    pending_undo_toast_id: Option<String>,
    last_undo_result: Option<String>,
    last_undo_state: Option<UndoState>,
    ignored_clicks: u64,
    dropped_old_sub_auto_fit_push: u64,
    dropped_old_sub_toast_push: u64,
    dropped_old_sub_pull: u64,
    dropped_duplicate_auto_fit_push: u64,
    dropped_stale_auto_fit_push: u64,
    dropped_stale_auto_fit_pull: u64,
    dropped_duplicate_toast_push: u64,
    dropped_stale_toast_push: u64,
    dropped_stale_toast_pull: u64,
    dropped_wrong_session_push: u64,
    dropped_terminal_resurrect: u64,
    dropped_while_unavailable: u64,
    dropped_stale_undo_response: u64,
    dropped_stale_toast_response_snapshot: u64,
}

impl ConsumerState {
    fn new() -> Self {
        Self {
            available: true,
            ..Self::default()
        }
    }

    fn is_available(&self) -> bool {
        self.available
    }

    fn display(&self) -> &'static str {
        if !self.available {
            return "unavailable";
        }
        match &self.auto_fit {
            None => "unknown",
            Some(snapshot) if !snapshot.switch_enabled => "off",
            Some(snapshot) if snapshot.paused => "paused",
            Some(_) => "on",
        }
    }

    fn prompt_visible(&self) -> bool {
        self.available
            && self.toast.as_ref().is_some_and(|toast| {
                toast.phase == AutoFitToastPhase::Shown && self.now_ms < toast.expires_at_ms
            })
    }

    fn view(&self) -> Map<String, Value> {
        let mut view = Map::new();
        let mut put = |key: &str, value: Value| {
            view.insert(key.to_owned(), value);
        };
        put("generation", json!(self.generation));
        put("autoFitAvailable", json!(self.is_available()));
        put("autoFitDisplay", json!(self.display()));
        put(
            "sessionId",
            json!(self
                .toast
                .as_ref()
                .map(|toast| toast.session_id.as_str())
                .or_else(|| self.auto_fit.as_ref().map(|s| s.session_id.as_str()))),
        );
        put(
            "switchEnabled",
            json!(self.auto_fit.as_ref().map(|s| s.switch_enabled)),
        );
        put("paused", json!(self.auto_fit.as_ref().map(|s| s.paused)));
        put(
            "effectiveEnabled",
            json!(self.auto_fit.as_ref().map(|s| s.effective_enabled)),
        );
        put(
            "autoFitStateVersion",
            json!(self.auto_fit.as_ref().map(|s| s.state_version)),
        );
        put(
            "toastId",
            json!(self.toast.as_ref().map(|t| t.toast_id.as_str())),
        );
        put(
            "toastPhase",
            json!(self
                .toast
                .as_ref()
                .map(|t| serde_json::to_value(t.phase).expect("应可序列化"))),
        );
        put(
            "toastRevision",
            json!(self.toast.as_ref().map(|t| t.revision)),
        );
        put(
            "affectedCount",
            json!(self.toast.as_ref().map(|t| t.affected_count)),
        );
        put("promptVisible", json!(self.prompt_visible()));
        put(
            "pendingUndoToastId",
            json!(self.pending_undo_toast_id.as_deref()),
        );
        put("lastUndoResult", json!(self.last_undo_result.as_deref()));
        put(
            "undoPhase",
            json!(self
                .last_undo_state
                .as_ref()
                .map(|state| serde_json::to_value(state.phase).expect("应可序列化"))),
        );
        put(
            "canUndo",
            json!(self.last_undo_state.as_ref().map(|s| s.can_undo)),
        );
        put(
            "undoHistoryDepth",
            json!(self.last_undo_state.as_ref().map(|s| s.history_depth)),
        );
        put(
            "undoFailedCount",
            json!(self.last_undo_state.as_ref().map(|s| s.failed_count)),
        );
        put("ignoredClicks", json!(self.ignored_clicks));
        self.put_drop_counters(&mut view);
        view
    }

    fn put_drop_counters(&self, view: &mut Map<String, Value>) {
        let mut put = |key: &str, value: Value| {
            view.insert(key.to_owned(), value);
        };
        put(
            "droppedOldSubAutoFitPush",
            json!(self.dropped_old_sub_auto_fit_push),
        );
        put(
            "droppedOldSubToastPush",
            json!(self.dropped_old_sub_toast_push),
        );
        put("droppedOldSubPull", json!(self.dropped_old_sub_pull));
        put(
            "droppedDuplicateAutoFitPush",
            json!(self.dropped_duplicate_auto_fit_push),
        );
        put(
            "droppedStaleAutoFitPush",
            json!(self.dropped_stale_auto_fit_push),
        );
        put(
            "droppedStaleAutoFitPull",
            json!(self.dropped_stale_auto_fit_pull),
        );
        put(
            "droppedDuplicateToastPush",
            json!(self.dropped_duplicate_toast_push),
        );
        put(
            "droppedStaleToastPush",
            json!(self.dropped_stale_toast_push),
        );
        put(
            "droppedStaleToastPull",
            json!(self.dropped_stale_toast_pull),
        );
        put(
            "droppedWrongSessionPush",
            json!(self.dropped_wrong_session_push),
        );
        put(
            "droppedTerminalResurrect",
            json!(self.dropped_terminal_resurrect),
        );
        put(
            "droppedWhileUnavailable",
            json!(self.dropped_while_unavailable),
        );
        put(
            "droppedStaleUndoResponse",
            json!(self.dropped_stale_undo_response),
        );
        put(
            "droppedStaleToastResponseSnapshot",
            json!(self.dropped_stale_toast_response_snapshot),
        );
    }
}

#[derive(PartialEq, Eq)]
enum Decision {
    Accept,
    Duplicate,
    Stale,
    WrongSession,
    Resurrect,
}

fn consider_toast(
    state: &ConsumerState,
    incoming: &AutoFitToastSnapshot,
    allow_reset: bool,
) -> Decision {
    let Some(high) = &state.toast_high_water else {
        return Decision::Accept;
    };
    if incoming.session_id != high.session_id {
        return if allow_reset {
            Decision::Accept
        } else {
            Decision::WrongSession
        };
    }
    if incoming.toast_id == high.toast_id {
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
    if incoming.issued_at_ms < high.issued_at_ms {
        Decision::Stale
    } else {
        Decision::Accept
    }
}

fn accept_toast(state: &mut ConsumerState, incoming: AutoFitToastSnapshot) {
    state.toast_high_water = Some(ToastHighWater {
        session_id: incoming.session_id.clone(),
        toast_id: incoming.toast_id.clone(),
        revision: incoming.revision,
        issued_at_ms: incoming.issued_at_ms,
        terminal: incoming.phase != AutoFitToastPhase::Shown,
    });
    state.toast = Some(incoming);
}

fn apply_toast_push(state: &mut ConsumerState, incoming: AutoFitToastSnapshot) {
    match consider_toast(state, &incoming, false) {
        Decision::Accept => accept_toast(state, incoming),
        Decision::Duplicate => state.dropped_duplicate_toast_push += 1,
        Decision::Stale => state.dropped_stale_toast_push += 1,
        Decision::WrongSession => state.dropped_wrong_session_push += 1,
        Decision::Resurrect => state.dropped_terminal_resurrect += 1,
    }
}

fn apply_toast_pull(state: &mut ConsumerState, incoming: Option<AutoFitToastSnapshot>) {
    let Some(incoming) = incoming else {
        state.toast = None;
        return;
    };
    match consider_toast(state, &incoming, true) {
        Decision::Accept | Decision::Duplicate => accept_toast(state, incoming),
        _ => state.dropped_stale_toast_pull += 1,
    }
}

fn accept_auto_fit(state: &mut ConsumerState, incoming: AutoFitSnapshot) {
    state.auto_fit_high_water = Some((incoming.session_id.clone(), incoming.state_version));
    state.auto_fit = Some(incoming);
}

fn apply_auto_fit_push(state: &mut ConsumerState, incoming: AutoFitSnapshot) {
    let Some((session, version)) = &state.auto_fit_high_water else {
        accept_auto_fit(state, incoming);
        return;
    };
    if incoming.session_id != *session {
        state.dropped_wrong_session_push += 1;
    } else if incoming.state_version < *version {
        state.dropped_stale_auto_fit_push += 1;
    } else if incoming.state_version == *version {
        state.dropped_duplicate_auto_fit_push += 1;
    } else {
        accept_auto_fit(state, incoming);
    }
}

fn apply_auto_fit_pull(state: &mut ConsumerState, incoming: AutoFitSnapshot) {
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

fn step_u64(step: &Value, key: &str) -> u64 {
    step[key]
        .as_u64()
        .unwrap_or_else(|| panic!("step.{key} 应为非负整数"))
}

fn gate(state: &mut ConsumerState, step: &Value, kind: &str) -> bool {
    if !state.available {
        state.dropped_while_unavailable += 1;
        return false;
    }
    if step_u64(step, "sourceGeneration") != state.generation {
        match kind {
            "pushAutoFit" => state.dropped_old_sub_auto_fit_push += 1,
            "pushToast" => state.dropped_old_sub_toast_push += 1,
            "undoResponse" => state.dropped_stale_undo_response += 1,
            _ => state.dropped_old_sub_pull += 1,
        }
        return false;
    }
    true
}

fn handle_undo_response(state: &mut ConsumerState, step: &Value) {
    if !gate(state, step, "undoResponse") {
        return;
    }
    let response = parse_undo_response(&step["response"]).expect("场景撤销响应应合形状");
    state.pending_undo_toast_id = None;
    state.last_undo_result = Some(
        serde_json::to_value(response.result)
            .expect("应可序列化")
            .as_str()
            .expect("应为字符串")
            .to_owned(),
    );
    state.last_undo_state = Some(response.undo_state.clone());
    let Some(toast) = response.toast else {
        state.toast = None;
        return;
    };
    if consider_toast(state, &toast, false) == Decision::Accept {
        accept_toast(state, toast);
    } else {
        state.dropped_stale_toast_response_snapshot += 1;
    }
}

fn handle_click(state: &mut ConsumerState, step: &Value) {
    state.now_ms = step_u64(step, "nowMs");
    let ready = state.available
        && state.toast.as_ref().is_some_and(|toast| {
            toast.phase == AutoFitToastPhase::Shown && state.now_ms < toast.expires_at_ms
        })
        && state.pending_undo_toast_id.is_none();
    if ready {
        state.pending_undo_toast_id = state.toast.as_ref().map(|toast| toast.toast_id.clone());
    } else {
        state.ignored_clicks += 1;
    }
}

fn apply_step(state: &mut ConsumerState, step: &Value) {
    match step["kind"].as_str().expect("应有 kind") {
        "subscribeFresh" => {
            state.generation += 1;
            state.available = true;
            state.auto_fit = None;
            state.toast = None;
            state.pending_undo_toast_id = None;
        }
        "markUnavailable" => {
            state.available = false;
            state.auto_fit = None;
            state.toast = None;
            state.pending_undo_toast_id = None;
        }
        "tick" => state.now_ms = step_u64(step, "nowMs"),
        "clickUndo" => handle_click(state, step),
        "pushAutoFit" => {
            if gate(state, step, "pushAutoFit") {
                apply_auto_fit_push(state, parse_auto_fit(&step["snapshot"]).expect("应合形状"));
            }
        }
        "pullAutoFit" => {
            if gate(state, step, "pullAutoFit") {
                apply_auto_fit_pull(state, parse_auto_fit(&step["snapshot"]).expect("应合形状"));
            }
        }
        "pushToast" => {
            if gate(state, step, "pushToast") {
                apply_toast_push(
                    state,
                    parse_auto_fit_toast(&step["snapshot"]).expect("应合形状"),
                );
            }
        }
        "pullToast" => {
            if gate(state, step, "pullToast") {
                let incoming = if step["snapshot"].is_null() {
                    None
                } else {
                    Some(parse_auto_fit_toast(&step["snapshot"]).expect("应合形状"))
                };
                apply_toast_pull(state, incoming);
            }
        }
        "undoResponse" => handle_undo_response(state, step),
        other => panic!("未知 step kind: {other}"),
    }
}

fn assert_expect(view: &Map<String, Value>, step: &Value, scenario: &str) {
    let Some(expected) = step.get("expect").and_then(Value::as_object) else {
        return;
    };
    for (key, value) in expected {
        assert_eq!(view.get(key), Some(value), "{scenario}: 字段 {key} 不一致");
    }
}

#[test]
fn m3a_状态场景按夹具逐步一致() {
    let doc = fixture();
    for scenario in doc["state_scenarios"].as_array().expect("应有场景") {
        let name = scenario["name"].as_str().expect("应有场景名");
        let mut state = ConsumerState::new();
        for step in scenario["steps"].as_array().expect("应有 steps") {
            apply_step(&mut state, step);
            assert_expect(&state.view(), step, name);
        }
    }
}
