//! #214 逐卡关闭、空面复核与租约的行为回归：
//! 运行时层（Fake 后端走真实适配与撤销）验证关闭后空面可隐藏、撤销记录与主窗处置不受影响；
//! 服务层验证兜底租约推迟、关闭与重试占用的交错，以及悬停中的卡到点也能被空面复核收走。

use super::super::auto_fit_toast::{AutoFitToastService, ToastEffects};
use super::auto_fit_toast::{adapt, undo_req};
use super::build_runtime;
use crate::ipc::auto_fit::{
    AutoFitHoldAction, AutoFitToastPhase, AutoFitToastSnapshot, DismissAutoFitToastRequest,
    DismissAutoFitToastResult, RenewToastSurfaceLeaseRequest, RenewToastSurfaceLeaseResult,
    ReportToastSurfaceEmptyRequest, ReportToastSurfaceEmptyResult, SetAutoFitToastHoldRequest,
    AUTO_FIT_INITIAL_TIMEOUT_MS,
};
use crate::ipc::types::UndoPhase;
use crate::runtime::demo_actions::RestoreSummary;
use crate::runtime::LaunchMode;

fn dismiss_req(snap: &AutoFitToastSnapshot) -> DismissAutoFitToastRequest {
    DismissAutoFitToastRequest {
        session_id: snap.session_id.clone(),
        toast_id: snap.toast_id.clone(),
        undo_token: snap.undo_token.clone(),
        expected_revision: snap.revision,
    }
}

fn empty_req(snap: &AutoFitToastSnapshot) -> ReportToastSurfaceEmptyRequest {
    ReportToastSurfaceEmptyRequest {
        surface_epoch: "00000000000000000000000000000001".into(),
        session_id: snap.session_id.clone(),
        last_toast_seq: snap.toast_seq,
        last_revision: snap.revision,
    }
}

fn fail_restore(rig: &super::TestRig, reason: &str) {
    rig.windows.state.lock().unwrap().restore_results.insert(
        7,
        RestoreSummary {
            succeeded: false,
            reason_code: reason.to_owned(),
        },
    );
}

#[test]
fn 关闭当前卡后空面可隐藏且撤销记录不受影响() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    runtime.lock_toast_service().toast_surface_created(
        "00000000000000000000000000000001".into(),
        1000,
        &mut ToastEffects::default(),
    );
    let snap = adapt(&runtime, &rig, 401);
    assert_eq!(snap.lifetime_ms, Some(AUTO_FIT_INITIAL_TIMEOUT_MS));
    // 关闭前空面报告：卡还在展示，不得隐藏。
    let early = runtime
        .report_toast_surface_empty_ipc(&empty_req(&snap))
        .unwrap();
    assert_eq!(early.result, ReportToastSurfaceEmptyResult::StillActive);
    let response = runtime.dismiss_auto_fit_toast_ipc(&dismiss_req(&snap));
    assert_eq!(response.result, DismissAutoFitToastResult::Dismissed);
    let dismissed = response.toast.unwrap();
    assert_eq!(dismissed.phase, AutoFitToastPhase::Expired);
    assert_eq!(dismissed.dismissed, Some(true));
    assert!(!dismissed.held && dismissed.hold.is_none());
    assert_eq!(dismissed.revision, snap.revision + 1);
    // 旧水位的空面报告回 stale_state，不得据此隐藏；新水位才隐藏。
    let stale = runtime
        .report_toast_surface_empty_ipc(&empty_req(&snap))
        .unwrap();
    assert_eq!(stale.result, ReportToastSurfaceEmptyResult::StaleState);
    let hidden = runtime
        .report_toast_surface_empty_ipc(&empty_req(&dismissed))
        .unwrap();
    assert_eq!(hidden.result, ReportToastSurfaceEmptyResult::Hidden);
    // 关闭只关展示：绑定组仍在撤销历史，托盘/热键的无绑定撤销照常可用，提示保持已关闭的 expired。
    assert!(runtime.undo_state_ipc().unwrap().can_undo);
    runtime
        .execute_auto_fit_undo_last()
        .expect("无绑定撤销应成功");
    let after = runtime.auto_fit_toast_state_ipc().unwrap();
    assert_eq!(
        (after.phase, after.revision),
        (AutoFitToastPhase::Expired, dismissed.revision)
    );
    assert_eq!(after.dismissed, Some(true));
    // 再关一次是幂等的，不发伪变化。
    let again = runtime.dismiss_auto_fit_toast_ipc(&dismiss_req(&snap));
    assert_eq!(again.result, DismissAutoFitToastResult::AlreadyDismissed);
    assert_eq!(again.toast.unwrap().revision, dismissed.revision);
}

