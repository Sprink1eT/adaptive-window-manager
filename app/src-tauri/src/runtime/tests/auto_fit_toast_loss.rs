use super::*;

#[test]
fn 失败租约边界续租和新轮水位隔离() {
    use crate::ipc::auto_fit::{RenewToastSurfaceLeaseRequest, RenewToastSurfaceLeaseResult};
    let mut svc = service();
    let first = issued(&mut svc);
    let mut effects = ToastEffects::default();
    svc.accept_bound_undo(&first.toast_id, 2000, &mut effects);
    svc.finish_bound_undo(
        &first.toast_id,
        true,
        Some("window_gone"),
        3000,
        &mut effects,
    );
    svc.toast_surface_created(
        "11111111111111111111111111111111".into(),
        4000,
        &mut effects,
    );
    let old = effects.fallback.expect("失败时布防");
    assert_eq!(old.deadline_ms, 68000);
    assert!(!svc.toast_hide_fallback_due(old, 67999));
    let snap = svc.latest().unwrap();
    let req = RenewToastSurfaceLeaseRequest {
        session_id: snap.session_id.clone(),
        last_toast_seq: snap.toast_seq,
        last_revision: snap.revision,
        surface_epoch: "11111111111111111111111111111111".into(),
    };
    let mut e = ToastEffects::default();
    assert_eq!(
        svc.renew_toast_surface_lease(&req, 60000, &mut e).result,
        RenewToastSurfaceLeaseResult::Renewed
    );
    let renewed = e.fallback.unwrap();
    assert_eq!(renewed.deadline_ms, 75000);
    assert!(!svc.toast_hide_fallback_due(old, 68000));
    assert!(!svc.toast_hide_fallback_due(renewed, 74999));
    assert!(svc.toast_hide_fallback_due(renewed, 75000));
    assert_eq!(
        svc.record(&first.toast_id).snapshot.phase,
        AutoFitToastPhase::UndoFailed
    );
    svc.issue(2, 1, None, 61000, &mut e);
    assert!(!svc.toast_hide_fallback_due(renewed, 75000));
    assert_eq!(
        svc.renew_toast_surface_lease(&req, 62000, &mut e).result,
        RenewToastSurfaceLeaseResult::StaleState
    );
}

#[test]
fn 失败租约不覆盖恢复中占用() {
    use super::super::super::super::auto_fit_toast_surface::ToastHideBlocker;
    let mut svc = service();
    let first = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&first.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&first.toast_id, true, Some("window_gone"), 3000, &mut e);
    let second = svc.issue(2, 1, None, 4000, &mut e);
    svc.block_toast_surface_hide(&second.toast_id, ToastHideBlocker::Restoring);
    svc.expire_if_due(14000, &mut e);
    let timer = e.fallback.unwrap();
    assert!(!svc.toast_hide_fallback_due(timer, 68000));
    assert_eq!(
        svc.record(&first.toast_id).snapshot.phase,
        AutoFitToastPhase::UndoFailed
    );
}

#[test]
fn 失败租约拒绝错会话迟到续租和旧宿主看护() {
    use crate::ipc::auto_fit::{RenewToastSurfaceLeaseRequest, RenewToastSurfaceLeaseResult};
    let mut svc = service();
    let first = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&first.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&first.toast_id, true, Some("window_gone"), 3000, &mut e);
    svc.toast_surface_created("11111111111111111111111111111111".into(), 4000, &mut e);
    let old = e.fallback.unwrap();
    let snap = svc.latest().unwrap();
    let mut req = RenewToastSurfaceLeaseRequest {
        session_id: "wrong".into(),
        last_toast_seq: snap.toast_seq,
        last_revision: snap.revision,
        surface_epoch: "11111111111111111111111111111111".into(),
    };
    assert_eq!(
        svc.renew_toast_surface_lease(&req, 60000, &mut e).result,
        RenewToastSurfaceLeaseResult::StaleState
    );
    req.session_id = snap.session_id;
    assert_eq!(
        svc.renew_toast_surface_lease(&req, 68000, &mut e).result,
        RenewToastSurfaceLeaseResult::StaleState
    );
    svc.toast_surface_created("22222222222222222222222222222222".into(), 50000, &mut e);
    let new_timer = e.fallback.unwrap();
    assert!(!svc.toast_hide_fallback_due(old, 68000));
    assert!(svc.toast_hide_fallback_due(new_timer, 68000));
    assert_eq!(
        svc.record(&first.toast_id).snapshot.phase,
        AutoFitToastPhase::UndoFailed
    );
}

