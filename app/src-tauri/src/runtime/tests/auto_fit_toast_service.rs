//! M3a 服务层单测（#170）：授权矩阵/失败映射与纯提示服务的检查顺序、
//! 到期、悬停与开主窗判定（时刻注入直测，不经 Fake 后端）。

use super::super::auto_fit_toast::{AutoFitToastService, BoundUndoBegin, ToastEffects};
use crate::ipc::auto_fit::{
    failure_category_for_reason_code, logical_fitted_size, reject_forbidden_fields, require_caller,
    AutoFitAction, AutoFitHoldAction, AutoFitToastPhase, FailureCategory, FittedSize,
    OpenMainForUndoRequest, OpenMainForUndoResult, SetAutoFitToastHoldRequest,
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
fn 授权矩阵七乘四与样例逐格一致() {
    let doc: serde_json::Value = serde_json::from_str(M3A_FIXTURE).expect("样例合法");
    let actions = [
        AutoFitAction::GetAutoFitState,
        AutoFitAction::GetAutoFitToastState,
        AutoFitAction::UndoAutoFitToast,
        AutoFitAction::SetAutoFitToastHold,
        AutoFitAction::OpenMainForUndo,
        AutoFitAction::AutoFitStateChangedEvent,
        AutoFitAction::AutoFitToastChangedEvent,
    ];
    for case in doc["authorization"]["cases"].as_array().expect("矩阵cases") {
        let label = case["callerLabel"].as_str().unwrap();
        let action_name = case["action"].as_str().unwrap();
        let allowed = case["allowed"].as_bool().unwrap();
        let matched = actions
            .iter()
            .find(|action| {
                let key = match action {
                    AutoFitAction::GetAutoFitState => "command:get_auto_fit_state",
                    AutoFitAction::GetAutoFitToastState => "command:get_auto_fit_toast_state",
                    AutoFitAction::UndoAutoFitToast => "command:undo_auto_fit_toast",
                    AutoFitAction::SetAutoFitToastHold => "command:set_auto_fit_toast_hold",
                    AutoFitAction::OpenMainForUndo => "command:open_main_for_undo",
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
    assert!(effects.hide.is_some(), "过期应要求托管隐藏");
}

#[test]
fn 服务层悬停保活_双封顶与触顶过期() {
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
    let held = svc.set_hold(&req(AutoFitHoldAction::Hold, 1), 2000, &mut effects);
    let toast = held.toast.clone().unwrap();
    assert!(toast.held && toast.expires_at_ms == Some(61_000) && toast.revision == 2);
    let again = svc.set_hold(&req(AutoFitHoldAction::Hold, 2), 3000, &mut effects);
    assert_eq!(
        again.toast.unwrap().revision,
        2,
        "已悬停再 hold 幂等不改修订"
    );
    let released = svc.set_hold(&req(AutoFitHoldAction::Release, 2), 5000, &mut effects);
    let toast = released.toast.unwrap();
    assert!(!toast.held && toast.expires_at_ms == Some(7000) && toast.revision == 3);
    let rel2 = svc.set_hold(&req(AutoFitHoldAction::Release, 3), 5500, &mut effects);
    assert_eq!(rel2.toast.unwrap().revision, 3, "未悬停再 release 幂等");
    // release 宽限越过硬上限时精确夹紧到 issued+60000。
    let _ = svc.set_hold(&req(AutoFitHoldAction::Hold, 3), 6000, &mut effects);
    let clamped = svc.set_hold(&req(AutoFitHoldAction::Release, 4), 60_000, &mut effects);
    let toast = clamped.toast.unwrap();
    assert_eq!(
        toast.expires_at_ms,
        Some(61_000),
        "2000ms 宽限不得越过硬上限"
    );
    // 持续悬停触顶：达硬上限后 hold 先推进 expired。
    let _ = svc.set_hold(&req(AutoFitHoldAction::Hold, 5), 60_500, &mut effects);
    let mut effects2 = ToastEffects::default();
    let topped = svc.set_hold(&req(AutoFitHoldAction::Hold, 6), 61_000, &mut effects2);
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
    svc.sync_external_consumed(Some(1), true, Some("elevated_window"), 2000, &mut effects);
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
    // 主窗放弃收尾 → closed；closed 后开主窗回 not_failed 绝不复活。
    svc.sync_abandoned(Some(1), 3000, &mut effects);
    let closed = svc.latest().unwrap();
    assert_eq!(closed.phase, AutoFitToastPhase::Closed);
    assert_eq!(closed.expires_at_ms, Some(61_000));
    assert_eq!(closed.failure_category, None);
    assert_eq!(
        svc.open_main_for_undo(&open_req(4)).result,
        OpenMainForUndoResult::NotFailed
    );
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
            // 成功收尾：不再发射同一修订，只调度 1350ms 延后隐藏守卫。
            let mut finish_effects = ToastEffects::default();
            let resp = svc.finish_bound_undo(&toast_id, false, None, 3000, &mut finish_effects);
            assert_eq!(resp.result, UndoAutoFitToastResult::Undone);
            assert!(
                finish_effects.emits.is_empty(),
                "成功路径绝不重复发射 consumed"
            );
            let hide = finish_effects.hide.expect("应调度延后隐藏");
            assert_eq!(hide.delay_ms, 1350);
            assert_eq!(hide.key.1, snap.toast_seq);
            assert_eq!(hide.key.2, 2, "隐藏守卫锁定接受时的 consumed 修订");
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
    assert!(finish2.hide.is_none(), "失败常驻不调度隐藏");
}