#[test]
fn 关闭失败卡后主窗仍可重试且该卡不再阻止隐藏() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    runtime.lock_toast_service().toast_surface_created(
        "00000000000000000000000000000001".into(),
        1000,
        &mut ToastEffects::default(),
    );
    let snap = adapt(&runtime, &rig, 402);
    fail_restore(&rig, "window_gone");
    let failed = runtime
        .undo_auto_fit_toast_ipc(&undo_req(&snap))
        .unwrap()
        .toast
        .unwrap();
    assert_eq!(failed.phase, AutoFitToastPhase::UndoFailed);
    assert_eq!(failed.lifetime_ms, None, "失败卡不带 lifetimeMs");
    let active = runtime
        .report_toast_surface_empty_ipc(&empty_req(&failed))
        .unwrap();
    assert_eq!(active.result, ReportToastSurfaceEmptyResult::StillActive);
    // 关闭失败卡：相位不变，只加 dismissed、修订 +1。
    let response = runtime.dismiss_auto_fit_toast_ipc(&dismiss_req(&failed));
    assert_eq!(response.result, DismissAutoFitToastResult::Dismissed);
    let dismissed = response.toast.unwrap();
    assert_eq!(dismissed.phase, AutoFitToastPhase::UndoFailed);
    assert_eq!(dismissed.dismissed, Some(true));
    assert_eq!(dismissed.revision, failed.revision + 1);
    let undo = runtime.undo_state_ipc().unwrap();
    assert_eq!(
        undo.phase,
        UndoPhase::RetryRequired,
        "主窗待重试的失败集原样保留"
    );
    assert!(undo.last_failure.is_some());
    let hidden = runtime
        .report_toast_surface_empty_ipc(&empty_req(&dismissed))
        .unwrap();
    assert_eq!(hidden.result, ReportToastSurfaceEmptyResult::Hidden);
    // 主窗重试再失败：保持 dismissed，不重新占用提示面。
    runtime.execute_retry_undo().expect("重试应能执行");
    let refailed = runtime.auto_fit_toast_state_ipc().unwrap();
    assert_eq!(refailed.phase, AutoFitToastPhase::UndoFailed);
    assert_eq!(refailed.dismissed, Some(true));
    assert!(refailed.revision > dismissed.revision);
    let hidden = runtime
        .report_toast_surface_empty_ipc(&empty_req(&refailed))
        .unwrap();
    assert_eq!(hidden.result, ReportToastSurfaceEmptyResult::Hidden);
    // 重试成功：转 closed，dismissed 保留，数值截止晚于签发。
    rig.windows.state.lock().unwrap().restore_results.insert(
        7,
        RestoreSummary {
            succeeded: true,
            reason_code: "succeeded".to_owned(),
        },
    );
    runtime.execute_retry_undo().expect("重试应成功");
    let closed = runtime.auto_fit_toast_state_ipc().unwrap();
    assert_eq!(closed.phase, AutoFitToastPhase::Closed);
    assert_eq!(closed.dismissed, Some(true));
    assert!(closed
        .expires_at_ms
        .is_some_and(|expires| expires > closed.issued_at_ms));
}

/// 服务层造一张 undo_failed 卡（修订 3），不经运行时。
fn failed_service() -> (AutoFitToastService, AutoFitToastSnapshot) {
    let mut service = AutoFitToastService::new("session-1".to_owned(), 1000);
    let mut effects = ToastEffects::default();
    service.toast_surface_created(
        "00000000000000000000000000000001".into(),
        1000,
        &mut effects,
    );
    let issued = service.issue(1, 1, None, 1000, &mut effects);
    service.accept_bound_undo(&issued.toast_id, 2000, &mut effects);
    service.finish_bound_undo(
        &issued.toast_id,
        true,
        Some("window_gone"),
        2000,
        &mut effects,
    );
    let failed = service.latest().unwrap();
    assert_eq!(failed.phase, AutoFitToastPhase::UndoFailed);
    (service, failed)
}

