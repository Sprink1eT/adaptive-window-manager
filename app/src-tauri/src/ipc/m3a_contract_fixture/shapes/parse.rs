//! M3a 线缆解析器（仅测试）：与前端 m3a-auto-fit-mirror.ts 的 parse_* 对应。
//! 每条路径先递归拒绝禁用字段，再反序列化并做跨字段不变量校验。

use serde_json::Value;

use super::{
    AutoFitHoldResult, AutoFitSnapshot, AutoFitToastPhase, AutoFitToastSnapshot,
    GetAutoFitStateResponse, GetAutoFitToastStateResponse, OpenMainForUndoRequest,
    OpenMainForUndoResponse, OpenMainForUndoResult, ReportToastSurfaceEmptyRequest,
    ReportToastSurfaceEmptyResponse, ReportToastSurfaceEmptyResult, SetAutoFitToastHoldRequest,
    SetAutoFitToastHoldResponse, UndoAutoFitToastRequest, UndoAutoFitToastResponse,
    UndoAutoFitToastResult, AUTO_FIT_HARD_CAP_MS, FORBIDDEN_FIELDS,
};
use crate::ipc::error::{contracts_compatible, CONTRACT_VERSION};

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

pub(in crate::ipc::m3a_contract_fixture) fn parse_auto_fit(
    value: &Value,
) -> Result<AutoFitSnapshot, String> {
    check_forbidden(value)?;
    let snapshot: AutoFitSnapshot =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_auto_fit(&snapshot)?;
    Ok(snapshot)
}

