//! M3a 运行时集成单测（#170）：Fake 后端走真实 prewrite 签发，
//! 绑定撤销全程、失败常驻与收尾、外部消耗/取代与未授权拒绝。

use wm_core::auto_fit_policy::{
    AdjustPermission, AppId, DisplayState, ElevationState, GateSnapshot, IdentityState,
    InteractionState, NewWindowOrigin, PrivacyState, WaitInteractionState, WindowId,
    WindowValidity,
};
use wm_store::ManualGeometry;

use super::super::auto_fit::auto_fit_dev_authorized;
use super::super::demo_actions::{AutoFitProbeRt, RestoreSummary};
use super::super::{LaunchMode, StorePort};
use super::window_fake::{FakeIdentity, FakeSnapshot, RestoreGate};
use super::{build_runtime, rect, FakeRuntime};
use crate::ipc::auto_fit::{
    AutoFitHoldAction, AutoFitHoldResult, AutoFitToastPhase, FailureCategory, FittedSize,
    ReportToastSurfaceEmptyRequest, ReportToastSurfaceEmptyResult, SetAutoFitToastHoldRequest,
    UndoAutoFitToastRequest, UndoAutoFitToastResult,
};

const APP_KEY: &str = "app_0123456789abcdef0123456789abcdef";
const APP_RAW: u64 = 0x0123_4567_89ab_cdef;

fn gate(window_raw: u64) -> GateSnapshot {
    GateSnapshot {
        app_id: AppId::new(APP_RAW).expect("测试 AppId"),
        window_id: WindowId::new(window_raw).expect("测试 WindowId"),
        window_generation: 1,
        identity: IdentityState::Verified,
        validity: WindowValidity::Valid,
        privacy: PrivacyState::NotPrivate,
        elevation: ElevationState::NotElevated,
        permission: AdjustPermission::Allowed,
        interaction: InteractionState::Idle,
    }
}

fn seed(rig_store: &dyn StorePort) {
    rig_store
        .put_manual_geometry(&ManualGeometry {
            app_key: APP_KEY.to_owned(),
            offset_x: 10,
            offset_y: 20,
            width: 800,
            height: 600,
            dpi: 96,
            monitor_key: "mon_main".to_owned(),
        })
        .expect("种子记录应落库");
}

fn arm(rig: &super::TestRig) {
    let mut state = rig.windows.state.lock().unwrap();
    state
        .by_identity
        .insert(7, FakeSnapshot::new(7, "app.exe", rect(50, 50, 400, 300)));
    state.probe_result = Ok(AutoFitProbeRt {
        app_id: AppId::new(APP_RAW).expect("测试 AppId"),
        app_key_text: Some(APP_KEY.to_owned()),
        rect: Some(rect(50, 50, 400, 300)),
        display_state: DisplayState::Normal,
    });
    state.tick = 1000;
}

/// 走真实发现+写前两阶段完成一次适配，返回签发提示快照。
pub(super) fn adapt(
    runtime: &FakeRuntime,
    rig: &super::TestRig,
    serial: u64,
) -> crate::ipc::auto_fit::AutoFitToastSnapshot {
    seed(&*rig.store);
    arm(rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = runtime
        .auto_fit_discover(
            gate(serial),
            NewWindowOrigin::NewlyAppeared,
            950,
            960,
            FakeIdentity(7),
            Some(APP_KEY.to_owned()),
        )
        .expect("应命中候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    runtime
        .auto_fit_toast_state_ipc()
        .expect("适配成功应签发提示")
}

pub(super) fn undo_req(
    snap: &crate::ipc::auto_fit::AutoFitToastSnapshot,
) -> UndoAutoFitToastRequest {
    UndoAutoFitToastRequest {
        session_id: snap.session_id.clone(),
        toast_id: snap.toast_id.clone(),
        undo_token: snap.undo_token.clone(),
        expected_revision: snap.revision,
    }
}

#[test]
fn 运行时绑定撤销成功只撤绑定组() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    let snap = adapt(&runtime, &rig, 301);
    assert_eq!(snap.phase, AutoFitToastPhase::Shown);
    assert_eq!(snap.affected_count, 1);
    assert_eq!(
        snap.fitted_size,
        Some(FittedSize {
            width: 800,
            height: 600
        })
    );
    let resp = runtime
        .undo_auto_fit_toast_ipc(&undo_req(&snap))
        .expect("绑定撤销应成功");
    assert_eq!(resp.result, UndoAutoFitToastResult::Undone);
    let toast = resp.toast.unwrap();
    assert_eq!(toast.phase, AutoFitToastPhase::Consumed);
    assert_eq!(toast.revision, 2);
    assert!(!runtime.undo_state_ipc().unwrap().can_undo);
    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        vec![7]
    );
    // 重复点击：精确 already_consumed，绝不重撤。
    let dup = runtime.undo_auto_fit_toast_ipc(&undo_req(&snap)).unwrap();
    assert_eq!(dup.result, UndoAutoFitToastResult::AlreadyConsumed);
    assert_eq!(
        rig.windows
            .state
            .lock()
            .unwrap()
            .restore_no_restore_calls
            .len(),
        1
    );
}