#[test]
fn 关闭失败卡时重试仍在进行则收尾前继续占用提示面() {
    use super::super::auto_fit_toast_surface::ToastHideBlocker;
    let (mut service, failed) = failed_service();
    let mut effects = ToastEffects::default();
    // 主窗重试开始：失败卡占用换成恢复中占用。
    service.block_toast_surface_hide(&failed.toast_id, ToastHideBlocker::Restoring);
    let dismissed = service
        .dismiss_toast(&dismiss_req(&failed), 3000, &mut effects)
        .toast
        .unwrap();
    assert_eq!(dismissed.dismissed, Some(true));
    assert!(
        !service.can_hide_toast_surface((dismissed.toast_seq, dismissed.revision)),
        "恢复未收尾前不得隐藏"
    );
    // 重试再失败收尾：已关闭的卡撤掉自己的占用，提示面可隐藏，且兜底布防。
    let mut effects = ToastEffects::default();
    service.refresh_failure(&failed.toast_id, Some("window_gone"), 4000, &mut effects);
    let latest = service.latest().unwrap();
    assert_eq!(latest.dismissed, Some(true));
    assert!(service.can_hide_toast_surface((latest.toast_seq, latest.revision)));
    assert!(effects.fallback.is_some(), "收尾后应布防失联兜底");
}

#[test]
fn 租约只推迟兜底_失联后才按最后一次续租清理() {
    let mut service = AutoFitToastService::new("session-1".to_owned(), 1000);
    let mut effects = ToastEffects::default();
    let issued = service.issue(1, 1, None, 1000, &mut effects);
    service.toast_surface_created(
        "11111111111111111111111111111111".into(),
        1000,
        &mut effects,
    );
    let lease = |snap: &AutoFitToastSnapshot| RenewToastSurfaceLeaseRequest {
        surface_epoch: "11111111111111111111111111111111".into(),
        session_id: snap.session_id.clone(),
        last_toast_seq: snap.toast_seq,
        last_revision: snap.revision,
    };
    // 最新一轮仍在展示：未布防，租约回 not_needed。
    let mut effects = ToastEffects::default();
    let response = service.renew_toast_surface_lease(&lease(&issued), 5000, &mut effects);
    assert_eq!(response.result, RenewToastSurfaceLeaseResult::NotNeeded);
    assert!(effects.fallback.is_none());
    // 到期后布防：原下限 65000，从到期时刻起算。
    let mut effects = ToastEffects::default();
    assert!(service.expire_if_due(11_000, &mut effects));
    let expired = service.latest().unwrap();
    let first = effects.fallback.expect("到期应布防兜底");
    assert_eq!(first.deadline_ms, 11_000 + 65_000);
    // 续租把截止推到至少 now + 15000，且每次都另起看护。
    let mut effects = ToastEffects::default();
    let response = service.renew_toast_surface_lease(&lease(&expired), 70_000, &mut effects);
    assert_eq!(response.result, RenewToastSurfaceLeaseResult::Renewed);
    let renewed = effects.fallback.expect("应另起看护");
    assert_eq!(renewed.deadline_ms, 85_000);
    // 旧看护线程醒来（原 76000）发现三元组已被替换，不得清理；新的到点前也不得。
    assert!(!service.toast_hide_fallback_due(first, 76_000));
    assert!(!service.toast_hide_fallback_due(renewed, 84_999));
    // 前端失联后不再续租：到点按最后一次续租清理。
    assert!(service.toast_hide_fallback_due(renewed, 85_000));
    // 续租不改相位与修订。
    assert_eq!(service.latest().unwrap(), expired);
}

