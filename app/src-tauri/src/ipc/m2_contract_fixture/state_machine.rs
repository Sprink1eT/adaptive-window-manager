//! M2 消费端状态语义参考状态机（仅测试，模拟）：订阅代次、拉取令牌、遮蔽态、
//! 图标缓存与已解散组集合只活在本文件，与 TS 侧 m2-group-state-machine.test.ts
//! 逐字段对应。真实运行时不在此声明。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Map, Value};

use super::fixture;
use super::shapes::{
    parse_activate, parse_group, parse_selection, ActivateResponse, GroupSnapshot, SelectionPhase,
    SelectionSnapshot,
};

#[derive(Default)]
struct GroupState {
    generation: u64,
    begun_generation: u64,
    masked: bool,
    baseline: Option<GroupSnapshot>,
    pending_token: Option<u64>,
    token_counter: u64,
    push_advanced: bool,
    pending_activation: Option<String>,
    live_listeners: Vec<u64>,
    closed_stale_listeners: u64,
    dead_groups: BTreeSet<String>,
    pull_captures: HashMap<String, (u64, u64)>,
    dropped_old_sub_push: u64,
    dropped_duplicate_push: u64,
    dropped_stale_push: u64,
    dropped_wrong_session: u64,
    dropped_wrong_group_push: u64,
    dropped_dissolved_resurrect: u64,
    dropped_privacy_rollback: u64,
    dropped_old_sub_pull: u64,
    dropped_stale_pull: u64,
    dropped_stale_activation: u64,
}

impl GroupState {
    fn new() -> Self {
        Self {
            masked: true,
            ..Self::default()
        }
    }

    fn reset_subscription(&mut self, generation: u64) {
        self.generation = generation;
        self.begun_generation = generation;
        self.masked = true;
        self.pending_token = None;
        self.push_advanced = false;
        self.pending_activation = None;
        self.live_listeners = vec![generation];
    }

    fn set_baseline(&mut self, incoming: GroupSnapshot) {
        if incoming.dissolved {
            self.dead_groups.insert(incoming.group_id.clone());
        }
        self.baseline = Some(incoming);
    }

    fn mark_push_advance(&mut self) {
        if self.pending_token.is_some() {
            self.push_advanced = true;
        }
    }

    fn view(&self) -> Map<String, Value> {
        let baseline = self.baseline.as_ref();
        let mut view = Map::new();
        view.insert("generation".into(), json!(self.generation));
        view.insert("masked".into(), json!(self.masked));
        let clicks_paused = self.masked || baseline.is_none_or(|group| group.dissolved);
        view.insert("clicksPaused".into(), json!(clicks_paused));
        view.insert("hasBaseline".into(), json!(baseline.is_some()));
        view.insert(
            "sessionId".into(),
            json!(baseline.map(|g| g.session_id.as_str())),
        );
        view.insert(
            "groupId".into(),
            json!(baseline.map(|g| g.group_id.as_str())),
        );
        view.insert(
            "appliedVersion".into(),
            json!(baseline.map(|g| g.state_version)),
        );
        view.insert(
            "dissolved".into(),
            json!(baseline.is_some_and(|g| g.dissolved)),
        );
        let members: Vec<String> = baseline.map_or_else(Vec::new, |group| {
            group.members.iter().map(|m| m.window_id.clone()).collect()
        });
        view.insert("memberWindowIds".into(), json!(members));
        view.insert(
            "currentWindowId".into(),
            json!(baseline.and_then(|group| group.current_window_id.as_deref())),
        );
        let cached: Vec<String> = baseline.map_or_else(Vec::new, |group| {
            group
                .members
                .iter()
                .filter(|member| member.icon_ref.is_some())
                .map(|member| member.window_id.clone())
                .collect()
        });
        view.insert("cachedIconWindowIds".into(), json!(cached));
        view.insert(
            "pendingSyncActive".into(),
            json!(self.pending_token.is_some()),
        );
        view.insert("pushAdvancedDuringSync".into(), json!(self.push_advanced));
        view.insert(
            "pendingActivationWindowId".into(),
            json!(self.pending_activation.as_deref()),
        );
        view.insert("liveListenerGenerations".into(), json!(self.live_listeners));
        view.insert(
            "closedStaleListeners".into(),
            json!(self.closed_stale_listeners),
        );
        view.insert("droppedOldSubPush".into(), json!(self.dropped_old_sub_push));
        view.insert(
            "droppedDuplicatePush".into(),
            json!(self.dropped_duplicate_push),
        );
        view.insert("droppedStalePush".into(), json!(self.dropped_stale_push));
        view.insert(
            "droppedWrongSession".into(),
            json!(self.dropped_wrong_session),
        );
        view.insert(
            "droppedWrongGroupPush".into(),
            json!(self.dropped_wrong_group_push),
        );
        view.insert(
            "droppedDissolvedResurrect".into(),
            json!(self.dropped_dissolved_resurrect),
        );
        view.insert(
            "droppedPrivacyRollback".into(),
            json!(self.dropped_privacy_rollback),
        );
        view.insert("droppedOldSubPull".into(), json!(self.dropped_old_sub_pull));
        view.insert("droppedStalePull".into(), json!(self.dropped_stale_pull));
        view.insert(
            "droppedStaleActivation".into(),
            json!(self.dropped_stale_activation),
        );
        view
    }
}

