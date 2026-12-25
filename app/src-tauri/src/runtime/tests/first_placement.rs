//! 001-A 首次摆放端到端离线回归测试（#352 / ADR 0020）：
//! 全程使用 `FakeWindowBackend` 与内存存储，覆盖默认关闭、无历史快乐路径+撤销、
//! 互斥模式不回退旧缓存、暂停/接管/门禁零写入、桌面变更失效与写后回读恢复。

use wm_core::auto_fit_policy::{
    AdjustPermission, AppId, DisplayState, ElevationState, GateSnapshot, IdentityState,
    InteractionState, NewWindowOrigin, PrivacyState, WaitInteractionState, WindowId,
    WindowValidity,
};
use wm_core::frame_geometry::Rect;
use wm_core::layout::first_placement::{
    is_strict_bidirectional_improvement, prepare_monitor_placement, select_first_placement,
    ExistingWindowSnapshot, FirstPlacementDecision,
};
use wm_store::ManualGeometry;

use super::super::auto_fit::discover::PendingAutoFit;
use super::super::demo_actions::{
    AutoFitProbeError, AutoFitProbeRt, DesktopWindowRt, MonitorRt, RestoreSummary,
};
use super::super::{LaunchMode, StorePort};
use super::window_fake::{FakeIdentity, FakeSnapshot, FakeWindowBackend};
use super::{build_runtime, rect, FakeRuntime, TestRig};

const APP_KEY: &str = "app_0123456789abcdef0123456789abcdef";
const APP_RAW: u64 = 0x0123_4567_89ab_cdef;
const MONITOR_KEY: &str = "mon_main";
const WORK_AREA: Rect = Rect {
    x: 0,
    y: 0,
    width: 1440,
    height: 900,
};
const EXISTING_FRAME: Rect = Rect {
    x: 80,
    y: 160,
    width: 880,
    height: 680,
};
const INCOMING_FRAME: Rect = Rect {
    x: 380,
    y: 166,
    width: 640,
    height: 660,
};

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

fn desktop_win(id: u64, frame: Rect, display_state: DisplayState) -> DesktopWindowRt<FakeIdentity> {
    DesktopWindowRt {
        identity: FakeIdentity(id),
        monitor_key: MONITOR_KEY.to_owned(),
        work_area: WORK_AREA,
        visible_frame: frame,
        display_state,
    }
}

fn discover_at(
    runtime: &FakeRuntime,
    serial: u64,
    id: u64,
    appeared_at_ms: u64,
    observed_at_ms: u64,
) -> Option<PendingAutoFit<FakeWindowBackend>> {
    runtime.auto_fit_discover(
        gate(serial),
        NewWindowOrigin::NewlyAppeared,
        appeared_at_ms,
        observed_at_ms,
        FakeIdentity(id),
        Some(APP_KEY.to_owned()),
    )
}

fn discover_new(
    runtime: &FakeRuntime,
    serial: u64,
    id: u64,
) -> Option<PendingAutoFit<FakeWindowBackend>> {
    discover_at(runtime, serial, id, 1000, 1010)
}

fn assert_no_writes(rig: &TestRig) {
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
}

fn arm_a3_scene(rig: &TestRig, incoming_frame: Rect) {
    let monitor = MonitorRt {
        monitor_key: MONITOR_KEY.to_owned(),
        work_area: WORK_AREA,
        dpi: Some(96),
    };
    let mut state = rig.windows.state.lock().unwrap();
    state.monitors = vec![monitor.clone()];
    state.monitor = Some(monitor);
    state.desktop_windows = Some(vec![desktop_win(1, EXISTING_FRAME, DisplayState::Normal)]);
    state
        .by_identity
        .insert(2, FakeSnapshot::new(2, "incoming.exe", incoming_frame));
    state.probe_result = Ok(AutoFitProbeRt {
        app_id: AppId::new(APP_RAW).expect("测试 AppId"),
        app_key_text: Some(APP_KEY.to_owned()),
        rect: Some(incoming_frame),
        display_state: DisplayState::Normal,
    });
    state.tick = 1010;
}