#[test]
fn 悬停中的卡到点后空面复核照样推进过期并可隐藏() {
    let mut service = AutoFitToastService::new("session-1".to_owned(), 1000);
    let mut effects = ToastEffects::default();
    service.toast_surface_created(
        "00000000000000000000000000000001".into(),
        1000,
        &mut effects,
    );
    let issued = service.issue(1, 1, None, 1000, &mut effects);
    let held = service
        .set_hold(
            &SetAutoFitToastHoldRequest {
                session_id: issued.session_id.clone(),
                toast_id: issued.toast_id.clone(),
                undo_token: issued.undo_token.clone(),
                expected_revision: 1,
                action: AutoFitHoldAction::Hold,
            },
            2000,
            &mut effects,
        )
        .toast
        .unwrap();
    assert_eq!(held.expires_at_ms, Some(41_000));
    let request = ReportToastSurfaceEmptyRequest {
        surface_epoch: "00000000000000000000000000000001".into(),
        session_id: held.session_id.clone(),
        last_toast_seq: held.toast_seq,
        last_revision: held.revision,
    };
    let before = service.report_toast_surface_empty(&request, 40_999, &mut effects);
    assert_eq!(before.result, ReportToastSurfaceEmptyResult::StillActive);
    // 悬停到点：截止已含 30 秒暂停与剩余，不再因 held 跳过到期推进。
    let after = service.report_toast_surface_empty(&request, 41_000, &mut effects);
    assert_eq!(after.result, ReportToastSurfaceEmptyResult::Hidden);
    assert_eq!(after.toast.unwrap().phase, AutoFitToastPhase::Expired);
}

#[test]
fn 签发带寿命且被取代的旧卡后端不再计时() {
    // 回归：取消 60 秒硬上限后，签发截止仍是 issued + 10000，并带 lifetimeMs 供前端画条。
    let mut service = AutoFitToastService::new("session-1".to_owned(), 1000);
    let mut effects = ToastEffects::default();
    let first = service.issue(1, 1, None, 1000, &mut effects);
    assert_eq!(
        first.expires_at_ms,
        Some(1000 + AUTO_FIT_INITIAL_TIMEOUT_MS)
    );
    assert_eq!(first.lifetime_ms, Some(AUTO_FIT_INITIAL_TIMEOUT_MS));
    let second = service.issue(2, 1, None, 2000, &mut effects);
    // 旧卡被取代后后端不再为它计时：对它的 hold 只回 superseded，不改截止。
    let stale = service.set_hold(
        &SetAutoFitToastHoldRequest {
            session_id: first.session_id.clone(),
            toast_id: first.toast_id.clone(),
            undo_token: first.undo_token.clone(),
            expected_revision: 2,
            action: AutoFitHoldAction::Hold,
        },
        3000,
        &mut effects,
    );
    assert_eq!(stale.toast.unwrap().phase, AutoFitToastPhase::Superseded);
    assert_eq!(service.latest().unwrap(), second);
}

#[test]
fn 旧失败卡最后关闭时复核同水位空面() {
    for case in [
        "ready",
        "expires_on_report",
        "new_round",
        "new_failure",
        "stale_report",
    ] {
        let (mut service, failed) = failed_service();
        let mut effects = ToastEffects::default();
        let shown = service.issue(2, 2, None, 3000, &mut effects);
        if case != "expires_on_report" {
            assert!(service.expire_if_due(13_000, &mut effects));
        }
        let mut request = empty_req(&service.latest().unwrap());
        if case == "stale_report" {
            request.last_revision -= 1;
        }
        let response = service.report_toast_surface_empty(&request, 13_000, &mut effects);
        assert_eq!(response.result, ReportToastSurfaceEmptyResult::StaleState);
        let expired = response.toast.unwrap();
        assert_eq!(expired.phase, AutoFitToastPhase::Expired);
        assert_eq!(expired.revision, shown.revision + 1);
        assert!(effects.confirmed_empty.is_none());
        let mut target = failed;
        if case == "new_round" {
            service.issue(3, 3, None, 13_001, &mut effects);
            assert!(service.expire_if_due(23_001, &mut effects));
        } else if case == "new_failure" {
            service.refresh_failure(&target.toast_id, Some("window_gone"), 13_001, &mut effects);
            target.revision += 1;
        }
        let mut effects = ToastEffects::default();
        let response = service.dismiss_toast(&dismiss_req(&target), 23_002, &mut effects);
        assert_eq!(response.result, DismissAutoFitToastResult::Dismissed);
        assert_eq!(
            effects.confirmed_empty,
            matches!(case, "ready" | "expires_on_report")
                .then_some((expired.toast_seq, expired.revision)),
            "{case}"
        );
    }
}
