//! M3a 线缆镜像类型与形状校验器（仅测试）：与前端 m3a-auto-fit-mirror.ts 对应。
//! 禁用隐私字段在任何解析路径都先行递归检查；undoState 子对象复用生产
//! `UndoState::validate`（其 lastFailure.windowId 是既有合法字段，不在检查范围）。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ipc::error::{contracts_compatible, CONTRACT_VERSION};
use crate::ipc::types::{UndoPhase, UndoState};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AutoFitSnapshot {
    pub(super) contract_version: String,
    pub(super) session_id: String,
    pub(super) switch_enabled: bool,
    pub(super) paused: bool,
    pub(super) effective_enabled: bool,
    pub(super) state_version: u64,
    pub(super) changed_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AutoFitToastPhase {
    Shown,
    Consumed,
    Expired,
    Superseded,
    UndoFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AutoFitToastSnapshot {
    pub(super) contract_version: String,
    pub(super) session_id: String,
    pub(super) toast_id: String,
    pub(super) toast_seq: u64,
    pub(super) undo_token: String,
    pub(super) revision: u64,
    pub(super) phase: AutoFitToastPhase,
    pub(super) issued_at_ms: u64,
    pub(super) expires_at_ms: u64,
    pub(super) affected_count: u64,
    pub(super) changed_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UndoAutoFitToastRequest {
    pub(super) session_id: String,
    pub(super) toast_id: String,
    pub(super) undo_token: String,
    pub(super) expected_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum UndoAutoFitToastResult {
    Undone,
    UndoFailedRetryRequired,
    AlreadyConsumed,
    Expired,
    Superseded,
    StaleState,
    Busy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UndoAutoFitToastResponse {
    pub(super) result: UndoAutoFitToastResult,
    pub(super) toast: Option<AutoFitToastSnapshot>,
    pub(super) undo_state: UndoState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GetAutoFitStateResponse {
    pub(super) auto_fit_state: AutoFitSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GetAutoFitToastStateResponse {
    pub(super) toast: Option<AutoFitToastSnapshot>,
}

pub(super) const FORBIDDEN_FIELDS: [&str; 21] = [
    "title",
    "windowTitle",
    "appName",
    "appId",
    "appPath",
    "path",
    "url",
    "hwnd",
    "pid",
    "processId",
    "handle",
    "windowId",
    "visibleBounds",
    "iconUrl",
    "iconPath",
    "previewRef",
    "screenshot",
    "screenshotPath",
    "uia",
    "keyContent",
    "contentText",
];

fn check_forbidden(value: &Value) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            for (key, item) in map {
                if FORBIDDEN_FIELDS.contains(&key.as_str()) {
                    return Err(format!("forbidden field {key}"));
                }
                check_forbidden(item)?;
            }
            Ok(())
        }
        Value::Array(items) => items.iter().try_for_each(check_forbidden),
        _ => Ok(()),
    }
}

fn check_forbidden_response(value: &Value) -> Result<(), String> {
    let Some(map) = value.as_object() else {
        return Err("response must be object".to_owned());
    };
    for (key, item) in map {
        if key == "undoState" {
            continue;
        }
        if FORBIDDEN_FIELDS.contains(&key.as_str()) {
            return Err(format!("forbidden field {key}"));
        }
        check_forbidden(item)?;
    }
    Ok(())
}

fn require_keys(value: &Value, keys: &[&str]) -> Result<(), String> {
    let Some(map) = value.as_object() else {
        return Err("must be object".to_owned());
    };
    for key in keys {
        if !map.contains_key(*key) {
            return Err(format!("missing {key}"));
        }
    }
    Ok(())
}

fn validate_auto_fit(snapshot: &AutoFitSnapshot) -> Result<(), String> {
    if !contracts_compatible(&snapshot.contract_version, CONTRACT_VERSION) {
        return Err("contractVersion".to_owned());
    }
    if snapshot.session_id.is_empty() || snapshot.state_version == 0 {
        return Err("session/stateVersion".to_owned());
    }
    if snapshot.effective_enabled != (snapshot.switch_enabled && !snapshot.paused) {
        return Err("effectiveEnabled".to_owned());
    }
    Ok(())
}

pub(super) fn parse_auto_fit(value: &Value) -> Result<AutoFitSnapshot, String> {
    check_forbidden(value)?;
    let snapshot: AutoFitSnapshot =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_auto_fit(&snapshot)?;
    Ok(snapshot)
}

fn validate_toast(snapshot: &AutoFitToastSnapshot) -> Result<(), String> {
    if !contracts_compatible(&snapshot.contract_version, CONTRACT_VERSION) {
        return Err("contractVersion".to_owned());
    }
    if snapshot.session_id.is_empty()
        || snapshot.toast_id.is_empty()
        || snapshot.toast_seq == 0
        || snapshot.undo_token.is_empty()
        || snapshot.revision == 0
        || snapshot.affected_count == 0
    {
        return Err("toast identity/revision/count".to_owned());
    }
    if snapshot.expires_at_ms <= snapshot.issued_at_ms {
        return Err("expiresAtMs".to_owned());
    }
    Ok(())
}

pub(super) fn parse_auto_fit_toast(value: &Value) -> Result<AutoFitToastSnapshot, String> {
    check_forbidden(value)?;
    let snapshot: AutoFitToastSnapshot =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_toast(&snapshot)?;
    Ok(snapshot)
}

/// M3a 空请求（get_*）：只拒绝禁用隐私字段，其余未知字段按 v1 加法规则忽略。
pub(super) fn parse_empty_m3a_request(
    value: &Value,
) -> Result<crate::ipc::types::EmptyRequest, String> {
    check_forbidden(value)?;
    serde_json::from_value(value.clone()).map_err(|error| error.to_string())
}

pub(super) fn parse_undo_request(value: &Value) -> Result<UndoAutoFitToastRequest, String> {
    check_forbidden(value)?;
    require_keys(
        value,
        &["sessionId", "toastId", "undoToken", "expectedRevision"],
    )?;
    let request: UndoAutoFitToastRequest =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    if request.session_id.is_empty()
        || request.toast_id.is_empty()
        || request.undo_token.is_empty()
        || request.expected_revision == 0
    {
        return Err("request identity/revision".to_owned());
    }
    Ok(request)
}

pub(super) fn parse_get_auto_fit_state_response(
    value: &Value,
) -> Result<GetAutoFitStateResponse, String> {
    check_forbidden_response(value)?;
    require_keys(value, &["autoFitState"])?;
    let response: GetAutoFitStateResponse =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_auto_fit(&response.auto_fit_state)?;
    Ok(response)
}

pub(super) fn parse_get_auto_fit_toast_state_response(
    value: &Value,
) -> Result<GetAutoFitToastStateResponse, String> {
    check_forbidden_response(value)?;
    require_keys(value, &["toast"])?;
    if value["toast"].is_null() {
        return Ok(GetAutoFitToastStateResponse { toast: None });
    }
    let toast = parse_auto_fit_toast(&value["toast"])?;
    Ok(GetAutoFitToastStateResponse { toast: Some(toast) })
}

fn validate_undo_response(response: &UndoAutoFitToastResponse) -> Result<(), String> {
    response
        .undo_state
        .validate()
        .map_err(|error| error.to_string())?;
    if response.result == UndoAutoFitToastResult::StaleState {
        return Ok(());
    }
    let Some(toast) = &response.toast else {
        return Err("toast required".to_owned());
    };
    let phase = response.undo_state.phase;
    let ok = match response.result {
        UndoAutoFitToastResult::Undone => {
            toast.phase == AutoFitToastPhase::Consumed && phase == UndoPhase::Idle
        }
        UndoAutoFitToastResult::UndoFailedRetryRequired => {
            toast.phase == AutoFitToastPhase::UndoFailed && phase == UndoPhase::RetryRequired
        }
        UndoAutoFitToastResult::AlreadyConsumed => matches!(
            toast.phase,
            AutoFitToastPhase::Consumed | AutoFitToastPhase::UndoFailed
        ),
        UndoAutoFitToastResult::Expired => toast.phase == AutoFitToastPhase::Expired,
        UndoAutoFitToastResult::Superseded => toast.phase == AutoFitToastPhase::Superseded,
        UndoAutoFitToastResult::Busy => {
            toast.phase == AutoFitToastPhase::Shown && phase != UndoPhase::Idle
        }
        UndoAutoFitToastResult::StaleState => true,
    };
    if ok {
        Ok(())
    } else {
        Err("result/toast/undoState mismatch".to_owned())
    }
}

pub(super) fn parse_undo_response(value: &Value) -> Result<UndoAutoFitToastResponse, String> {
    check_forbidden_response(value)?;
    require_keys(value, &["result", "toast", "undoState"])?;
    let result: UndoAutoFitToastResult =
        serde_json::from_value(value["result"].clone()).map_err(|e| e.to_string())?;
    let toast = if value["toast"].is_null() {
        None
    } else {
        Some(parse_auto_fit_toast(&value["toast"])?)
    };
    let undo_state: UndoState =
        serde_json::from_value(value["undoState"].clone()).map_err(|e| e.to_string())?;
    let response = UndoAutoFitToastResponse {
        result,
        toast,
        undo_state,
    };
    validate_undo_response(&response)?;
    Ok(response)
}