fn seed_manual_record(store: &dyn StorePort) {
    store
        .put_manual_geometry(&ManualGeometry {
            app_key: APP_KEY.to_owned(),
            offset_x: 10,
            offset_y: 20,
            width: 800,
            height: 600,
            dpi: 96,
            monitor_key: MONITOR_KEY.to_owned(),
        })
        .expect("种子记录应落库");
}

#[test]
fn 默认关闭时仅开旧主开关且无缓存不触发新摆放() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(!runtime.is_first_placement_enabled());

    assert!(discover_at(&runtime, 10, 2, 1000, 1005).is_none());
    assert!(rig.logger.contains("reason=no_cached_geometry"));
    assert_no_writes(&rig);
}

#[test]
fn 无历史记录端到端首次摆放并支持自写保护撤销() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);
    let prepared = prepare_monitor_placement(
        WORK_AREA,
        &[ExistingWindowSnapshot {
            id: 1,
            frame: EXISTING_FRAME,
            display_state: DisplayState::Normal,
        }],
    )
    .expect("A3 桌面应可预计算");
    let FirstPlacementDecision::MoveTo(expected_target) =
        select_first_placement(&prepared, INCOMING_FRAME)
    else {
        panic!("A3 场景应给出 MoveTo 决策");
    };
    // 仅启用写后回显目标框，不再手填 expected_target。
    rig.windows.state.lock().unwrap().echo_target_on_write = true;
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));
    assert!(rig.store.list_manual_geometry().is_empty());

    let pending = discover_new(&runtime, 10, 2).expect("A3 场景应生成首次摆放候选");
    rig.windows.state.lock().unwrap().tick = 1025;
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);

    let (writes, marks) = {
        let state = rig.windows.state.lock().unwrap();
        (
            state.write_no_restore_calls.clone(),
            state.mark_calls.clone(),
        )
    };
    assert_eq!(writes.len(), 1);
    let (written_id, target) = writes[0];
    assert_eq!(written_id, 2);
    assert_eq!(target, expected_target);
    assert!(rig.logger.contains("elapsed_ms=25 "));
    assert!(rig.logger.contains("select_to_readback_ms=15"));
    assert!(is_strict_bidirectional_improvement(
        WORK_AREA,
        EXISTING_FRAME,
        INCOMING_FRAME,
        target,
    ));
    assert!(!marks.is_empty(), "写入前应登记自写保护");
    assert!(
        rig.store.list_manual_geometry().is_empty(),
        "首次摆放不得写入手调历史"
    );

    assert!(runtime.undo_state_ipc().expect("读取撤销态").can_undo);
    assert!(
        runtime.lock_toast_service().latest().is_some(),
        "成功写入应签发撤销提示"
    );

    let after_undo = runtime.execute_auto_fit_undo_last().expect("撤销应成功");
    assert!(!after_undo.can_undo);
    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        vec![2]
    );
}

#[test]
fn 互斥模式不回退旧缓存几何且同窗不重复写入() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    seed_manual_record(&*rig.store);
    // 把新窗放在完全不重叠的位置，首次摆放应返回 AlreadyFits 且不回退旧尺寸恢复。
    arm_a3_scene(&rig, rect(980, 160, 420, 400));
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    assert!(discover_new(&runtime, 10, 2).is_none());
    assert!(rig.logger.contains("reason=already_fits"));
    assert_no_writes(&rig);

    // 同窗重复发现：即使改到重叠位置也必须按 duplicate_window_event 跳过。
    rig.windows
        .state
        .lock()
        .unwrap()
        .by_identity
        .insert(2, FakeSnapshot::new(2, "incoming.exe", INCOMING_FRAME));
    assert!(discover_at(&runtime, 10, 2, 1000, 1020).is_none());
    assert!(rig.logger.contains("reason=duplicate_window_event"));
    assert_no_writes(&rig);
}

