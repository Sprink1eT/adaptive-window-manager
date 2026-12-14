//! M2 共享样例往返与状态语义测试（#153）：与前端 m2-group-contract.test.ts
//! 共读同一份 m2-group-v1.json。本地镜像类型与消费端状态机只存在于测试，
//! 不注册命令、不改权限、不新增热键；真实运行时不在本文件声明范围。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::ipc::error::{contracts_compatible, IpcError, CONTRACT_VERSION};
use crate::ipc::types::{EmptyRequest, HotkeyAction};

const M2_FIXTURE: &str = include_str!("../../../ui/src/ipc/fixtures/m2-group-v1.json");

fn fixture() -> Value {
    serde_json::from_str(M2_FIXTURE).expect("M2 共享样例应为合法 JSON")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupMember {
    window_id: String,
    is_private: bool,
    icon_ref: Option<String>,
    privacy_version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupSnapshot {
    contract_version: String,
    session_id: String,
    group_id: String,
    state_version: u64,
    dissolved: bool,
    members: Vec<GroupMember>,
    current_window_id: Option<String>,
    changed_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SelectionPhase {
    Collecting,
    Confirmed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelectionSnapshot {
    contract_version: String,
    session_id: String,
    selection_round_id: String,
    state_version: u64,
    phase: SelectionPhase,
    selected_count: u64,
    can_confirm: bool,
    changed_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ActivateResult {
    Activated,
    StaleState,
    MemberNotFound,
    Dissolved,
    IdentityUnverifiable,
    ForegroundMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivateResponse {
    result: ActivateResult,
    group: GroupSnapshot,
    confirmed_foreground_window_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RemoveResult {
    Removed,
    Dissolved,
    StaleState,
    MemberNotFound,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoveResponse {
    result: RemoveResult,
    group: GroupSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupRequest {
    group_id: String,
    expected_state_version: u64,
    window_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GetGroupStateResponse {
    group: Option<GroupSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GetSelectionStateResponse {
    selection: Option<SelectionSnapshot>,
}

const FORBIDDEN_MEMBER_KEYS: [&str; 11] = [
    "title",
    "appName",
    "appId",
    "visibleBounds",
    "color",
    "iconUrl",
    "iconPath",
    "path",
    "hwnd",
    "pid",
    "previewRef",
];

fn icon_ref_ok(icon_ref: &str) -> bool {
    !icon_ref.is_empty()
        && icon_ref.len() <= 64
        && icon_ref
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn validate_group(group: &GroupSnapshot) -> Result<(), String> {
    if !contracts_compatible(&group.contract_version, CONTRACT_VERSION) {
        return Err("contractVersion".to_owned());
    }
    if group.session_id.is_empty() || group.group_id.is_empty() || group.state_version == 0 {
        return Err("group identity/version".to_owned());
    }
    let mut ids = BTreeSet::new();
    for member in &group.members {
        if member.window_id.is_empty() {
            return Err("member.windowId".to_owned());
        }
        if let Some(icon_ref) = &member.icon_ref {
            if !icon_ref_ok(icon_ref) {
                return Err("member.iconRef".to_owned());
            }
        }
        if !ids.insert(member.window_id.as_str()) {
            return Err("group.members duplicate".to_owned());
        }
    }
    if group.dissolved {
        if !group.members.is_empty() || group.current_window_id.is_some() {
            return Err("dissolved group must be empty".to_owned());
        }
    } else if group.members.len() < 2 {
        return Err("active group needs at least two members".to_owned());
    }
    if let Some(current) = &group.current_window_id {
        if !ids.contains(current.as_str()) {
            return Err("group.currentWindowId".to_owned());
        }
    }
    Ok(())
}

fn parse_group(value: &Value) -> Result<GroupSnapshot, String> {
    if let Some(members) = value["members"].as_array() {
        for member in members {
            if let Some(object) = member.as_object() {
                for key in object.keys() {
                    if FORBIDDEN_MEMBER_KEYS.contains(&key.as_str()) {
                        return Err(format!("forbidden member field {key}"));
                    }
                }
            }
        }
    }
    let group: GroupSnapshot =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_group(&group)?;
    Ok(group)
}

fn validate_selection(selection: &SelectionSnapshot) -> Result<(), String> {
    if !contracts_compatible(&selection.contract_version, CONTRACT_VERSION) {
        return Err("contractVersion".to_owned());
    }
    if selection.session_id.is_empty()
        || selection.selection_round_id.is_empty()
        || selection.state_version == 0
    {
        return Err("selection identity/version".to_owned());
    }
    if selection.phase == SelectionPhase::Collecting && selection.selected_count < 1 {
        return Err("collecting count".to_owned());
    }
    if selection.phase == SelectionPhase::Confirmed && selection.selected_count < 2 {
        return Err("confirmed count".to_owned());
    }
    let expected_can_confirm =
        selection.phase == SelectionPhase::Collecting && selection.selected_count >= 2;
    if selection.can_confirm != expected_can_confirm {
        return Err("selection.canConfirm".to_owned());
    }
    Ok(())
}

fn parse_selection(value: &Value) -> Result<SelectionSnapshot, String> {
    let selection: SelectionSnapshot =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_selection(&selection)?;
    Ok(selection)
}

fn validate_activate(response: &ActivateResponse) -> Result<(), String> {
    validate_group(&response.group)?;
    if response.result == ActivateResult::Activated {
        let confirmed = response
            .confirmed_foreground_window_id
            .as_deref()
            .ok_or_else(|| "activated without confirmation".to_owned())?;
        if response.group.current_window_id.as_deref() != Some(confirmed)
            || response.group.dissolved
            || !response
                .group
                .members
                .iter()
                .any(|member| member.window_id == confirmed)
        {
            return Err("activated confirmation mismatch".to_owned());
        }
    } else if response.confirmed_foreground_window_id.is_some() {
        return Err("non-activated with confirmation".to_owned());
    }
    Ok(())
}

fn parse_activate(value: &Value) -> Result<ActivateResponse, String> {
    let response: ActivateResponse =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_activate(&response)?;
    Ok(response)
}

fn validate_remove(response: &RemoveResponse) -> Result<(), String> {
    validate_group(&response.group)?;
    if response.result == RemoveResult::Removed && response.group.dissolved {
        return Err("removed but dissolved".to_owned());
    }
    if response.result == RemoveResult::Dissolved && !response.group.dissolved {
        return Err("dissolved result without tombstone".to_owned());
    }
    Ok(())
}

fn parse_remove(value: &Value) -> Result<RemoveResponse, String> {
    let response: RemoveResponse =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_remove(&response)?;
    Ok(response)
}

fn roundtrip<T>(value: &Value)
where
    T: Serialize + DeserializeOwnedShim + std::fmt::Debug,
{
    let typed: T = serde_json::from_value(value.clone()).expect("样例应能反序列化");
    let back = serde_json::to_value(&typed).expect("契约类型应能序列化");
    assert_eq!(&back, value, "往返后应与样例逐值一致");
}

// serde 的 DeserializeOwned 别名只在测试内用，避免额外 import 噪声。
trait DeserializeOwnedShim: serde::de::DeserializeOwned {}
impl<T> DeserializeOwnedShim for T where T: serde::de::DeserializeOwned {}

fn fixture_strings(doc: &Value, section: &str, key: &str) -> Vec<String> {
    doc[section][key]
        .as_array()
        .unwrap_or_else(|| panic!("{section}.{key} 应为数组"))
        .iter()
        .map(|v| {
            v.as_str()
                .unwrap_or_else(|| panic!("{key} 应全为字符串"))
                .to_owned()
        })
        .collect()
}

#[test]
fn m2_样例版本与命令事件集合锁定() {
    let doc = fixture();
    assert_eq!(doc["contract_version"], CONTRACT_VERSION);
    assert_eq!(doc["profile"], "m2-group-v1");
    assert_eq!(doc["status"], "contract_defined_not_registered");
    let commands: BTreeSet<&str> = doc["commands"]
        .as_object()
        .expect("commands 应为对象")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        commands,
        BTreeSet::from([
            "activate_group_member",
            "get_group_state",
            "get_selection_state",
            "remove_group_member"
        ])
    );
    let events: BTreeSet<&str> = doc["events"]
        .as_object()
        .expect("events 应为对象")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        events,
        BTreeSet::from(["ipc://group-state-changed", "ipc://selection-state-changed"])
    );
}

#[test]
fn m2_命令与事件样例逐字段合形状() {
    let doc = fixture();
    roundtrip::<EmptyRequest>(&doc["commands"]["get_group_state"]["request"]);
    roundtrip::<GetGroupStateResponse>(&doc["commands"]["get_group_state"]["response"]);
    roundtrip::<GetSelectionStateResponse>(&doc["commands"]["get_selection_state"]["response"]);
    roundtrip::<GroupRequest>(&doc["commands"]["activate_group_member"]["request"]);
    roundtrip::<ActivateResponse>(&doc["commands"]["activate_group_member"]["response"]);
    roundtrip::<GroupRequest>(&doc["commands"]["remove_group_member"]["request"]);
    roundtrip::<RemoveResponse>(&doc["commands"]["remove_group_member"]["response"]);
    roundtrip::<GetGroupStateResponse>(&doc["command_variants"]["get_group_state"]["no_group"]);
    roundtrip::<ActivateResponse>(
        &doc["command_variants"]["activate_group_member"]["foreground_mismatch"],
    );
    roundtrip::<ActivateResponse>(&doc["command_variants"]["activate_group_member"]["stale_state"]);
    roundtrip::<RemoveResponse>(&doc["command_variants"]["remove_group_member"]["dissolved"]);
    roundtrip::<GroupSnapshot>(&doc["events"]["ipc://group-state-changed"]);
    roundtrip::<SelectionSnapshot>(&doc["events"]["ipc://selection-state-changed"]);
}

#[test]
fn m2_枚举错误授权与热键兼容锁定() {
    let doc = fixture();
    let phases = [
        SelectionPhase::Collecting,
        SelectionPhase::Confirmed,
        SelectionPhase::Cancelled,
    ];
    let phase_wires: Vec<String> = phases
        .iter()
        .map(|phase| match phase {
            SelectionPhase::Collecting => "collecting",
            SelectionPhase::Confirmed => "confirmed",
            SelectionPhase::Cancelled => "cancelled",
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(
        phase_wires,
        fixture_strings(&doc, "enums", "selectionPhase")
    );

    let activates = [
        ActivateResult::Activated,
        ActivateResult::StaleState,
        ActivateResult::MemberNotFound,
        ActivateResult::Dissolved,
        ActivateResult::IdentityUnverifiable,
        ActivateResult::ForegroundMismatch,
    ];
    let activate_wires: Vec<String> = activates
        .iter()
        .map(|result| match result {
            ActivateResult::Activated => "activated",
            ActivateResult::StaleState => "stale_state",
            ActivateResult::MemberNotFound => "member_not_found",
            ActivateResult::Dissolved => "dissolved",
            ActivateResult::IdentityUnverifiable => "identity_unverifiable",
            ActivateResult::ForegroundMismatch => "foreground_mismatch",
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(
        activate_wires,
        fixture_strings(&doc, "enums", "activateResult")
    );

    let removes = [
        RemoveResult::Removed,
        RemoveResult::Dissolved,
        RemoveResult::StaleState,
        RemoveResult::MemberNotFound,
    ];
    let remove_wires: Vec<String> = removes
        .iter()
        .map(|result| match result {
            RemoveResult::Removed => "removed",
            RemoveResult::Dissolved => "dissolved",
            RemoveResult::StaleState => "stale_state",
            RemoveResult::MemberNotFound => "member_not_found",
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(remove_wires, fixture_strings(&doc, "enums", "removeResult"));

    for error in doc["errors"].as_array().expect("errors 应为数组") {
        roundtrip::<IpcError>(error);
    }

    assert_eq!(
        doc["authorization"]["authorizedCallerLabels"],
        json!(["group-tab"])
    );
    let cases = doc["authorization"]["cases"]
        .as_array()
        .expect("授权用例应为数组");
    assert_eq!(cases.len(), 18);
    for case in cases {
        let caller = case["callerLabel"].as_str().expect("应有 callerLabel");
        let allowed = case["allowed"].as_bool().expect("应有 allowed");
        assert_eq!(allowed, caller == "group-tab", "授权矩阵: {caller}");
    }

    const HOTKEY_WIRES: [&str; 10] = [
        "fit",
        "reprobe",
        "save",
        "undo",
        "cycle_stack",
        "cycle_stack_back",
        "arrange",
        "video_fit",
        "toggle_capsule",
        "open_settings",
    ];
    let production_wires: Vec<String> = [
        HotkeyAction::Fit,
        HotkeyAction::Reprobe,
        HotkeyAction::Save,
        HotkeyAction::Undo,
        HotkeyAction::CycleStack,
        HotkeyAction::CycleStackBack,
        HotkeyAction::Arrange,
        HotkeyAction::VideoFit,
        HotkeyAction::ToggleCapsule,
        HotkeyAction::OpenSettings,
    ]
    .iter()
    .map(|action| match action {
        HotkeyAction::Fit => "fit",
        HotkeyAction::Reprobe => "reprobe",
        HotkeyAction::Save => "save",
        HotkeyAction::Undo => "undo",
        HotkeyAction::CycleStack => "cycle_stack",
        HotkeyAction::CycleStackBack => "cycle_stack_back",
        HotkeyAction::Arrange => "arrange",
        HotkeyAction::VideoFit => "video_fit",
        HotkeyAction::ToggleCapsule => "toggle_capsule",
        HotkeyAction::OpenSettings => "open_settings",
    })
    .map(str::to_owned)
    .collect();
    assert_eq!(production_wires, HOTKEY_WIRES.to_vec());
    assert_eq!(
        doc["hotkey_compatibility"]["existingActionsUnchanged"],
        json!(HOTKEY_WIRES)
    );
    assert_eq!(doc["hotkey_compatibility"]["newActions"], json!([]));
}

#[test]
fn m2_不合形状样例被拒绝() {
    let doc = fixture();
    for sample in doc["invalid_samples"].as_array().expect("应有反例数组") {
        let name = sample["name"].as_str().expect("应有 name");
        let kind = sample["kind"].as_str().expect("应有 kind");
        let rejected = match kind {
            "groupSnapshot" => parse_group(&sample["value"]).map(|_| ()),
            "selectionSnapshot" => parse_selection(&sample["value"]).map(|_| ()),
            "activateGroupMemberResponse" => parse_activate(&sample["value"]).map(|_| ()),
            "removeGroupMemberResponse" => parse_remove(&sample["value"]).map(|_| ()),
            other => panic!("未知 invalid kind: {other}"),
        };
        assert!(rejected.is_err(), "{name} 应被拒绝");
    }
}

// 以下状态机只存在于测试内，与前端镜像逐字段对应。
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
            json!(baseline.map(|group| group.session_id.as_str())),
        );
        view.insert(
            "groupId".into(),
            json!(baseline.map(|group| group.group_id.as_str())),
        );
        view.insert(
            "appliedVersion".into(),
            json!(baseline.map(|group| group.state_version)),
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
        state.baseline = Some(incoming);
        if state.pending_token.is_some() {
            state.push_advanced = true;
        }
        return;
    };
    if incoming.session_id != baseline.session_id {
        state.dropped_wrong_session += 1;
        return;
    }
    if incoming.group_id != baseline.group_id {
        if baseline.dissolved {
            state.baseline = Some(incoming);
            if state.pending_token.is_some() {
                state.push_advanced = true;
            }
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
    state.baseline = Some(incoming);
    if state.pending_token.is_some() {
        state.push_advanced = true;
    }
}

fn apply_trusted_pull(state: &mut GroupState, incoming: GroupSnapshot, pushed_advanced: bool) {
    let Some(baseline) = state.baseline.clone() else {
        state.baseline = Some(incoming);
        state.masked = false;
        return;
    };
    if incoming.session_id != baseline.session_id || incoming.group_id != baseline.group_id {
        state.baseline = Some(incoming);
        state.masked = false;
        return;
    }
    if baseline.dissolved {
        if incoming.dissolved && incoming.state_version >= baseline.state_version {
            state.baseline = Some(incoming);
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
        state.baseline = Some(incoming);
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
    let baseline = state.baseline.clone();
    let Some(baseline) = baseline else {
        state.dropped_stale_activation += 1;
        return;
    };
    let incoming = response.group;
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
    state.baseline = Some(incoming);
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
        "pull" => {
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
                }
                state.masked = false;
                return;
            }
            let incoming = parse_group(&step["snapshot"]).expect("场景拉取快照应合形状");
            apply_trusted_pull(state, incoming, pushed_advanced);
        }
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
        "activateResponse" => {
            if step_u64(step, "sourceGeneration") != state.generation {
                state.dropped_stale_activation += 1;
                return;
            }
            state.pending_activation = None;
            let response = parse_activate(&step["response"]).expect("场景激活响应应合形状");
            apply_activation(state, response);
        }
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