#[test]
fn 运行时绑定撤销失败常驻脱敏_重试成功收尾closed() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    let snap = adapt(&runtime, &rig, 302);
    rig.windows.state.lock().unwrap().restore_results.insert(
        7,
        RestoreSummary {
            succeeded: false,
            reason_code: "window_gone".to_owned(),
        },
    );
    let resp = runtime.undo_auto_fit_toast_ipc(&undo_req(&snap)).unwrap();
    assert_eq!(resp.result, UndoAutoFitToastResult::UndoFailedRetryRequired);
    let failed = resp.toast.clone().unwrap();
    assert_eq!(failed.phase, AutoFitToastPhase::UndoFailed);
    assert_eq!(failed.revision, 3);
    assert_eq!(failed.expires_at_ms, None);
    assert_eq!(failed.failure_category, Some(FailureCategory::WindowClosed));
    // 失败态不可再经提示撤销（already_consumed），原始码不进线缆（类型层保证）。
    let again = runtime.undo_auto_fit_toast_ipc(&undo_req(&failed)).unwrap();
    assert_eq!(again.result, UndoAutoFitToastResult::AlreadyConsumed);
    // 主窗重试成功 → closed。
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
    assert_eq!(closed.failure_category, None);
    assert!(closed.expires_at_ms.is_some());
}

#[test]
fn 运行时失败后主窗放弃收尾closed() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    let snap = adapt(&runtime, &rig, 303);
    rig.windows.state.lock().unwrap().restore_results.insert(
        7,
        RestoreSummary {
            succeeded: false,
            reason_code: "moved_by_user".to_owned(),
        },
    );
    let resp = runtime.undo_auto_fit_toast_ipc(&undo_req(&snap)).unwrap();
    assert_eq!(
        resp.toast.unwrap().failure_category,
        Some(FailureCategory::MovedByUser)
    );
    runtime.execute_abandon_undo().expect("放弃应成功");
    let closed = runtime.auto_fit_toast_state_ipc().unwrap();
    assert_eq!(closed.phase, AutoFitToastPhase::Closed);
}

#[test]
fn 运行时外部撤销消耗绑定组推consumed() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    let snap = adapt(&runtime, &rig, 304);
    assert_eq!(snap.phase, AutoFitToastPhase::Shown);
    runtime
        .execute_auto_fit_undo_last()
        .expect("外部撤销应成功");
    let toast = runtime.auto_fit_toast_state_ipc().unwrap();
    assert_eq!(toast.phase, AutoFitToastPhase::Consumed);
    // 旧提示再点只得 already_consumed，绝不误撤其他组。
    let resp = runtime.undo_auto_fit_toast_ipc(&undo_req(&snap)).unwrap();
    assert_eq!(resp.result, UndoAutoFitToastResult::AlreadyConsumed);
}