fn content_equal(left: &GroupSnapshot, right: &GroupSnapshot) -> bool {
    let mut a = left.clone();
    let mut b = right.clone();
    a.changed_at_ms = 0;
    b.changed_at_ms = 0;
    a == b
}

fn privacy_rolled_back(baseline: &GroupSnapshot, incoming: &GroupSnapshot) -> bool {
    let previous: BTreeMap<&str, u64> = baseline
        .members
        .iter()
        .map(|member| (member.window_id.as_str(), member.privacy_version))
        .collect();
    incoming.members.iter().any(|member| {
        previous
            .get(member.window_id.as_str())
            .is_some_and(|before| member.privacy_version < *before)
    })
}

fn apply_push(state: &mut GroupState, incoming: GroupSnapshot) {
    let Some(baseline) = state.baseline.clone() else {
        state.set_baseline(incoming);
        state.mark_push_advance();
        return;
    };
    if incoming.session_id != baseline.session_id {
        state.dropped_wrong_session += 1;
        return;
    }
    if incoming.group_id != baseline.group_id {
        if baseline.dissolved {
            state.set_baseline(incoming);
            state.mark_push_advance();
        } else {
            state.dropped_wrong_group_push += 1;
            state.masked = true;
        }
        return;
    }
    if baseline.dissolved && !incoming.dissolved {
        state.dropped_dissolved_resurrect += 1;
        return;
    }
    if incoming.state_version < baseline.state_version {
        state.dropped_stale_push += 1;
        return;
    }
    if incoming.state_version == baseline.state_version {
        state.dropped_duplicate_push += 1;
        return;
    }
    if privacy_rolled_back(&baseline, &incoming) {
        state.dropped_privacy_rollback += 1;
        return;
    }
    state.set_baseline(incoming);
    state.mark_push_advance();
}

fn apply_trusted_pull(state: &mut GroupState, incoming: GroupSnapshot, pushed_advanced: bool) {
    let Some(baseline) = state.baseline.clone() else {
        state.set_baseline(incoming);
        state.masked = false;
        return;
    };
    if incoming.session_id != baseline.session_id {
        state.dead_groups.clear();
        state.set_baseline(incoming);
        state.masked = false;
        return;
    }
    if incoming.group_id != baseline.group_id {
        // 同会话换组：同步期间基线已被推送推进，或来拉取属已解散旧组时，
        // 旧拉取绝不回滚到旧组，只闭环同步或保持遮蔽。
        if state.dead_groups.contains(&incoming.group_id) || pushed_advanced {
            state.dropped_stale_pull += 1;
            state.masked = !pushed_advanced;
        } else {
            state.set_baseline(incoming);
            state.masked = false;
        }
        return;
    }
    if baseline.dissolved {
        if incoming.dissolved && incoming.state_version >= baseline.state_version {
            state.set_baseline(incoming);
            state.masked = false;
        } else {
            state.dropped_dissolved_resurrect += 1;
            state.masked = true;
        }
        return;
    }
    if incoming.state_version > baseline.state_version {
        if privacy_rolled_back(&baseline, &incoming) {
            state.dropped_privacy_rollback += 1;
            return;
        }
        state.set_baseline(incoming);
        state.masked = false;
        return;
    }
    if incoming.state_version == baseline.state_version {
        if content_equal(&incoming, &baseline) {
            state.masked = false;
        } else {
            state.dropped_stale_pull += 1;
            state.masked = true;
        }
        return;
    }
    state.dropped_stale_pull += 1;
    state.masked = !pushed_advanced;
}