#[test]
fn 新失败不得缩短自身失联期限且不覆盖旧记录() {
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, true, Some("window_gone"), 3000, &mut e);
    assert_eq!(e.fallback.unwrap().deadline_ms, 68000);
    let b = svc.issue(2, 1, None, 4000, &mut e);
    svc.accept_bound_undo(&b.toast_id, 5000, &mut e);
    svc.finish_bound_undo(&b.toast_id, true, Some("window_gone"), 6000, &mut e);
    let timer = e.fallback.unwrap();
    assert_eq!(timer.deadline_ms, 71000);
    assert!(!svc.toast_hide_fallback_due(timer, 70999));
    assert!(svc.toast_hide_fallback_due(timer, 71000));
    assert_eq!(
        svc.record(&a.toast_id).snapshot.phase,
        AutoFitToastPhase::UndoFailed
    );
    assert_eq!(
        svc.record(&b.toast_id).snapshot.phase,
        AutoFitToastPhase::UndoFailed
    );
}

#[test]
fn 重连快照保留旧失败并排除已关闭卡() {
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, true, Some("window_gone"), 3000, &mut e);
    let b = svc.issue(2, 1, None, 4000, &mut e);
    let snap = svc.reconnect_snapshot(None);
    assert_eq!(snap.toast.as_ref().unwrap().toast_id, b.toast_id);
    assert_eq!(
        snap.retained_failures
            .as_ref()
            .unwrap()
            .iter()
            .map(|x| x.toast_id.as_str())
            .collect::<Vec<_>>(),
        vec![a.toast_id.as_str()]
    );
    let a_failure = svc.record(&a.toast_id).snapshot.clone();
    let req = crate::ipc::auto_fit::DismissAutoFitToastRequest {
        session_id: a_failure.session_id.clone(),
        toast_id: a_failure.toast_id.clone(),
        undo_token: a_failure.undo_token.clone(),
        expected_revision: a_failure.revision,
    };
    svc.dismiss_toast(&req, 5000, &mut e);
    assert!(svc
        .reconnect_snapshot(None)
        .retained_failures
        .unwrap()
        .is_empty());
}

#[test]
fn 新宿主仅成功建立一次给予同步宽限() {
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, true, None, 3000, &mut e);
    svc.toast_surface_created("11111111111111111111111111111111".into(), 70000, &mut e);
    assert_eq!(e.fallback.unwrap().deadline_ms, 85000);
    let timer = e.fallback.unwrap();
    // 已存在的宿主重复 show 不调用创建回调。
    assert_eq!(svc.fallback_deadline_for_test(), Some(85000));
    assert!(!svc.toast_hide_fallback_due(timer, 84999));
    assert!(svc.toast_hide_fallback_due(timer, 85000));
}

#[test]
fn 宿主换代后旧代续租不得延命() {
    use crate::ipc::auto_fit::{RenewToastSurfaceLeaseRequest, RenewToastSurfaceLeaseResult};
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, true, None, 3000, &mut e);
    svc.toast_surface_created("11111111111111111111111111111111".into(), 3500, &mut e);
    let snap = svc.latest().unwrap();
    let old_request = RenewToastSurfaceLeaseRequest {
        session_id: snap.session_id,
        last_toast_seq: snap.toast_seq,
        last_revision: snap.revision,
        surface_epoch: "11111111111111111111111111111111".into(),
    };
    svc.toast_surface_created("22222222222222222222222222222222".into(), 4000, &mut e);
    assert_eq!(
        svc.renew_toast_surface_lease(&old_request, 60000, &mut e)
            .result,
        RenewToastSurfaceLeaseResult::StaleState
    );
}