#[test]
fn 运行时新适配取代旧提示为superseded墓碑() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    let first = adapt(&runtime, &rig, 305);
    let second = adapt(&runtime, &rig, 306);
    assert_eq!(second.toast_seq, first.toast_seq + 1);
    let resp = runtime.undo_auto_fit_toast_ipc(&undo_req(&first)).unwrap();
    assert_eq!(resp.result, UndoAutoFitToastResult::Superseded);
    let tomb = resp.toast.unwrap();
    assert_eq!(tomb.toast_id, first.toast_id);
    assert_eq!(tomb.phase, AutoFitToastPhase::Superseded);
    // 最新轮仍是第二轮提示，未被旧响应回滚。
    assert_eq!(
        runtime.auto_fit_toast_state_ipc().unwrap().toast_id,
        second.toast_id
    );
}

#[test]
fn 未授权开关恒关且暂停不可绕过() {
    let (runtime, _rig) = build_runtime(LaunchMode::Normal, false);
    runtime.set_auto_fit_authorized(false);
    assert!(!runtime.set_auto_fit_dev_enabled(true), "未授权拒绝启用");
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert!(!runtime.auto_fit_authorized());
    assert!(!runtime.has_pauseable_feature());
    assert!(
        !runtime.toggle_pause(),
        "未授权无可暂停功能，恢复暂停不得绕过"
    );
    let snap = runtime.auto_fit_snapshot_ipc();
    assert!(!snap.switch_enabled && !snap.paused && !snap.effective_enabled);
    assert_eq!(runtime.auto_fit_tray_checked(), None, "未授权托盘不露面");
    // 授权判定纯函数八组合。
    for (env, demo, auto, expected) in [
        (true, false, false, true),
        (true, true, false, false),
        (true, false, true, false),
        (true, true, true, false),
        (false, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, true, true, false),
    ] {
        assert_eq!(
            auto_fit_dev_authorized(env, demo, auto),
            expected,
            "{env}/{demo}/{auto}"
        );
    }
}

#[test]
fn 授权开关四组合快照版本只在真变时推进() {
    let (runtime, _rig) = build_runtime(LaunchMode::Normal, false);
    let initial = runtime.auto_fit_snapshot_ipc();
    assert_eq!(initial.state_version, 1);
    assert!(!initial.switch_enabled && !initial.paused);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let on = runtime.auto_fit_snapshot_ipc();
    assert!(on.switch_enabled && on.effective_enabled);
    assert_eq!(on.state_version, 2);
    assert!(runtime.set_auto_fit_dev_enabled(true), "幂等开不报错");
    assert_eq!(
        runtime.auto_fit_snapshot_ipc().state_version,
        2,
        "无真变不推进版本"
    );
    assert!(runtime.toggle_pause());
    let paused = runtime.auto_fit_snapshot_ipc();
    assert!(paused.switch_enabled && paused.paused && !paused.effective_enabled);
    assert_eq!(paused.state_version, 3);
    assert!(runtime.set_auto_fit_dev_enabled(false));
    let off_paused = runtime.auto_fit_snapshot_ipc();
    assert!(!off_paused.switch_enabled && off_paused.paused && !off_paused.effective_enabled);
    assert!(runtime.toggle_pause());
    let off = runtime.auto_fit_snapshot_ipc();
    assert!(!off.switch_enabled && !off.paused && !off.effective_enabled);
    assert_eq!(runtime.auto_fit_tray_checked(), Some(false));
}

/// 超时收割并发调用：被锁阻塞即测试失败，不把整套测试挂死。
fn probe_no_block<T: Send + 'static>(name: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or_else(|_| panic!("{name} 在恢复期间被阻塞"))
}