fn apply_activation(state: &mut GroupState, response: ActivateResponse) {
    let Some(incoming) = response.group else {
        if state.baseline.is_some() {
            state.dropped_stale_activation += 1;
        }
        return;
    };
    let Some(baseline) = state.baseline.clone() else {
        state.dropped_stale_activation += 1;
        return;
    };
    if incoming.session_id != baseline.session_id
        || incoming.group_id != baseline.group_id
        || incoming.state_version < baseline.state_version
        || (incoming.state_version == baseline.state_version
            && !content_equal(&incoming, &baseline))
    {
        state.dropped_stale_activation += 1;
        return;
    }
    if incoming.state_version == baseline.state_version {
        return;
    }
    if privacy_rolled_back(&baseline, &incoming) {
        state.dropped_privacy_rollback += 1;
        return;
    }
    state.set_baseline(incoming);
}

fn step_u64(step: &Value, key: &str) -> u64 {
    step[key]
        .as_u64()
        .unwrap_or_else(|| panic!("step.{key} 应为非负整数"))
}

fn step_str<'a>(step: &'a Value, key: &str) -> &'a str {
    step[key]
        .as_str()
        .unwrap_or_else(|| panic!("step.{key} 应为字符串"))
}

fn handle_pull_step(state: &mut GroupState, step: &Value) {
    let capture = state.pull_captures.get(step_str(step, "pullId")).copied();
    let valid = capture.is_some_and(|(generation, token)| {
        generation == state.generation && state.pending_token == Some(token)
    });
    if !valid {
        state.dropped_old_sub_pull += 1;
        return;
    }
    let pushed_advanced = state.push_advanced;
    state.pending_token = None;
    state.push_advanced = false;
    if step["snapshot"].is_null() {
        if !pushed_advanced {
            state.baseline = None;
            state.dead_groups.clear();
        }
        state.masked = false;
        return;
    }
    let incoming = parse_group(&step["snapshot"]).expect("场景拉取快照应合形状");
    apply_trusted_pull(state, incoming, pushed_advanced);
}

fn handle_activate_response_step(state: &mut GroupState, step: &Value) {
    if step_u64(step, "sourceGeneration") != state.generation {
        state.dropped_stale_activation += 1;
        return;
    }
    state.pending_activation = None;
    let response = parse_activate(&step["response"]).expect("场景激活响应应合形状");
    apply_activation(state, response);
}

fn apply_group_step(state: &mut GroupState, step: &Value) {
    match step["kind"].as_str().expect("应有 kind") {
        "subscribeFresh" => {
            let generation = state.generation + 1;
            state.reset_subscription(generation);
        }
        "beginSubscribe" => {
            state.begun_generation = state.begun_generation.max(state.generation) + 1;
        }
        "completeSubscribe" => {
            let generation = step_u64(step, "subscribeGeneration");
            if generation == state.begun_generation {
                state.reset_subscription(generation);
            } else {
                state.closed_stale_listeners += 1;
            }
        }
        "resolveStaleListen" => {
            if step_u64(step, "subscribeGeneration") != state.generation {
                state.closed_stale_listeners += 1;
            }
        }
        "startPull" => {
            state.token_counter += 1;
            state.pending_token = Some(state.token_counter);
            state.pull_captures.insert(
                step_str(step, "pullId").to_owned(),
                (state.generation, state.token_counter),
            );
            state.push_advanced = false;
        }
        "pull" => handle_pull_step(state, step),
        "push" => {
            if step_u64(step, "sourceGeneration") != state.generation {
                state.dropped_old_sub_push += 1;
                return;
            }
            let incoming = parse_group(&step["snapshot"]).expect("场景推送快照应合形状");
            apply_push(state, incoming);
        }
        "activateIntent" => {
            state.pending_activation = Some(step_str(step, "windowId").to_owned());
        }
        "activateResponse" => handle_activate_response_step(state, step),
        other => panic!("未知 group step kind: {other}"),
    }
}

