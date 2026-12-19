//! M3a 消费端状态语义参考状态机（仅测试，模拟）：订阅代次、拉取同步令牌、
//! 本地时钟、待发撤销意图、高水位与丢弃计数只活在本文件，与 TS 侧
//! m3a-auto-fit-state-machine.test.ts 逐字段对应。判序一律用
//! (sessionId, toastSeq, revision) 字典序，issuedAtMs 不参与跨提示判序。
//! 视图组装在子模块 `view`（拆分以控制单文件与单函数长度）。

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::shapes::{
    parse_auto_fit, parse_auto_fit_toast, AutoFitHoldAction, AutoFitSnapshot, AutoFitToastPhase,
    AutoFitToastSnapshot,
};
use super::{fixture, hover_fixture};

mod intents;
mod sync;
mod view;

use sync::{
    apply_auto_fit_pull, apply_auto_fit_push, apply_toast_pull, apply_toast_push, ToastHighWater,
};

#[derive(Clone)]
struct PendingUndo {
    toast_id: String,
    toast_seq: u64,
}

#[derive(Clone)]
struct PendingHover {
    toast_id: String,
    toast_seq: u64,
    action: AutoFitHoldAction,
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
    pending_hover: Option<PendingHover>,
    pending_open_main: Option<PendingUndo>,
    hidden_by_timer_revision: Option<u64>,
    pending_toast_pull_token: Option<u64>,
    toast_pull_token_counter: u64,
    toast_pull_captures: HashMap<String, (u64, u64)>,
    push_advanced_during_sync: bool,
    last_undo_result: Option<String>,
    last_hover_result: Option<String>,
    last_open_main_result: Option<String>,
    ignored_clicks: u64,
    ignored_stale_timer: u64,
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
                toast.phase == AutoFitToastPhase::UndoFailed
                    || (toast.phase == AutoFitToastPhase::Shown
                        && toast
                            .expires_at_ms
                            .is_some_and(|expires| self.now_ms < expires)
                        && self.hidden_by_timer_revision != Some(toast.revision))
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
    state.pending_hover = None;
    state.pending_open_main = None;
    state.hidden_by_timer_revision = None;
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
            "undoResponse" | "hoverResponse" | "openMainResponse" => {
                state.dropped_stale_undo_response += 1
            }
            _ => state.dropped_old_sub_pull += 1,
        }
        return false;
    }
    true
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
            state.pending_hover = None;
            state.pending_open_main = None;
            state.hidden_by_timer_revision = None;
            state.pending_toast_pull_token = None;
            state.push_advanced_during_sync = false;
        }
        "tick" => state.now_ms = step_u64(step, "nowMs"),
        "clickUndo" => intents::handle_click(state, step),
        "mouseEnter" => intents::handle_mouse_enter(state, step),
        "mouseLeave" => intents::handle_mouse_leave(state, step),
        "clickOpenMain" => intents::handle_click_open_main(state, step),
        "timerFire" => intents::handle_timer_fire(state, step),
        "undoResponse" => intents::handle_undo_response(state, step),
        "hoverResponse" => intents::handle_hover_response(state, step),
        "openMainResponse" => intents::handle_open_main_response(state, step),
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
        ("ignoredStaleTimer", state.ignored_stale_timer),
        ("closedStaleListeners", state.closed_stale_listeners),
        (
            "preservedToastOnNullResponse",
            state.preserved_toast_on_null_response,
        ),
    ]
}

/// 旧样例的场景里，被 #214 作废的按名跳过；其余仍须逐步一致。
fn live_scenarios<'a>(doc: &'a Value, dead: &'a [String]) -> impl Iterator<Item = &'a Value> {
    doc["state_scenarios"]
        .as_array()
        .expect("应有场景")
        .iter()
        .filter(|scenario| {
            !dead
                .iter()
                .any(|name| scenario["name"].as_str() == Some(name.as_str()))
        })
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
    let dead = super::superseded("state_scenarios");
    for scenario in live_scenarios(&doc, &dead) {
        let name = scenario["name"].as_str().expect("应有场景名");
        let mut state = ConsumerState::new();
        for step in scenario["steps"].as_array().expect("应有 steps") {
            apply_step(&mut state, step);
            assert_expect(&state.view(), step, name);
        }
    }
}

#[test]
fn m3a_悬停增量样例的状态场景按夹具逐步一致() {
    let doc = hover_fixture();
    let scenarios: Vec<&Value> = live_scenarios(&doc, &[]).collect();
    assert_eq!(scenarios.len(), 2, "增量样例应有 2 个状态场景");
    for scenario in scenarios {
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
    let dead = super::superseded("state_scenarios");
    // 旧样例作废的场景由 #214 增量样例的新场景接替，审计覆盖要两份合计。
    let hover = hover_fixture();
    let mut totals: HashMap<&str, u64> = HashMap::new();
    for scenario in live_scenarios(&doc, &dead).chain(live_scenarios(&hover, &[])) {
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