#[test]
fn 续租代次与会话水位必须同时匹配() {
    use crate::ipc::auto_fit::{RenewToastSurfaceLeaseRequest, RenewToastSurfaceLeaseResult};
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, true, None, 3000, &mut e);
    svc.toast_surface_created("22222222222222222222222222222222".into(), 4000, &mut e);
    let old = svc.current_surface_epoch().unwrap();
    let snap = svc.latest().unwrap();
    svc.toast_surface_created("33333333333333333333333333333333".into(), 5000, &mut e);
    let current = svc.current_surface_epoch().unwrap();
    assert_ne!(old, current);
    let mut req = RenewToastSurfaceLeaseRequest {
        session_id: snap.session_id,
        last_toast_seq: snap.toast_seq,
        last_revision: snap.revision,
        surface_epoch: old,
    };
    let before = svc.fallback_deadline_for_test();
    assert_eq!(
        svc.renew_toast_surface_lease(&req, 60000, &mut e).result,
        RenewToastSurfaceLeaseResult::StaleState
    );
    assert_eq!(svc.fallback_deadline_for_test(), before);
    req.surface_epoch = current;
    assert_eq!(
        svc.renew_toast_surface_lease(&req, 60000, &mut e).result,
        RenewToastSurfaceLeaseResult::Renewed
    );
}

#[test]
fn 续租缺少或非法代次反序列化拒绝() {
    use crate::ipc::auto_fit::RenewToastSurfaceLeaseRequest;
    let missing = serde_json::json!({"sessionId":"session-1","lastToastSeq":1,"lastRevision":3});
    assert!(serde_json::from_value::<RenewToastSurfaceLeaseRequest>(missing).is_err());
    let invalid = serde_json::json!({"sessionId":"session-1","lastToastSeq":1,"lastRevision":3,"surfaceEpoch":"bad"});
    let req: RenewToastSurfaceLeaseRequest = serde_json::from_value(invalid).unwrap();
    assert!(req.validate().is_err());
}

#[test]
fn 旧宿主迟到查询不得领取新代次() {
    let mut svc = service();
    let mut e = ToastEffects::default();
    svc.toast_surface_created("11111111111111111111111111111111".into(), 1000, &mut e);
    svc.toast_surface_created("22222222222222222222222222222222".into(), 2000, &mut e);
    assert_eq!(
        svc.reconnect_snapshot(Some("11111111111111111111111111111111"))
            .surface_epoch,
        None
    );
    assert_eq!(svc.reconnect_snapshot(None).surface_epoch, None);
    assert_eq!(
        svc.reconnect_snapshot(Some("22222222222222222222222222222222"))
            .surface_epoch
            .as_deref(),
        Some("22222222222222222222222222222222")
    );
}

#[test]
fn 失联失败卡新宿主的空面旧报告与已排队隐藏复核() {
    use crate::ipc::auto_fit::ReportToastSurfaceEmptyResult;
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, true, None, 3000, &mut e);
    let b = svc.issue(2, 1, None, 4000, &mut e);
    svc.expire_if_due(14000, &mut e);
    let old_report = surface_request(2, 2);
    let queued = svc.report_toast_surface_empty(&old_report, 15000, &mut e);
    assert_eq!(queued.result, ReportToastSurfaceEmptyResult::StaleState);
    svc.toast_surface_created("11111111111111111111111111111111".into(), 16000, &mut e);
    assert!(svc
        .reconnect_snapshot(None)
        .retained_failures
        .unwrap()
        .iter()
        .any(|x| x.toast_id == a.toast_id));
    // 旧代报告换代后才到：失败卡仍在时不能判 Hidden。
    assert_eq!(
        svc.report_toast_surface_empty(&old_report, 17000, &mut e)
            .result,
        ReportToastSurfaceEmptyResult::StaleState
    );
    // 假设旧版隐藏请求只保存水位，换代后仍须经当前服务锁复核。
    assert!(!svc.can_hide_toast_surface((b.toast_seq, 2)));
    // 上述条件未解除失败占用，因此旧的 pending 不应被调用或产生确认隐藏。
    assert!(e.confirmed_empty.is_none());
}

#[test]
fn 旧代暂存空面遇新代新轮不可隐藏() {
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    assert_eq!(
        svc.report_toast_surface_empty(&surface_request(1, 2), 2100, &mut e)
            .result,
        ReportToastSurfaceEmptyResult::StaleState
    );
    let b = svc.issue(2, 1, None, 2200, &mut e);
    svc.toast_surface_created("11111111111111111111111111111111".into(), 2300, &mut e);
    svc.finish_bound_undo(&a.toast_id, false, None, 2400, &mut e);
    assert!(e.confirmed_empty.is_none());
    assert!(!svc.can_hide_toast_surface((b.toast_seq, b.revision)));
    assert_eq!(
        svc.report_toast_surface_empty(&surface_request(1, 2), 2500, &mut e)
            .result,
        ReportToastSurfaceEmptyResult::StaleState
    );
}