#[derive(Default)]
struct SelectionState {
    generation: u64,
    baseline: Option<SelectionSnapshot>,
    prompt_visible: bool,
    tombstoned_rounds: BTreeSet<String>,
    dropped_old_sub_selection_push: u64,
    dropped_stale_selection_push: u64,
    dropped_tombstoned_round: u64,
}

impl SelectionState {
    fn view(&self) -> Map<String, Value> {
        let baseline = self.baseline.as_ref();
        let mut view = Map::new();
        view.insert("generation".into(), json!(self.generation));
        view.insert("promptVisible".into(), json!(self.prompt_visible));
        view.insert(
            "sessionId".into(),
            json!(baseline.map(|s| s.session_id.as_str())),
        );
        view.insert(
            "selectionRoundId".into(),
            json!(baseline.map(|s| s.selection_round_id.as_str())),
        );
        view.insert(
            "appliedVersion".into(),
            json!(baseline.map(|s| s.state_version)),
        );
        view.insert(
            "phase".into(),
            json!(baseline.map(|s| serde_json::to_value(s.phase).expect("相位应可序列化"))),
        );
        view.insert(
            "selectedCount".into(),
            json!(baseline.map(|s| s.selected_count)),
        );
        view.insert("canConfirm".into(), json!(baseline.map(|s| s.can_confirm)));
        view.insert(
            "droppedOldSubSelectionPush".into(),
            json!(self.dropped_old_sub_selection_push),
        );
        view.insert(
            "droppedStaleSelectionPush".into(),
            json!(self.dropped_stale_selection_push),
        );
        view.insert(
            "droppedTombstonedRound".into(),
            json!(self.dropped_tombstoned_round),
        );
        view
    }
}

fn apply_selection_push(state: &mut SelectionState, incoming: SelectionSnapshot) {
    if state
        .tombstoned_rounds
        .contains(&incoming.selection_round_id)
    {
        state.dropped_tombstoned_round += 1;
        return;
    }
    if let Some(baseline) = &state.baseline {
        if baseline.session_id == incoming.session_id
            && baseline.selection_round_id == incoming.selection_round_id
            && incoming.state_version <= baseline.state_version
        {
            state.dropped_stale_selection_push += 1;
            return;
        }
    }
    let terminal = incoming.phase != SelectionPhase::Collecting;
    if terminal {
        state
            .tombstoned_rounds
            .insert(incoming.selection_round_id.clone());
    }
    state.prompt_visible = !terminal;
    state.baseline = Some(incoming);
}

fn apply_selection_step(state: &mut SelectionState, step: &Value) {
    match step["kind"].as_str().expect("应有 kind") {
        "selectionSubscribeFresh" => {
            state.generation += 1;
            state.prompt_visible = false;
        }
        "selectionPush" => {
            if step_u64(step, "sourceGeneration") != state.generation {
                state.dropped_old_sub_selection_push += 1;
                return;
            }
            let incoming = parse_selection(&step["snapshot"]).expect("场景加选快照应合形状");
            apply_selection_push(state, incoming);
        }
        other => panic!("未知 selection step kind: {other}"),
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
fn m2_组状态场景按夹具逐步一致() {
    let doc = fixture();
    for scenario in doc["state_scenarios"].as_array().expect("应有组场景") {
        let name = scenario["name"].as_str().expect("应有场景名");
        let mut state = GroupState::new();
        for step in scenario["steps"].as_array().expect("应有 steps") {
            apply_group_step(&mut state, step);
            assert_expect(&state.view(), step, name);
        }
    }
}

#[test]
fn m2_加选轮次场景按夹具逐步一致() {
    let doc = fixture();
    for scenario in doc["selection_scenarios"].as_array().expect("应有加选场景") {
        let name = scenario["name"].as_str().expect("应有场景名");
        let mut state = SelectionState::default();
        for step in scenario["steps"].as_array().expect("应有 steps") {
            apply_selection_step(&mut state, step);
            assert_expect(&state.view(), step, name);
        }
    }
}