#[test]
fn 开关联动与暂停及用户接管与受限窗口全部零写入() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);

    // 主开关关闭时拒绝开启首次摆放。
    assert!(!runtime.set_first_placement_enabled(true));
    assert!(!runtime.is_first_placement_enabled());

    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    // 关闭主开关同步复位首次摆放会话态。
    assert!(runtime.set_auto_fit_dev_enabled(false));
    assert!(!runtime.is_first_placement_enabled());

    // 重开后暂停时跳过。
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));
    assert!(runtime.toggle_pause());
    assert!(discover_new(&runtime, 10, 2).is_none());
    assert!(runtime.toggle_pause());

    // 等待期用户接管 -> 零写入。
    rig.windows.state.lock().unwrap().tick = 1020;
    let pending = discover_at(&runtime, 11, 2, 1015, 1020).expect("恢复后新窗应生成候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::Observed);
    assert_no_writes(&rig);

    // 写前探针判定隐私/提权 -> 零写入。
    let mut state = rig.windows.state.lock().unwrap();
    state.tick = 1025;
    state.probe_result = Err(AutoFitProbeError {
        reason_code: "privacy_app".to_owned(),
        interaction: None,
    });
    drop(state);
    let pending_priv = discover_at(&runtime, 12, 2, 1020, 1025).expect("发现期未受限时可生成候选");
    runtime.auto_fit_prewrite(pending_priv, WaitInteractionState::NoInteraction);
    assert_no_writes(&rig);
}

#[test]
fn 桌面变化与最大化及多窗和不可枚举均失败关闭() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);
    assert!(runtime.set_auto_fit_dev_enabled(true));

    // 已有最大化窗 -> 预计算跳过。
    rig.windows.state.lock().unwrap().desktop_windows = Some(vec![desktop_win(
        1,
        EXISTING_FRAME,
        DisplayState::Maximized,
    )]);
    assert!(runtime.set_first_placement_enabled(true));
    assert!(discover_new(&runtime, 10, 2).is_none());

    // 已有 2 个普通窗 -> 预计算跳过。
    let two_windows = vec![
        desktop_win(1, EXISTING_FRAME, DisplayState::Normal),
        desktop_win(3, rect(980, 160, 400, 300), DisplayState::Normal),
    ];
    rig.windows.state.lock().unwrap().desktop_windows = Some(two_windows.clone());
    assert_eq!(runtime.refresh_first_placement_cache(), 0);

    // 恢复单普通窗后发现，但在写前插入第三窗 -> desktop_changed 零写入。
    rig.windows.state.lock().unwrap().desktop_windows =
        Some(vec![desktop_win(1, EXISTING_FRAME, DisplayState::Normal)]);
    assert_eq!(runtime.refresh_first_placement_cache(), 1);
    let pending = discover_new(&runtime, 11, 2).expect("单窗桌面应生成候选");
    rig.windows.state.lock().unwrap().desktop_windows = Some(two_windows);
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert!(rig.logger.contains("reason=desktop_changed"));
    assert_no_writes(&rig);

    // enumerate_desktop_windows 返回 None -> 失败关闭零写入。
    rig.windows.state.lock().unwrap().desktop_windows = None;
    assert_eq!(runtime.refresh_first_placement_cache(), 0);
    assert!(discover_new(&runtime, 12, 2).is_none());
    assert_no_writes(&rig);
}

#[test]
fn 写后回读越界时触发自写保护恢复且不签发成功提示() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);
    rig.windows.state.lock().unwrap().write_summary.actual = Some(rect(1300, 166, 640, 660));
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    let pending = discover_new(&runtime, 10, 2).expect("A3 场景应生成首次摆放候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);

    let state = rig.windows.state.lock().unwrap();
    assert_eq!(state.write_no_restore_calls.len(), 1);
    assert_eq!(state.restore_no_restore_calls, vec![2]);
    drop(state);
    assert!(rig.logger.contains("outcome=recovered"));
    assert!(rig.logger.contains("reason=readback_postcheck_failed"));
    assert!(runtime.lock_toast_service().latest().is_none());
    assert!(!runtime.undo_state_ipc().expect("读取撤销态").can_undo);
}

