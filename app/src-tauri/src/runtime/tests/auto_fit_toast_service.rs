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
    AutoFitToastService::new(SESSION.to_owned(), 1000)
}

fn surface_request(last_toast_seq: u64, last_revision: u64) -> ReportToastSurfaceEmptyRequest {
    ReportToastSurfaceEmptyRequest {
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

#[test]
fn 逻辑尺寸按dpi换算且无dpi省略() {
    let size = logical_fitted_size(1000, 500, Some(192)).expect("有 DPI 应换算");
    assert_eq!((size.width, size.height), (500, 250));
    assert_eq!(logical_fitted_size(800, 600, Some(96)).unwrap().width, 800);
    assert!(logical_fitted_size(800, 600, None).is_none());
    assert!(logical_fitted_size(800, 600, Some(0)).is_none());
    assert!(logical_fitted_size(0, 600, Some(96)).is_none());
}

#[test]
fn 禁用字段递归拒收且提示快照零泄露键() {
    let bad: serde_json::Value = serde_json::from_str(r#"{"toast":{"windowId":"win-1"}}"#).unwrap();
    let err = reject_forbidden_fields(&bad).unwrap_err();
    assert_eq!(err.to_string(), "请求不合契约");
    let mut svc = service();
    let snap = issued(&mut svc);
    let wire = serde_json::to_value(&snap).unwrap();
    fn keys(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, item) in map {
                    out.push(key.clone());
                    keys(item, out);
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|i| keys(i, out)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    keys(&wire, &mut all);
    for leak in [
        "windowId",
        "reasonCode",
        "undoState",
        "lastFailure",
        "title",
    ] {
        assert!(!all.iter().any(|k| k == leak), "提示快照不得含 {leak}");
    }
    snap.validate().expect("签发快照应合契约不变量");
}

#[test]
fn 服务层签发与检查顺序_令牌先于相位且终态精确反馈() {
    let mut svc = service();
    let snap = issued(&mut svc);
    assert_eq!(snap.toast_seq, 1);
    assert_eq!(snap.revision, 1);
    assert_eq!(snap.expires_at_ms, Some(11_000));
    let mut effects = ToastEffects::default();
    // 伪造令牌（⑤ 先于相位）：stale + 当前快照，不消费。
    let forged = UndoAutoFitToastRequest {
        undo_token: "forged".into(),
        ..undo_req(&snap)
    };
    match svc.check_bound_undo(&forged, 2000, true, Some(1), &mut effects) {
        BoundUndoBegin::Done(resp) => {
            assert_eq!(resp.result, UndoAutoFitToastResult::StaleState);
            assert_eq!(resp.toast.unwrap().phase, AutoFitToastPhase::Shown);
        }
        BoundUndoBegin::Execute { .. } => panic!("伪造令牌绝不执行"),
    }
    // 错会话 / 未知轮：stale + null（不泄露跨会话快照）。
    let wrong_session = UndoAutoFitToastRequest {
        session_id: "other".into(),
        ..undo_req(&snap)
    };
    match svc.check_bound_undo(&wrong_session, 2000, true, Some(1), &mut effects) {
        BoundUndoBegin::Done(resp) => assert!(resp.toast.is_none()),
        BoundUndoBegin::Execute { .. } => panic!("错会话绝不执行"),
    }
    // 忙（⑨）：不消费修订不变。
    match svc.check_bound_undo(&undo_req(&snap), 2000, false, Some(1), &mut effects) {
        BoundUndoBegin::Done(resp) => {
            assert_eq!(resp.result, UndoAutoFitToastResult::Busy);
            assert_eq!(resp.toast.unwrap().revision, 1);
        }
        BoundUndoBegin::Execute { .. } => panic!("忙时不执行"),
    }
    // 绑定组不是最新（⑩）：推 superseded。
    match svc.check_bound_undo(&undo_req(&snap), 2000, true, Some(2), &mut effects) {
        BoundUndoBegin::Done(resp) => assert_eq!(resp.result, UndoAutoFitToastResult::Superseded),
        BoundUndoBegin::Execute { .. } => panic!("非最新组不执行"),
    }
    // 迟到重复点击（⑥）：期望修订 1 ≤ 终态修订 2 → already_consumed 精确反馈（此处复核 superseded 同理）。
    let late = svc.check_bound_undo(&undo_req(&snap), 3000, true, Some(2), &mut effects);
    match late {
        BoundUndoBegin::Done(resp) => assert_eq!(resp.result, UndoAutoFitToastResult::Superseded),
        BoundUndoBegin::Execute { .. } => panic!("终态不执行"),
    }
}

#[test]
fn 服务层到期推进与过期不撤销() {
    let mut svc = service();
    let snap = issued(&mut svc);
    let mut effects = ToastEffects::default();
    // ⑧ 刚好达截止即过期（now >= expires），且绝不进执行段。
    match svc.check_bound_undo(&undo_req(&snap), 11_000, true, Some(1), &mut effects) {
        BoundUndoBegin::Done(resp) => {
            assert_eq!(resp.result, UndoAutoFitToastResult::Expired);
            let toast = resp.toast.unwrap();
            assert_eq!(toast.phase, AutoFitToastPhase::Expired);
            assert_eq!(toast.revision, 2);
        }
        BoundUndoBegin::Execute { .. } => panic!("过期提示绝不撤销"),
    }
    assert!(effects.fallback.is_some(), "过期应启动失联兜底");
}

#[test]
fn 服务层悬停暂停_冻结剩余并按剩余接着走() {
    let mut svc = service();
    let snap = issued(&mut svc);
    let req = |action, revision| SetAutoFitToastHoldRequest {
        session_id: snap.session_id.clone(),
        toast_id: snap.toast_id.clone(),
        undo_token: snap.undo_token.clone(),
        expected_revision: revision,
        action,
    };
    let mut effects = ToastEffects::default();
    // 签发 1000、截止 11000；2000 进入：冻结剩余 9000，暂停到 32000，截止 = 2000 + 30000 + 9000。
    let held = svc.set_hold(&req(AutoFitHoldAction::Hold, 1), 2000, &mut effects);
    let toast = held.toast.clone().unwrap();
    assert_eq!(held.result, AutoFitHoldResult::Held);
    assert!(toast.held && toast.revision == 2 && toast.expires_at_ms == Some(41_000));
    assert_eq!(
        toast.hold,
        Some(AutoFitToastHold {
            started_at_ms: 2000,
            resume_at_ms: 32_000,
            remaining_ms: 9000
        })
    );
    assert_eq!(toast.lifetime_ms, Some(10_000));
    let again = svc.set_hold(&req(AutoFitHoldAction::Hold, 2), 3000, &mut effects);
    assert_eq!(again.result, AutoFitHoldResult::AlreadyHeld);
    assert_eq!(again.toast.unwrap().revision, 2, "已悬停再 hold 不续期");
    // 暂停期内（5000 < 32000）离开：截止 = now + 冻结的剩余。
    let released = svc.set_hold(&req(AutoFitHoldAction::Release, 2), 5000, &mut effects);
    let toast = released.toast.unwrap();
    assert!(!toast.held && toast.hold.is_none() && toast.revision == 3);
    assert_eq!(toast.expires_at_ms, Some(14_000));
    let rel2 = svc.set_hold(&req(AutoFitHoldAction::Release, 3), 5500, &mut effects);
    assert_eq!(rel2.result, AutoFitHoldResult::AlreadyReleased);
    assert_eq!(rel2.toast.unwrap().revision, 3, "未悬停再 release 幂等");
    // 第二次悬停单独计 30 秒，不受签发 60 秒内的任何上限约束：6000 进入，剩余 8000。
    let second = svc.set_hold(&req(AutoFitHoldAction::Hold, 3), 6000, &mut effects);
    assert_eq!(second.toast.unwrap().expires_at_ms, Some(44_000));
    // 暂停期满后离开（36000 = resumeAt）：倒数已恢复，截止不变。
    let late = svc.set_hold(&req(AutoFitHoldAction::Release, 4), 36_000, &mut effects);
    let toast = late.toast.unwrap();
    assert!(!toast.held && toast.expires_at_ms == Some(44_000) && toast.revision == 5);
    // 37000 再悬停：剩余 7000，截止 37000 + 30000 + 7000 = 74000；一直悬停到截止，
    // 到点后 release 先推进 expired。
    let third = svc.set_hold(&req(AutoFitHoldAction::Hold, 5), 37_000, &mut effects);
    assert_eq!(third.toast.unwrap().expires_at_ms, Some(74_000));
    let topped = svc.set_hold(&req(AutoFitHoldAction::Release, 6), 74_000, &mut effects);
    assert_eq!(topped.result, AutoFitHoldResult::Expired);
    assert_eq!(topped.toast.unwrap().phase, AutoFitToastPhase::Expired);
}

#[test]
fn 服务层开主窗仅失败态且修订相等() {
    let mut svc = service();
    let snap = issued(&mut svc);
    let open_req = |revision| OpenMainForUndoRequest {
        session_id: snap.session_id.clone(),
        toast_id: snap.toast_id.clone(),
        undo_token: snap.undo_token.clone(),
        expected_revision: revision,
    };
    assert_eq!(
        svc.open_main_for_undo(&open_req(1)).result,
        OpenMainForUndoResult::NotFailed
    );
    // 推进到 undo_failed（消耗 + 失败两段修订到 3）。
    let mut effects = ToastEffects::default();
    svc.accept_bound_undo(&snap.toast_id, 2000, &mut effects);
    svc.finish_bound_undo(
        &snap.toast_id,
        true,
        Some("elevated_window"),
        2000,
        &mut effects,
    );
    let failed = svc.latest().unwrap();
    assert_eq!(failed.phase, AutoFitToastPhase::UndoFailed);
    assert_eq!(failed.revision, 3);
    assert_eq!(failed.expires_at_ms, None);
    assert_eq!(
        failed.failure_category,
        Some(FailureCategory::BlockedBySystem)
    );
    assert_eq!(
        svc.open_main_for_undo(&open_req(3)).result,
        OpenMainForUndoResult::Opened
    );
    assert_eq!(
        svc.open_main_for_undo(&open_req(2)).result,
        OpenMainForUndoResult::StaleState,
        "失败态旧修订不打开"
    );
    let active = svc.report_toast_surface_empty(&surface_request(1, 3), 2900, &mut effects);
    assert_eq!(active.result, ReportToastSurfaceEmptyResult::StillActive);
    assert_eq!(active.toast, Some(failed));
    assert!(effects.fallback.is_none());
    // 主窗放弃收尾 → closed；closed 后开主窗回 not_failed 绝不复活。
    svc.sync_abandoned(Some(1), 3000, &mut effects);
    let closed = svc.latest().unwrap();
    assert_eq!(closed.phase, AutoFitToastPhase::Closed);
    assert_eq!(
        closed.expires_at_ms,
        Some(3000),
        "closed 的数值截止恢复为 max(now, issued+1)，不再有 60 秒硬上限"
    );
    assert_eq!(closed.failure_category, None);
    assert_eq!(
        svc.open_main_for_undo(&open_req(4)).result,
        OpenMainForUndoResult::NotFailed
    );
}

#[test]
fn 第二轮撤销后旧卡仍可见时不得提前隐藏整窗() {
    let mut svc = service();
    let first = issued(&mut svc);
    let mut effects = ToastEffects::default();
    let second = svc.issue(2, 1, None, 2000, &mut effects);
    assert!(matches!(
        svc.check_bound_undo(&undo_req(&second), 2100, true, Some(2), &mut effects),
        BoundUndoBegin::Execute { .. }
    ));
    svc.accept_bound_undo(&second.toast_id, 2100, &mut effects);
    assert!(effects.fallback.is_none(), "恢复在途不可启动兜底");
    let mut finish = ToastEffects::default();
    let response = svc.finish_bound_undo(&second.toast_id, false, None, 2150, &mut finish);
    assert_eq!(response.result, UndoAutoFitToastResult::Undone);
    assert_eq!(first.expires_at_ms, Some(11000));
    assert!(finish.confirmed_empty.is_none(), "未报告空面不提前隐藏");
    let timer = finish.fallback.unwrap();
    assert!(
        !svc.toast_hide_fallback_due(timer, 3500),
        "3500ms 时 A 尚能展示到 11000ms"
    );
    assert!(!svc.toast_hide_fallback_due(timer, 67149));
    let mut reported = ToastEffects::default();
    let result = svc.report_toast_surface_empty(&surface_request(2, 2), 11000, &mut reported);
    assert_eq!(result.result, ReportToastSurfaceEmptyResult::Hidden);
    assert!(reported.fallback.is_none(), "空面报告不重置兜底");
    assert!(svc.toast_hide_fallback_due(timer, 67150));
}

#[test]
fn 空面核对会话和水位在到期推进之前() {
    use ReportToastSurfaceEmptyResult::{Hidden, StaleState, StillActive};

    let mut svc = service();
    let mut effects = ToastEffects::default();
    assert_eq!(
        svc.report_toast_surface_empty(&surface_request(0, 0), 1000, &mut effects)
            .result,
        Hidden
    );
    let first = issued(&mut svc);
    let mut wrong_session = surface_request(1, 1);
    wrong_session.session_id = "old-session".to_owned();
    let wrong_session = svc.report_toast_surface_empty(&wrong_session, 11000, &mut effects);
    assert_eq!(wrong_session.result, StaleState);
    assert_eq!(wrong_session.toast, None);
    let stale = svc.report_toast_surface_empty(&surface_request(0, 0), 11000, &mut effects);
    assert_eq!(stale.result, StaleState);
    assert_eq!(stale.toast.as_ref(), Some(&first));
    let early = svc.report_toast_surface_empty(&surface_request(1, 1), 10999, &mut effects);
    assert_eq!(early.result, StillActive);
    let due = svc.report_toast_surface_empty(&surface_request(1, 1), 11000, &mut effects);
    assert_eq!(due.result, Hidden);
    let expired = due.toast.unwrap();
    assert_eq!(
        (expired.phase, expired.revision),
        (AutoFitToastPhase::Expired, 2)
    );
    let timer = effects.fallback.unwrap();
    assert!(!svc.toast_hide_fallback_due(timer, 75999));
    assert!(svc.toast_hide_fallback_due(timer, 76000));
    // 主线程开始执行前若签发新轮，报告与兜底的旧水位都失去隐藏资格。
    svc.issue(2, 1, None, 76000, &mut ToastEffects::default());
    assert!(!svc.can_hide_toast_surface(timer.watermark));
    assert!(!svc.toast_hide_fallback_due(timer, 76000));
}

#[test]
fn 悬停后被取代时兜底只归最新可藏终态() {
    let mut svc = service();
    let first = issued(&mut svc);
    let mut effects = ToastEffects::default();
    svc.set_hold(
        &SetAutoFitToastHoldRequest {
            session_id: first.session_id,
            toast_id: first.toast_id.clone(),
            undo_token: first.undo_token,
            expected_revision: first.revision,
            action: AutoFitHoldAction::Hold,
        },
        2000,
        &mut effects,
    );
    assert_eq!(
        svc.report_toast_surface_empty(&surface_request(1, 1), 2500, &mut effects)
            .result,
        ReportToastSurfaceEmptyResult::StaleState
    );
    assert_eq!(
        svc.report_toast_surface_empty(&surface_request(1, 2), 2600, &mut effects)
            .result,
        ReportToastSurfaceEmptyResult::StillActive
    );
    let second = svc.issue(2, 1, None, 3000, &mut effects);
    assert_eq!(
        svc.record(&first.toast_id).snapshot.phase,
        AutoFitToastPhase::Superseded
    );
    assert!(effects.fallback.is_none());
    assert_eq!(second.toast_seq, 2);
    assert!(svc.expire_if_due(13000, &mut effects));
    let timer = effects.fallback.unwrap();
    assert!(!svc.toast_hide_fallback_due(timer, 77999));
    assert!(svc.toast_hide_fallback_due(timer, 78000));
}

#[test]
fn 旧轮在途和失败都保护叠放面直到主窗收尾() {
    let mut svc = service();
    let first = issued(&mut svc);
    let mut effects = ToastEffects::default();
    svc.accept_bound_undo(&first.toast_id, 2000, &mut effects);
    assert_eq!(
        svc.report_toast_surface_empty(&surface_request(1, 2), 3000, &mut effects)
            .result,
        ReportToastSurfaceEmptyResult::StaleState
    );
    svc.issue(2, 1, None, 3000, &mut effects);
    assert!(svc.expire_if_due(13000, &mut effects));
    assert!(effects.fallback.is_none());
    svc.finish_bound_undo(
        &first.toast_id,
        true,
        Some("window_gone"),
        15000,
        &mut effects,
    );
    let result = svc.report_toast_surface_empty(&surface_request(2, 2), 80000, &mut effects);
    assert_eq!(result.result, ReportToastSurfaceEmptyResult::StaleState);
    assert!(effects.fallback.is_none());
    assert!(!svc.can_hide_toast_surface((2, 2)));
    use super::super::auto_fit_toast_surface::ToastHideBlocker;
    svc.block_toast_surface_hide(&first.toast_id, ToastHideBlocker::Restoring);
    assert!(svc.toast_restore_pending(Some(1)));
    assert!(!svc.can_hide_toast_surface((2, 2)));
    svc.sync_retry_result(Some(1), true, Some("access_denied"), 80001, &mut effects);
    assert!(!svc.toast_restore_pending(Some(1)));
    assert!(effects.fallback.is_none());
    svc.sync_abandoned(Some(1), 81000, &mut effects);
    assert_eq!(
        effects.emits.last().unwrap().phase,
        AutoFitToastPhase::Closed
    );
    assert!(effects.confirmed_empty.is_none(), "失败收尾不得复用旧报告");
    let timer = effects.fallback.unwrap();
    assert_eq!(timer.watermark, (2, 2));
    assert!(!svc.toast_hide_fallback_due(timer, 145999));
    assert!(svc.toast_hide_fallback_due(timer, 146000));
}

#[test]
fn 迟到恢复错误不得复活被取代的旧轮() {
    let (runtime, _) = super::build_runtime(super::super::LaunchMode::Normal, false);
    let mut effects = ToastEffects::default();
    let first = {
        let mut svc = runtime.lock_toast_service();
        let first = svc.issue(1, 1, None, 1000, &mut effects);
        svc.accept_bound_undo(&first.toast_id, 2000, &mut effects);
        svc.issue(2, 1, None, 3000, &mut effects);
        svc.expire_if_due(13000, &mut effects);
        first
    };
    runtime.settle_restore_error(&first.toast_id);
    let svc = runtime.lock_toast_service();
    let old = &svc.record(&first.toast_id).snapshot;
    assert_eq!(old.phase, AutoFitToastPhase::Consumed);
    assert_eq!(old.revision, 2);
    assert!(svc.can_hide_toast_surface((2, 2)));
}

#[test]
fn 接受推进只发一次consumed且收尾成功不重发() {
    let mut svc = service();
    let snap = issued(&mut svc);
    let mut effects = ToastEffects::default();
    // 检查通过（Execute）本身不改相位、不发射；接受推进才发 consumed 一次。
    match svc.check_bound_undo(&undo_req(&snap), 2000, true, Some(1), &mut effects) {
        BoundUndoBegin::Execute { toast_id } => {
            assert!(effects.emits.is_empty(), "检查阶段不得发射");
            svc.accept_bound_undo(&toast_id, 2000, &mut effects);
            assert_eq!(effects.emits.len(), 1, "接受推进恰发一次 consumed");
            assert_eq!(effects.emits[0].phase, AutoFitToastPhase::Consumed);
            assert_eq!(effects.emits[0].revision, 2);
            // 成功收尾：不再发射同一修订，从此刻起计失联兜底。
            let mut finish_effects = ToastEffects::default();
            let resp = svc.finish_bound_undo(&toast_id, false, None, 3000, &mut finish_effects);
            assert_eq!(resp.result, UndoAutoFitToastResult::Undone);
            assert!(
                finish_effects.emits.is_empty(),
                "成功路径绝不重复发射 consumed"
            );
            let timer = finish_effects.fallback.expect("应启动兜底");
            assert_eq!(timer.deadline_ms, 68000);
            assert_eq!(timer.watermark, (snap.toast_seq, 2));
        }
        BoundUndoBegin::Done(_) => panic!("合法绑定撤销应进 Execute"),
    }
    // 失败收尾：正常推进 consumed → undo_failed（修订再 +1）并发射事件。
    let mut svc2 = service();
    let snap2 = issued(&mut svc2);
    let mut effects2 = ToastEffects::default();
    let toast_id =
        match svc2.check_bound_undo(&undo_req(&snap2), 2000, true, Some(1), &mut effects2) {
            BoundUndoBegin::Execute { toast_id } => toast_id,
            BoundUndoBegin::Done(_) => panic!("应进 Execute"),
        };
    svc2.accept_bound_undo(&toast_id, 2000, &mut effects2);
    let mut finish2 = ToastEffects::default();
    let resp = svc2.finish_bound_undo(&toast_id, true, Some("window_gone"), 3000, &mut finish2);
    assert_eq!(resp.result, UndoAutoFitToastResult::UndoFailedRetryRequired);
    assert_eq!(finish2.emits.len(), 1);
    assert_eq!(finish2.emits[0].phase, AutoFitToastPhase::UndoFailed);
    assert_eq!(finish2.emits[0].revision, 3);
    assert!(finish2.fallback.is_none(), "失败常驻不调度隐藏");
}

#[test]
fn 慢撤销只在匹配空面报告后立即复核隐藏() {
    for (seq, revision, failed, superseded, expected) in [
        (1, 2, false, false, Some((1, 2))),
        (1, 1, false, false, None),
        (1, 2, true, false, None),
        (1, 2, false, true, None),
    ] {
        let mut svc = service();
        let first = issued(&mut svc);
        let mut effects = ToastEffects::default();
        svc.accept_bound_undo(&first.toast_id, 2000, &mut effects);
        let report =
            svc.report_toast_surface_empty(&surface_request(seq, revision), 4000, &mut effects);
        assert_eq!(report.result, ReportToastSurfaceEmptyResult::StaleState);
        assert_eq!(effects.confirmed_empty, None);
        if superseded {
            svc.issue(2, 1, None, 4500, &mut effects);
        }
        svc.finish_bound_undo(&first.toast_id, failed, None, 5000, &mut effects);
        assert_eq!(effects.confirmed_empty, expected);
        if !failed && !superseded {
            assert_eq!(effects.fallback.unwrap().deadline_ms, 70000);
        } else {
            assert!(effects.fallback.is_none());
        }
    }
}

#[test]
fn 在途错会话不得触发收尾隐藏且匹配报告不能盖住新轮() {
    for valid in [false, true] {
        let mut svc = service();
        let first = issued(&mut svc);
        let mut effects = ToastEffects::default();
        svc.accept_bound_undo(&first.toast_id, 2000, &mut effects);
        let mut request = surface_request(1, 2);
        if !valid {
            request.session_id = "wrong".into();
        }
        for _ in 0..2 {
            let report = svc.report_toast_surface_empty(&request, 4000, &mut effects);
            assert_eq!(report.toast.is_some(), valid);
        }
        svc.finish_bound_undo(&first.toast_id, false, None, 5000, &mut effects);
        assert_eq!(effects.confirmed_empty, valid.then_some((1, 2)));
        svc.issue(2, 1, None, 5100, &mut ToastEffects::default());
        assert!(!svc.can_hide_toast_surface((1, 2)));
        assert!(!svc.toast_hide_fallback_due(effects.fallback.unwrap(), 70000));
    }
}
