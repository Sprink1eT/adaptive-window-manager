//! M3a 服务层单测（#170）：授权矩阵/失败映射与纯提示服务的检查顺序、
//! 到期、悬停与开主窗判定（时刻注入直测，不经 Fake 后端）。

use super::super::auto_fit_toast::{AutoFitToastService, BoundUndoBegin, ToastEffects};
use crate::ipc::auto_fit::{
    failure_category_for_reason_code, logical_fitted_size, reject_forbidden_fields, require_caller,
    AutoFitAction, AutoFitHoldAction, AutoFitHoldResult, AutoFitToastHold, AutoFitToastPhase,
    FailureCategory, FittedSize, OpenMainForUndoRequest, OpenMainForUndoResult,
    ReportToastSurfaceEmptyRequest, ReportToastSurfaceEmptyResult, SetAutoFitToastHoldRequest,
    UndoAutoFitToastRequest, UndoAutoFitToastResult, AUTO_FIT_TOAST_LABEL, MAIN_WINDOW_LABEL,
};

const SESSION: &str = "session-1";
const M3A_FIXTURE: &str = include_str!("../../../../ui/src/ipc/fixtures/m3a-auto-fit-v1.json");

fn undo_req(snap: &crate::ipc::auto_fit::AutoFitToastSnapshot) -> UndoAutoFitToastRequest {
    UndoAutoFitToastRequest {
        session_id: snap.session_id.clone(),
        toast_id: snap.toast_id.clone(),
        undo_token: snap.undo_token.clone(),
        expected_revision: snap.revision,
    }
}

fn service() -> AutoFitToastService {
    let mut service = AutoFitToastService::new(SESSION.to_owned(), 1000);
    service.toast_surface_created(
        "00000000000000000000000000000001".into(),
        1000,
        &mut ToastEffects::default(),
    );
    service
}

fn surface_request(last_toast_seq: u64, last_revision: u64) -> ReportToastSurfaceEmptyRequest {
    ReportToastSurfaceEmptyRequest {
        surface_epoch: "00000000000000000000000000000001".into(),
        session_id: SESSION.to_owned(),
        last_toast_seq,
        last_revision,
    }
}

fn issued(svc: &mut AutoFitToastService) -> crate::ipc::auto_fit::AutoFitToastSnapshot {
    let mut effects = ToastEffects::default();
    svc.issue(
        1,
        1,
        Some(FittedSize {
            width: 820,
            height: 640,
        }),
        1000,
        &mut effects,
    )
}

#[test]
fn 授权矩阵八乘四与样例逐格一致() {
    let doc: serde_json::Value = serde_json::from_str(M3A_FIXTURE).expect("样例合法");
    let actions = [
        AutoFitAction::GetAutoFitState,
        AutoFitAction::GetAutoFitToastState,
        AutoFitAction::UndoAutoFitToast,
        AutoFitAction::SetAutoFitToastHold,
        AutoFitAction::OpenMainForUndo,
        AutoFitAction::ReportToastSurfaceEmpty,
        AutoFitAction::AutoFitStateChangedEvent,
        AutoFitAction::AutoFitToastChangedEvent,
    ];
    let cases = doc["authorization"]["cases"].as_array().expect("矩阵cases");
    assert_eq!(cases.len(), actions.len() * 4);
    let mut seen = std::collections::HashSet::new();
    for case in cases {
        let label = case["callerLabel"].as_str().unwrap();
        let action_name = case["action"].as_str().unwrap();
        let allowed = case["allowed"].as_bool().unwrap();
        assert!(seen.insert((action_name, label)));
        let matched = actions
            .iter()
            .find(|action| {
                let key = match action {
                    AutoFitAction::GetAutoFitState => "command:get_auto_fit_state",
                    AutoFitAction::GetAutoFitToastState => "command:get_auto_fit_toast_state",
                    AutoFitAction::UndoAutoFitToast => "command:undo_auto_fit_toast",
                    AutoFitAction::SetAutoFitToastHold => "command:set_auto_fit_toast_hold",
                    AutoFitAction::OpenMainForUndo => "command:open_main_for_undo",
                    AutoFitAction::ReportToastSurfaceEmpty => "command:report_toast_surface_empty",
                    // #214 两个新动作由 m3a-toast-hover-v1.json 的授权矩阵另行锁定，不在本表。
                    AutoFitAction::DismissAutoFitToast => "command:dismiss_auto_fit_toast",
                    AutoFitAction::RenewToastSurfaceLease => "command:renew_toast_surface_lease",
                    AutoFitAction::AutoFitStateChangedEvent => "event:ipc://auto-fit-state-changed",
                    AutoFitAction::AutoFitToastChangedEvent => "event:ipc://auto-fit-toast-changed",
                };
                key == action_name
            })
            .expect("样例动作必在映射表");
        assert_eq!(matched.allows(label), allowed, "{action_name} @ {label}");
    }
    // 未授权错误形状与样例 errors 第一条同形。
    let err = require_caller(AUTO_FIT_TOAST_LABEL, MAIN_WINDOW_LABEL).unwrap_err();
    let wire = serde_json::to_value(&err).unwrap();
    assert_eq!(wire["code"], "invalid_argument");
    assert_eq!(wire["field"], "caller");
    assert_eq!(wire["reason"], "unauthorized_caller");
    assert!(require_caller(MAIN_WINDOW_LABEL, MAIN_WINDOW_LABEL).is_ok());
}

#[test]
fn 失败分类映射与样例表逐项一致且未识别降级() {
    let doc: serde_json::Value = serde_json::from_str(M3A_FIXTURE).expect("样例合法");
    for row in doc["failure_category_mapping"].as_array().expect("映射表") {
        let code = row["reasonCode"].as_str().unwrap();
        let expected = row["failureCategory"].as_str().unwrap();
        let actual = serde_json::to_value(failure_category_for_reason_code(Some(code))).unwrap();
        assert_eq!(actual.as_str().unwrap(), expected, "{code}");
    }
    assert_eq!(
        failure_category_for_reason_code(Some("restore_failed")),
        FailureCategory::Unknown
    );
    assert_eq!(
        failure_category_for_reason_code(None),
        FailureCategory::Unknown
    );
    assert_eq!(
        failure_category_for_reason_code(Some("state_mismatch")),
        FailureCategory::Unknown
    );
    assert_eq!(
        failure_category_for_reason_code(Some("identity_mismatch")),
        FailureCategory::Unknown
    );
}

#[path = "auto_fit_toast_service_extra.rs"]
mod extra;