#[test]
fn 绑定撤销恢复期间四命令不阻塞且不误撤无关组() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    runtime.lock_toast_service().toast_surface_created(
        "00000000000000000000000000000001".into(),
        1000,
        &mut crate::runtime::auto_fit_toast::ToastEffects::default(),
    );
    let snap = adapt(&runtime, &rig, 401);
    let gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().restore_gate = Some(gate.clone());
    // 绑定撤销跑在独立线程，恢复调用内被门闩确定性阻塞。
    let (tx, rx) = std::sync::mpsc::channel();
    let undo_runtime = runtime.clone();
    let request = undo_req(&snap);
    std::thread::spawn(move || {
        let _ = tx.send(undo_runtime.undo_auto_fit_toast_ipc(&request));
    });
    assert!(
        gate.wait_entered(std::time::Duration::from_secs(5)),
        "绑定撤销应已进入恢复"
    );
    // 恢复进行中：get 提示已是接受后的 consumed/rev2，get 开关、hold 皆可立即返回。
    let rt = runtime.clone();
    let toast = probe_no_block("get_auto_fit_toast_state", move || {
        rt.auto_fit_toast_state_ipc()
    })
    .expect("恢复期间提示快照应可读");
    assert_eq!(toast.phase, AutoFitToastPhase::Consumed);
    assert_eq!(toast.revision, 2);
    let empty = ReportToastSurfaceEmptyRequest {
        surface_epoch: "00000000000000000000000000000001".into(),
        session_id: toast.session_id.clone(),
        last_toast_seq: toast.toast_seq,
        last_revision: toast.revision,
    };
    let pending = empty.clone();
    let rt = runtime.clone();
    let report = probe_no_block("report_toast_surface_empty", move || {
        rt.report_toast_surface_empty_ipc(&pending).unwrap()
    });
    assert_eq!(report.result, ReportToastSurfaceEmptyResult::StaleState);
    assert_eq!(report.toast, Some(toast));
    let rt = runtime.clone();
    let state = probe_no_block("get_auto_fit_state", move || rt.auto_fit_snapshot_ipc());
    state.validate().expect("开关快照应合法");
    assert!(state.switch_enabled);
    let rt = runtime.clone();
    let hold_req = SetAutoFitToastHoldRequest {
        session_id: snap.session_id.clone(),
        toast_id: snap.toast_id.clone(),
        undo_token: snap.undo_token.clone(),
        expected_revision: 2,
        action: AutoFitHoldAction::Hold,
    };
    let hold = probe_no_block("set_auto_fit_toast_hold", move || {
        rt.set_auto_fit_toast_hold_ipc(&hold_req)
    });
    assert_eq!(hold.result, AutoFitHoldResult::AlreadyConsumed);
    // 恢复期间演示 fit 试图入新待决组必被忙拒绝、本组不被误撤第二遍。
    runtime.execute_demo_fit();
    {
        let state = rig.windows.state.lock().unwrap();
        assert_eq!(state.restore_no_restore_calls, vec![7], "只恢复绑定组一次");
        assert!(state.write_calls.is_empty(), "忙时绝不裸写无关窗");
    }
    gate.release();
    let resp = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("绑定撤销线程应收尾")
        .expect("绑定撤销应成功");
    assert_eq!(resp.result, UndoAutoFitToastResult::Undone);
    assert_eq!(resp.toast.unwrap().revision, 2, "成功不重复推进修订");
    assert_eq!(
        runtime
            .report_toast_surface_empty_ipc(&empty)
            .unwrap()
            .result,
        ReportToastSurfaceEmptyResult::Hidden
    );
    assert!(!runtime.undo_state_ipc().unwrap().can_undo);
    assert_eq!(
        rig.windows
            .state
            .lock()
            .unwrap()
            .restore_no_restore_calls
            .len(),
        1
    );
}

#[test]
fn 部分生效入栈新组时旧shown提示及时取代() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    let first = adapt(&runtime, &rig, 402);
    assert_eq!(first.phase, AutoFitToastPhase::Shown);
    // 第二次写入只部分生效（partial）且计入受影响：新组已入栈但不签发新提示，
    // 旧 shown 的绑定组不再最新，应被及时推 superseded 而非停在可点状态。
    rig.windows.state.lock().unwrap().write_summary.outcome_kind = "partial".to_owned();
    let latest = adapt(&runtime, &rig, 403);
    assert_eq!(latest.toast_id, first.toast_id, "partial 不签发新轮");
    assert_eq!(latest.phase, AutoFitToastPhase::Superseded);
    assert_eq!(latest.revision, first.revision + 1);
    // 迟到点击旧提示只得 superseded 精确反馈，绝不误撤 partial 新组。
    let resp = runtime.undo_auto_fit_toast_ipc(&undo_req(&first)).unwrap();
    assert_eq!(resp.result, UndoAutoFitToastResult::Superseded);
    assert!(
        runtime.undo_state_ipc().unwrap().can_undo,
        "partial 新组仍在栈中可撤"
    );
}