/// fittedSize 只许 width/height 两字段且皆为正整数（防位置/身份旁路夹带）。
fn check_fitted_size_keys(value: &Value) -> Result<(), String> {
    let Some(object) = value["fittedSize"].as_object() else {
        if value["fittedSize"].is_null() {
            return Ok(());
        }
        return Err("fittedSize must be object".to_owned());
    };
    let ok = object.len() == 2 && object.contains_key("width") && object.contains_key("height");
    if ok {
        Ok(())
    } else {
        Err("fittedSize keys".to_owned())
    }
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
    if let Some(size) = &snapshot.fitted_size {
        if size.width == 0 || size.height == 0 {
            return Err("fittedSize must be positive".to_owned());
        }
    }
    let failed = snapshot.phase == AutoFitToastPhase::UndoFailed;
    if failed != snapshot.expires_at_ms.is_none() {
        return Err("expiresAtMs nullness".to_owned());
    }
    if failed != snapshot.failure_category.is_some() {
        return Err("failureCategory presence".to_owned());
    }
    match snapshot.expires_at_ms {
        Some(expires) => {
            let cap = snapshot
                .issued_at_ms
                .checked_add(AUTO_FIT_HARD_CAP_MS)
                .ok_or_else(|| "issuedAtMs bounds".to_owned())?;
            if expires <= snapshot.issued_at_ms || expires > cap {
                return Err("expiresAtMs bounds".to_owned());
            }
            if snapshot.held && (snapshot.phase != AutoFitToastPhase::Shown || expires != cap) {
                return Err("held requires shown at cap".to_owned());
            }
        }
        None => {
            if snapshot.held {
                return Err("held requires expiry".to_owned());
            }
        }
    }
    Ok(())
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_auto_fit_toast(
    value: &Value,
) -> Result<AutoFitToastSnapshot, String> {
    check_forbidden(value)?;
    check_fitted_size_keys(value)?;
    let snapshot: AutoFitToastSnapshot =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_toast(&snapshot)?;
    Ok(snapshot)
}

/// M3a 空请求（get_*）：只拒绝禁用隐私字段，其余未知字段按 v1 加法规则忽略。
pub(in crate::ipc::m3a_contract_fixture) fn parse_empty_m3a_request(
    value: &Value,
) -> Result<crate::ipc::types::EmptyRequest, String> {
    check_forbidden(value)?;
    serde_json::from_value(value.clone()).map_err(|error| error.to_string())
}

fn validate_bound(
    session_id: &str,
    toast_id: &str,
    token: &str,
    revision: u64,
) -> Result<(), String> {
    if session_id.is_empty() || toast_id.is_empty() || token.is_empty() || revision == 0 {
        return Err("request identity/revision".to_owned());
    }
    Ok(())
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_undo_request(
    value: &Value,
) -> Result<UndoAutoFitToastRequest, String> {
    check_forbidden(value)?;
    require_keys(
        value,
        &["sessionId", "toastId", "undoToken", "expectedRevision"],
    )?;
    let request: UndoAutoFitToastRequest =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_bound(
        &request.session_id,
        &request.toast_id,
        &request.undo_token,
        request.expected_revision,
    )?;
    Ok(request)
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_open_main_request(
    value: &Value,
) -> Result<OpenMainForUndoRequest, String> {
    check_forbidden(value)?;
    require_keys(
        value,
        &["sessionId", "toastId", "undoToken", "expectedRevision"],
    )?;
    let request: OpenMainForUndoRequest =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_bound(
        &request.session_id,
        &request.toast_id,
        &request.undo_token,
        request.expected_revision,
    )?;
    Ok(request)
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_hold_request(
    value: &Value,
) -> Result<SetAutoFitToastHoldRequest, String> {
    check_forbidden(value)?;
    require_keys(
        value,
        &[
            "sessionId",
            "toastId",
            "undoToken",
            "expectedRevision",
            "action",
        ],
    )?;
    let request: SetAutoFitToastHoldRequest =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_bound(
        &request.session_id,
        &request.toast_id,
        &request.undo_token,
        request.expected_revision,
    )?;
    Ok(request)
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_get_auto_fit_state_response(
    value: &Value,
) -> Result<GetAutoFitStateResponse, String> {
    check_forbidden(value)?;
    require_keys(value, &["autoFitState"])?;
    let response: GetAutoFitStateResponse =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    validate_auto_fit(&response.auto_fit_state)?;
    Ok(response)
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_get_auto_fit_toast_state_response(
    value: &Value,
) -> Result<GetAutoFitToastStateResponse, String> {
    check_forbidden(value)?;
    require_keys(value, &["toast"])?;
    if value["toast"].is_null() {
        return Ok(GetAutoFitToastStateResponse { toast: None });
    }
    let toast = parse_auto_fit_toast(&value["toast"])?;
    Ok(GetAutoFitToastStateResponse { toast: Some(toast) })
}

fn parse_toast_field(value: &Value) -> Result<Option<AutoFitToastSnapshot>, String> {
    if value["toast"].is_null() {
        Ok(None)
    } else {
        Ok(Some(parse_auto_fit_toast(&value["toast"])?))
    }
}

fn require_phase(
    toast: &Option<AutoFitToastSnapshot>,
    allowed: &[AutoFitToastPhase],
) -> Result<(), String> {
    match toast {
        Some(snapshot) if allowed.contains(&snapshot.phase) => Ok(()),
        _ => Err("toast phase mismatch".to_owned()),
    }
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_undo_response(
    value: &Value,
) -> Result<UndoAutoFitToastResponse, String> {
    check_forbidden(value)?;
    require_keys(value, &["result", "toast"])?;
    let result: UndoAutoFitToastResult =
        serde_json::from_value(value["result"].clone()).map_err(|e| e.to_string())?;
    let toast = parse_toast_field(value)?;
    match result {
        UndoAutoFitToastResult::StaleState => {}
        UndoAutoFitToastResult::Undone => require_phase(&toast, &[AutoFitToastPhase::Consumed])?,
        UndoAutoFitToastResult::UndoFailedRetryRequired => {
            require_phase(&toast, &[AutoFitToastPhase::UndoFailed])?
        }
        UndoAutoFitToastResult::AlreadyConsumed => require_phase(
            &toast,
            &[
                AutoFitToastPhase::Consumed,
                AutoFitToastPhase::UndoFailed,
                AutoFitToastPhase::Closed,
            ],
        )?,
        UndoAutoFitToastResult::Expired => require_phase(&toast, &[AutoFitToastPhase::Expired])?,
        UndoAutoFitToastResult::Superseded => {
            require_phase(&toast, &[AutoFitToastPhase::Superseded])?
        }
        UndoAutoFitToastResult::Busy => require_phase(&toast, &[AutoFitToastPhase::Shown])?,
    }
    Ok(UndoAutoFitToastResponse { result, toast })
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_hold_response(
    value: &Value,
) -> Result<SetAutoFitToastHoldResponse, String> {
    check_forbidden(value)?;
    require_keys(value, &["result", "toast"])?;
    let result: AutoFitHoldResult =
        serde_json::from_value(value["result"].clone()).map_err(|e| e.to_string())?;
    let toast = parse_toast_field(value)?;
    match result {
        AutoFitHoldResult::StaleState => {}
        AutoFitHoldResult::Held | AutoFitHoldResult::AlreadyHeld => {
            require_phase(&toast, &[AutoFitToastPhase::Shown])?;
            if !toast
                .as_ref()
                .map(|snapshot| snapshot.held)
                .unwrap_or(false)
            {
                return Err("held result requires held snapshot".to_owned());
            }
        }
        AutoFitHoldResult::Released | AutoFitHoldResult::AlreadyReleased => {
            require_phase(&toast, &[AutoFitToastPhase::Shown])?;
            if toast.as_ref().map(|snapshot| snapshot.held).unwrap_or(true) {
                return Err("released result requires unheld snapshot".to_owned());
            }
        }
        AutoFitHoldResult::Expired => require_phase(&toast, &[AutoFitToastPhase::Expired])?,
        AutoFitHoldResult::Superseded => require_phase(&toast, &[AutoFitToastPhase::Superseded])?,
        AutoFitHoldResult::AlreadyConsumed => require_phase(
            &toast,
            &[
                AutoFitToastPhase::Consumed,
                AutoFitToastPhase::UndoFailed,
                AutoFitToastPhase::Closed,
            ],
        )?,
    }
    Ok(SetAutoFitToastHoldResponse { result, toast })
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_open_main_response(
    value: &Value,
) -> Result<OpenMainForUndoResponse, String> {
    check_forbidden(value)?;
    require_keys(value, &["result", "toast"])?;
    let result: OpenMainForUndoResult =
        serde_json::from_value(value["result"].clone()).map_err(|e| e.to_string())?;
    let toast = parse_toast_field(value)?;
    match result {
        OpenMainForUndoResult::StaleState => {}
        OpenMainForUndoResult::Opened => require_phase(&toast, &[AutoFitToastPhase::UndoFailed])?,
        OpenMainForUndoResult::NotFailed => require_phase(
            &toast,
            &[
                AutoFitToastPhase::Shown,
                AutoFitToastPhase::Consumed,
                AutoFitToastPhase::Closed,
            ],
        )?,
        OpenMainForUndoResult::Expired => require_phase(&toast, &[AutoFitToastPhase::Expired])?,
        OpenMainForUndoResult::Superseded => {
            require_phase(&toast, &[AutoFitToastPhase::Superseded])?
        }
    }
    Ok(OpenMainForUndoResponse { result, toast })
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_report_toast_surface_empty_request(
    value: &Value,
) -> Result<ReportToastSurfaceEmptyRequest, String> {
    check_forbidden(value)?;
    require_keys(value, &["sessionId", "lastToastSeq", "lastRevision"])?;
    let request: ReportToastSurfaceEmptyRequest =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    if request.session_id.is_empty()
        || ((request.last_toast_seq == 0) != (request.last_revision == 0))
    {
        return Err("request session/watermark".to_owned());
    }
    Ok(request)
}

pub(in crate::ipc::m3a_contract_fixture) fn parse_report_toast_surface_empty_response(
    value: &Value,
) -> Result<ReportToastSurfaceEmptyResponse, String> {
    check_forbidden(value)?;
    require_keys(value, &["result", "toast"])?;
    let result: ReportToastSurfaceEmptyResult =
        serde_json::from_value(value["result"].clone()).map_err(|e| e.to_string())?;
    let toast = parse_toast_field(value)?;
    match result {
        ReportToastSurfaceEmptyResult::StaleState => {}
        ReportToastSurfaceEmptyResult::Hidden => {
            if let Some(snapshot) = &toast {
                let terminal = matches!(
                    snapshot.phase,
                    AutoFitToastPhase::Consumed
                        | AutoFitToastPhase::Expired
                        | AutoFitToastPhase::Superseded
                        | AutoFitToastPhase::Closed
                );
                if !terminal {
                    return Err("hidden requires terminal or null toast".to_owned());
                }
            }
        }
        ReportToastSurfaceEmptyResult::StillActive => require_phase(
            &toast,
            &[AutoFitToastPhase::Shown, AutoFitToastPhase::UndoFailed],
        )?,
    }
    Ok(ReportToastSurfaceEmptyResponse { result, toast })
}
