//! 叠放、撤销收尾与空面隐藏的服务层回归。
use super::{issued, service, surface_request, undo_req, BoundUndoBegin, ToastEffects};
use crate::ipc::auto_fit::{
    AutoFitHoldAction, AutoFitToastPhase, ReportToastSurfaceEmptyResult,
    SetAutoFitToastHoldRequest, UndoAutoFitToastResult,
};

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
    use crate::runtime::auto_fit_toast_surface::ToastHideBlocker;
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
    let (runtime, _) = super::super::build_runtime(crate::runtime::LaunchMode::Normal, false);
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