#[test]
fn 写后partial与缺失回读均触发恢复且恢复失败保留手动撤销() {
    // (a) outcome_kind == "partial" -> 即使回读接近也按未达标触发恢复。
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);
    {
        let mut state = rig.windows.state.lock().unwrap();
        state.write_summary.outcome_kind = "partial".to_owned();
        state.write_summary.reason_code = "readback_mismatch".to_owned();
    }
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));
    let pending = discover_new(&runtime, 10, 2).expect("应生成候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        vec![2]
    );
    assert!(rig.logger.contains("outcome=recovered"));
    assert!(runtime.lock_toast_service().latest().is_none());
    assert!(!runtime.undo_state_ipc().expect("读取撤销态").can_undo);

    // (b) outcome_kind == "succeeded" 但 actual == None -> 失败关闭触发恢复。
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);
    {
        let mut state = rig.windows.state.lock().unwrap();
        state.preserve_none_actual = true;
        state.write_summary.actual = None;
    }
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));
    let pending = discover_new(&runtime, 11, 2).expect("应生成候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        vec![2]
    );
    assert!(rig.logger.contains("outcome=recovered"));
    assert!(runtime.lock_toast_service().latest().is_none());
    assert!(!runtime.undo_state_ipc().expect("读取撤销态").can_undo);

    // (c) 恢复本身失败 -> recovery_failed，不发成功提示但保留撤销栈供手动恢复。
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);
    {
        let mut state = rig.windows.state.lock().unwrap();
        state.write_summary.actual = Some(rect(1300, 166, 640, 660));
        state.restore_results.insert(
            2,
            RestoreSummary {
                succeeded: false,
                reason_code: "access_denied".to_owned(),
            },
        );
    }
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));
    let pending = discover_new(&runtime, 12, 2).expect("应生成候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert!(rig.logger.contains("outcome=recovery_failed"));
    assert!(rig.logger.contains("reason=readback_recovery_failed"));
    assert!(runtime.lock_toast_service().latest().is_none());
    assert!(runtime.undo_state_ipc().expect("读取撤销态").can_undo);
}

#[test]
fn 空屏零到一到二与一到二跳过到三刷新预计算槽位() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_a3_scene(&rig, INCOMING_FRAME);
    rig.windows.state.lock().unwrap().desktop_windows = Some(Vec::new());
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    // 0 -> 1：无预计算槽位，跳过后刷新缓存应建立 1 个显示器槽位。
    assert!(discover_new(&runtime, 10, 1).is_none());
    rig.windows.state.lock().unwrap().desktop_windows =
        Some(vec![desktop_win(1, EXISTING_FRAME, DisplayState::Normal)]);
    assert_eq!(runtime.refresh_first_placement_cache(), 1);

    // 1 -> 2：第 2 窗不重叠跳过，刷新后 2 窗桌面应清空槽位。
    let non_overlapping = rect(980, 160, 420, 400);
    rig.windows
        .state
        .lock()
        .unwrap()
        .by_identity
        .insert(2, FakeSnapshot::new(2, "second.exe", non_overlapping));
    assert!(discover_new(&runtime, 11, 2).is_none());
    rig.windows.state.lock().unwrap().desktop_windows = Some(vec![
        desktop_win(1, EXISTING_FRAME, DisplayState::Normal),
        desktop_win(2, non_overlapping, DisplayState::Normal),
    ]);
    assert_eq!(runtime.refresh_first_placement_cache(), 0);

    // 第 3 窗出现时无过期单窗槽位，跳过且零写入。
    assert!(discover_new(&runtime, 12, 3).is_none());
    assert_no_writes(&rig);
}
