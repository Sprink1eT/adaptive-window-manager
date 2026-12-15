//! M3a 消费端状态语义参考状态机（仅测试，模拟）：订阅代次、拉取同步令牌、
//! 本地时钟、待发撤销意图、高水位与丢弃计数只活在本文件，与 TS 侧
//! m3a-auto-fit-state-machine.test.ts 逐字段对应。判序一律用
//! (sessionId, toastSeq, revision) 字典序，issuedAtMs 不参与跨提示判序。
//! 视图组装在子模块 `view`（拆分以控制单文件与单函数长度）。

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::fixture;
use super::shapes::{
    parse_auto_fit, parse_auto_fit_toast, parse_undo_response, AutoFitSnapshot, AutoFitToastPhase,
    AutoFitToastSnapshot,
};
use crate::ipc::types::UndoState;

mod sync;
mod view;

use sync::{
    accept_toast, apply_auto_fit_pull, apply_auto_fit_push, apply_toast_pull, apply_toast_push,
    consider_toast, Decision, ToastHighWater,
};

#[derive(Clone)]
struct PendingUndo {
    toast_id: String,
    toast_seq: u64,
}

#[derive(Default)]
struct ConsumerState {
    generation: u64,
    begun_generation: u64,
    live_listeners: Vec<u64>,
    closed_stale_listeners: u64,
    available: bool,
    now_ms: u64,
    auto_fit: Option<AutoFitSnapshot>,
    auto_fit_high_water: Option<(String, u64)>,
    toast: Option<AutoFitToastSnapshot>,
    toast_high_water: Option<ToastHighWater>,
    pending_undo: Option<PendingUndo>,
    pending_toast_pull_token: Option<u64>,
    toast_pull_token_counter: u64,
    toast_pull_captures: HashMap<String, (u64, u64)>,
    push_advanced_during_sync: bool,
    last_undo_result: Option<String>,
    last_undo_state: Option<UndoState>,
    ignored_clicks: u64,
    preserved_toast_on_null_response: u64,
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
        view::build(self)
    }

    fn known_session_id(&self) -> Option<&str> {
        self.toast_high_water
            .as_ref()
            .map(|high| high.session_id.as_str())
            .or_else(|| {
                self.auto_fit_high_water
                    .as_ref()
                    .map(|(session, _)| session.as_str())
            })
    }
}