#[test]
fn 旧代空面暂存在换代后被复用的边界记录() {
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, true, None, 3000, &mut e);
    svc.issue(2, 1, None, 4000, &mut e);
    svc.expire_if_due(14000, &mut e);
    assert_eq!(
        svc.report_toast_surface_empty(&surface_request(2, 2), 15000, &mut e)
            .result,
        ReportToastSurfaceEmptyResult::StaleState
    );
    svc.toast_surface_created("11111111111111111111111111111111".into(), 16000, &mut e);
    let a_failure = svc.record(&a.toast_id).snapshot.clone();
    let req = crate::ipc::auto_fit::DismissAutoFitToastRequest {
        session_id: a_failure.session_id,
        toast_id: a_failure.toast_id,
        undo_token: a_failure.undo_token,
        expected_revision: a_failure.revision,
    };
    svc.dismiss_toast(&req, 17000, &mut e);
    // 旧代的空面报告不得在新宿主上触发隐藏。
    assert!(e.confirmed_empty.is_none());
}

#[test]
fn 未创建宿主及重复代次不授予续租() {
    use crate::ipc::auto_fit::{RenewToastSurfaceLeaseRequest, RenewToastSurfaceLeaseResult};
    let mut svc = AutoFitToastService::new("session-1".into(), 1000);
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, true, None, 3000, &mut e);
    let snap = svc.latest().unwrap();
    let epoch = "11111111111111111111111111111111";
    let req = RenewToastSurfaceLeaseRequest {
        session_id: snap.session_id,
        last_toast_seq: snap.toast_seq,
        last_revision: snap.revision,
        surface_epoch: epoch.into(),
    };
    let before = svc.fallback_deadline_for_test();
    assert_eq!(svc.current_surface_epoch(), None);
    assert_eq!(
        svc.renew_toast_surface_lease(&req, 60000, &mut e).result,
        RenewToastSurfaceLeaseResult::StaleState
    );
    assert_eq!(svc.fallback_deadline_for_test(), before);
    svc.toast_surface_created(epoch.into(), 4000, &mut e);
    assert!(!svc.is_new_surface_epoch(epoch));
}

#[test]
fn 已排队隐藏在换代同水位时不得执行() {
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, false, None, 3000, &mut e);
    let old_epoch = "00000000000000000000000000000001";
    assert!(svc.can_hide_toast_surface_for_epoch((1, 2), old_epoch));
    svc.toast_surface_created("11111111111111111111111111111111".into(), 4000, &mut e);
    assert!(!svc.can_hide_toast_surface_for_epoch((1, 2), old_epoch));
    assert!(svc.can_hide_toast_surface_for_epoch((1, 2), "11111111111111111111111111111111"));
}

#[test]
fn 同水位新代空面报告成功旧代明确拒绝() {
    let mut svc = service();
    let a = issued(&mut svc);
    let mut e = ToastEffects::default();
    svc.accept_bound_undo(&a.toast_id, 2000, &mut e);
    svc.finish_bound_undo(&a.toast_id, false, None, 3000, &mut e);
    let old = surface_request(1, 2);
    svc.toast_surface_created("11111111111111111111111111111111".into(), 4000, &mut e);
    assert_eq!(
        svc.report_toast_surface_empty(&old, 4100, &mut e).result,
        ReportToastSurfaceEmptyResult::StaleState
    );
    let mut current = old;
    current.surface_epoch = "11111111111111111111111111111111".into();
    assert_eq!(
        svc.report_toast_surface_empty(&current, 4200, &mut e)
            .result,
        ReportToastSurfaceEmptyResult::Hidden
    );
}

#[test]
fn 注册前查询不能领取候选代次且注册后才能领取() {
    let mut svc = AutoFitToastService::new("session-1".into(), 1000);
    let mut e = ToastEffects::default();
    let token = "11111111111111111111111111111111";
    assert_eq!(svc.reconnect_snapshot(Some(token)).surface_epoch, None);
    assert!(svc.is_new_surface_epoch(token));
    svc.toast_surface_created(token.into(), 2000, &mut e);
    assert_eq!(
        svc.reconnect_snapshot(Some(token)).surface_epoch.as_deref(),
        Some(token)
    );
}
