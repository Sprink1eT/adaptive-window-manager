//! M2 线缆镜像类型与形状校验器（仅测试）：与前端 m2-group-mirror.ts 对应。
//! parse_activate/parse_remove 对内嵌 group 一律复用 parse_group，
//! 禁用成员字段检查在任何路径都不可绕过。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ipc::error::{contracts_compatible, CONTRACT_VERSION};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupMember {
    pub(super) window_id: String,
    pub(super) is_private: bool,
    pub(super) icon_ref: Option<String>,
    pub(super) privacy_version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupSnapshot {
    pub(super) contract_version: String,
    pub(super) session_id: String,
    pub(super) group_id: String,
    pub(super) state_version: u64,
    pub(super) dissolved: bool,
    pub(super) members: Vec<GroupMember>,
    pub(super) current_window_id: Option<String>,
    pub(super) changed_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SelectionPhase {
    Collecting,
    Confirmed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SelectionSnapshot {
    pub(super) contract_version: String,
    pub(super) session_id: String,
    pub(super) selection_round_id: String,
    pub(super) state_version: u64,
    pub(super) phase: SelectionPhase,
    pub(super) selected_count: u64,
    pub(super) can_confirm: bool,
    pub(super) changed_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ActivateResult {
    Activated,
    StaleState,
    MemberNotFound,
    Dissolved,
    IdentityUnverifiable,
    ForegroundMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ActivateResponse {
    pub(super) result: ActivateResult,
    pub(super) group: Option<GroupSnapshot>,
    pub(super) confirmed_foreground_window_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RemoveResult {
    Removed,
    Dissolved,
    StaleState,
    MemberNotFound,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemoveResponse {
    pub(super) result: RemoveResult,
    pub(super) group: Option<GroupSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupRequest {
    pub(super) session_id: String,
    pub(super) group_id: String,
    pub(super) expected_state_version: u64,
    pub(super) window_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GetGroupStateResponse {
    pub(super) group: Option<GroupSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GetSelectionStateResponse {
    pub(super) selection: Option<SelectionSnapshot>,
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

fn check_forbidden_member_keys(value: &Value) -> Result<(), String> {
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
    Ok(())
}

fn validate_group(group: &GroupSnapshot) -> Result<(), String> {
    if !contracts_compatible(&group.contract_version, CONTRACT_VERSION) {
        return Err("contractVersion".to_owned());
    }
    if group.session_id.is_empty() || group.group_id.is_empty() || group.state_version == 0 {
        return Err("group identity/version".to_owned());
    }
    let mut ids = std::collections::BTreeSet::new();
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

pub(super) fn parse_group(value: &Value) -> Result<GroupSnapshot, String> {
    check_forbidden_member_keys(value)?;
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

pub(super) fn parse_selection(value: &Value) -> Result<SelectionSnapshot, String> {
    let selection: SelectionSnapshot =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_selection(&selection)?;
    Ok(selection)
}

fn validate_group_request(request: &GroupRequest) -> Result<(), String> {
    if request.session_id.is_empty()
        || request.group_id.is_empty()
        || request.window_id.is_empty()
        || request.expected_state_version == 0
    {
        return Err("request identity/version".to_owned());
    }
    Ok(())
}

pub(super) fn parse_group_request(value: &Value) -> Result<GroupRequest, String> {
    let request: GroupRequest =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_group_request(&request)?;
    Ok(request)
}

fn validate_activate(response: &ActivateResponse) -> Result<(), String> {
    let Some(group) = &response.group else {
        if response.result == ActivateResult::StaleState
            && response.confirmed_foreground_window_id.is_none()
        {
            return Ok(());
        }
        return Err("null group only for stale_state".to_owned());
    };
    validate_group(group)?;
    if response.result == ActivateResult::Activated {
        let confirmed = response
            .confirmed_foreground_window_id
            .as_deref()
            .ok_or_else(|| "activated without confirmation".to_owned())?;
        if group.current_window_id.as_deref() != Some(confirmed)
            || group.dissolved
            || !group
                .members
                .iter()
                .any(|member| member.window_id == confirmed)
        {
            return Err("activated confirmation mismatch".to_owned());
        }
    } else if response.confirmed_foreground_window_id.is_some() {
        return Err("non-activated with confirmation".to_owned());
    }
    if response.result == ActivateResult::Dissolved && !group.dissolved {
        return Err("dissolved result without tombstone".to_owned());
    }
    Ok(())
}

pub(super) fn parse_activate(value: &Value) -> Result<ActivateResponse, String> {
    let result: ActivateResult =
        serde_json::from_value(value["result"].clone()).map_err(|e| e.to_string())?;
    let group = if value["group"].is_null() {
        None
    } else {
        Some(parse_group(&value["group"])?)
    };
    if value
        .as_object()
        .is_none_or(|object| !object.contains_key("confirmedForegroundWindowId"))
    {
        return Err("missing confirmedForegroundWindowId".to_owned());
    }
    let confirmed: Option<String> =
        serde_json::from_value(value["confirmedForegroundWindowId"].clone())
            .map_err(|e| e.to_string())?;
    let response = ActivateResponse {
        result,
        group,
        confirmed_foreground_window_id: confirmed,
    };
    validate_activate(&response)?;
    Ok(response)
}

fn validate_remove(response: &RemoveResponse) -> Result<(), String> {
    let Some(group) = &response.group else {
        if response.result == RemoveResult::StaleState {
            return Ok(());
        }
        return Err("null group only for stale_state".to_owned());
    };
    validate_group(group)?;
    if response.result == RemoveResult::Removed && group.dissolved {
        return Err("removed but dissolved".to_owned());
    }
    if response.result == RemoveResult::Dissolved && !group.dissolved {
        return Err("dissolved result without tombstone".to_owned());
    }
    Ok(())
}

pub(super) fn parse_remove(value: &Value) -> Result<RemoveResponse, String> {
    let result: RemoveResult =
        serde_json::from_value(value["result"].clone()).map_err(|e| e.to_string())?;
    let group = if value["group"].is_null() {
        None
    } else {
        Some(parse_group(&value["group"])?)
    };
    let response = RemoveResponse { result, group };
    validate_remove(&response)?;
    Ok(response)
}

/// 样例规范会话：取自 get_group_state 正例响应组。
pub(super) fn canonical_session_id(doc: &Value) -> String {
    parse_group(&doc["commands"]["get_group_state"]["response"]["group"])
        .expect("规范组样例应合形状")
        .session_id
}