fn reset_subscription(state: &mut ConsumerState, generation: u64) {
    state.generation = generation;
    state.begun_generation = generation;
    state.available = true;
    state.auto_fit = None;
    state.toast = None;
    state.pending_undo = None;
    state.pending_toast_pull_token = None;
    state.push_advanced_during_sync = false;
    state.toast_pull_captures.clear();
    state.live_listeners = vec![generation];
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
    let target = state.pending_undo.clone();
    let response = parse_undo_response(&step["response"]).expect("场景撤销响应应合形状");
    state.pending_undo = None;
    state.last_undo_result = Some(
        serde_json::to_value(response.result)
            .expect("应可序列化")
            .as_str()
            .expect("应为字符串")
            .to_owned(),
    );
    state.last_undo_state = Some(response.undo_state.clone());
    let Some(toast) = response.toast else {
        let is_target = state.toast.as_ref().is_some_and(|current| {
            target.as_ref().is_some_and(|pending| {
                current.toast_id == pending.toast_id && current.toast_seq == pending.toast_seq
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

fn handle_click(state: &mut ConsumerState, step: &Value) {
    state.now_ms = step_u64(step, "nowMs");
    let ready = state.available
        && state.toast.as_ref().is_some_and(|toast| {
            toast.phase == AutoFitToastPhase::Shown && state.now_ms < toast.expires_at_ms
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

fn apply_subscribe_step(state: &mut ConsumerState, step: &Value, kind: &str) -> bool {
    match kind {
        "subscribeFresh" => {
            let generation = state.generation.max(state.begun_generation) + 1;
            reset_subscription(state, generation);
        }
        "beginSubscribe" => {
            state.begun_generation = state.begun_generation.max(state.generation) + 1;
        }
        "completeSubscribe" => {
            let generation = step_u64(step, "subscribeGeneration");
            if generation == state.begun_generation {
                reset_subscription(state, generation);
            } else {
                state.closed_stale_listeners += 1;
            }
        }
        "resolveStaleListen" => {
            if step_u64(step, "subscribeGeneration") != state.generation {
                state.closed_stale_listeners += 1;
            }
        }
        "startToastPull" => {
            let pull_id = step["pullId"].as_str().expect("应有 pullId").to_owned();
            state.toast_pull_token_counter += 1;
            state.pending_toast_pull_token = Some(state.toast_pull_token_counter);
            state
                .toast_pull_captures
                .insert(pull_id, (state.generation, state.toast_pull_token_counter));
            state.push_advanced_during_sync = false;
        }
        _ => return false,
    }
    true
}

fn pull_capture_valid(state: &ConsumerState, step: &Value) -> bool {
    let Some(pull_id) = step.get("pullId").and_then(Value::as_str) else {
        return true;
    };
    state
        .toast_pull_captures
        .get(pull_id)
        .is_some_and(|(generation, token)| {
            *generation == state.generation && state.pending_toast_pull_token == Some(*token)
        })
}

fn apply_sync_step(state: &mut ConsumerState, step: &Value, kind: &str) {
    if !gate(state, step, kind) {
        return;
    }
    match kind {
        "pushAutoFit" => {
            apply_auto_fit_push(state, parse_auto_fit(&step["snapshot"]).expect("应合形状"))
        }
        "pullAutoFit" => {
            apply_auto_fit_pull(state, parse_auto_fit(&step["snapshot"]).expect("应合形状"))
        }
        "pushToast" => apply_toast_push(
            state,
            parse_auto_fit_toast(&step["snapshot"]).expect("应合形状"),
        ),
        "pullToast" => {
            if !pull_capture_valid(state, step) {
                state.dropped_old_sub_pull += 1;
                return;
            }
            let incoming = if step["snapshot"].is_null() {
                None
            } else {
                Some(parse_auto_fit_toast(&step["snapshot"]).expect("应合形状"))
            };
            apply_toast_pull(state, incoming);
        }
        _ => unreachable!(),
    }
}

fn apply_step(state: &mut ConsumerState, step: &Value) {
    let kind = step["kind"].as_str().expect("应有 kind");
    if apply_subscribe_step(state, step, kind) {
        return;
    }
    match kind {
        "markUnavailable" => {
            state.available = false;
            state.auto_fit = None;
            state.toast = None;
            state.pending_undo = None;
            state.pending_toast_pull_token = None;
            state.push_advanced_during_sync = false;
        }
        "tick" => state.now_ms = step_u64(step, "nowMs"),
        "clickUndo" => handle_click(state, step),
        "undoResponse" => handle_undo_response(state, step),
        "pushAutoFit" | "pullAutoFit" | "pushToast" | "pullToast" => {
            apply_sync_step(state, step, kind)
        }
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

fn audit_counters(state: &ConsumerState) -> Vec<(&'static str, u64)> {
    vec![
        ("droppedOldSubPull", state.dropped_old_sub_pull),
        (
            "droppedOldSubAutoFitPush",
            state.dropped_old_sub_auto_fit_push,
        ),
        ("droppedOldSubToastPush", state.dropped_old_sub_toast_push),
        (
            "droppedStaleUndoResponse",
            state.dropped_stale_undo_response,
        ),
        ("droppedStaleAutoFitPull", state.dropped_stale_auto_fit_pull),
        ("droppedStaleAutoFitPush", state.dropped_stale_auto_fit_push),
        ("droppedStaleToastPull", state.dropped_stale_toast_pull),
        (
            "droppedDuplicateAutoFitPush",
            state.dropped_duplicate_auto_fit_push,
        ),
        ("droppedStaleToastPush", state.dropped_stale_toast_push),
        (
            "droppedDuplicateToastPush",
            state.dropped_duplicate_toast_push,
        ),
        ("droppedWrongSessionPush", state.dropped_wrong_session_push),
        ("droppedTerminalResurrect", state.dropped_terminal_resurrect),
        ("droppedWhileUnavailable", state.dropped_while_unavailable),
        (
            "droppedStaleToastResponseSnapshot",
            state.dropped_stale_toast_response_snapshot,
        ),
        ("ignoredClicks", state.ignored_clicks),
        ("closedStaleListeners", state.closed_stale_listeners),
        (
            "preservedToastOnNullResponse",
            state.preserved_toast_on_null_response,
        ),
    ]
}

fn run_scenario(scenario: &Value) -> ConsumerState {
    let mut state = ConsumerState::new();
    for step in scenario["steps"].as_array().expect("应有 steps") {
        apply_step(&mut state, step);
    }
    state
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

#[test]
fn m3a_每条审计计数至少被一个真实场景命中() {
    let doc = fixture();
    let mut totals: HashMap<&str, u64> = HashMap::new();
    for scenario in doc["state_scenarios"].as_array().expect("应有场景") {
        for (name, value) in audit_counters(&run_scenario(scenario)) {
            *totals.entry(name).or_default() += value;
        }
    }
    for (name, _) in audit_counters(&ConsumerState::new()) {
        assert!(
            totals.get(name).copied().unwrap_or(0) > 0,
            "审计计数 {name} 未被场景命中"
        );
    }
}
