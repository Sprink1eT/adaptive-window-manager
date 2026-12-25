//! 001-A 首次摆放 Codex 审查回归测试（R1/R2/R3，#352 / PR #355）。
//!
//! 覆盖：
//! - R1：写后未达标时用户接管或 `mark_if_idle` 失败绝不发恢复写；安全空闲时仍可恢复；
//! - R2：跨屏第三窗侵入工作区/目标框、非可信 DWM 边界、写后桌面变化实时复核；
//! - R3：标记完成后、真实写窗前的最终 deadline 复核。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use wm_core::auto_fit_policy::{
    AdjustPermission, AppId, DisplayState, ElevationState, GateSnapshot, IdentityState,
    InteractionState, NewWindowOrigin, PrivacyState, WaitInteractionState, WindowId,
    WindowValidity,
};
use wm_core::frame_geometry::Rect;

use super::super::auto_fit::discover::PendingAutoFit;
use super::super::demo_actions::{AutoFitProbeRt, DesktopWindowRt, MonitorRt};
use super::super::LaunchMode;
use super::window_fake::{FakeIdentity, FakeSnapshot, FakeWindowBackend};
use super::{build_runtime, rect, FakeRuntime, TestRig};

const APP_KEY: &str = "app_0123456789abcdef0123456789abcdef";
const APP_RAW: u64 = 0x0123_4567_89ab_cdef;
const LEFT_MON: &str = "mon_left";
const RIGHT_MON: &str = "mon_right";
const LEFT_WORK_AREA: Rect = Rect {
    x: 0,
    y: 0,
    width: 1440,
    height: 900,
};
const RIGHT_WORK_AREA: Rect = Rect {
    x: 1440,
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

fn win_on(
    id: u64,
    monitor_key: &str,
    work_area: Rect,
    frame: Rect,
    display_state: DisplayState,
) -> DesktopWindowRt<FakeIdentity> {
    DesktopWindowRt {
        identity: FakeIdentity(id),
        monitor_key: monitor_key.to_owned(),
        work_area,
        visible_frame: frame,
        display_state,
    }
}

fn arm_left_scene(rig: &TestRig) {
    let left_mon = MonitorRt {
        monitor_key: LEFT_MON.to_owned(),
        work_area: LEFT_WORK_AREA,
        dpi: Some(96),
    };
    let mut state = rig.windows.state.lock().unwrap();
    state.monitors = vec![left_mon.clone()];
    state.monitor = Some(left_mon);
    state.desktop_windows = Some(vec![win_on(
        1,
        LEFT_MON,
        LEFT_WORK_AREA,
        EXISTING_FRAME,
        DisplayState::Normal,
    )]);
    state
        .by_identity
        .insert(2, FakeSnapshot::new(2, "incoming.exe", INCOMING_FRAME));
    state.probe_result = Ok(AutoFitProbeRt {
        app_id: AppId::new(APP_RAW).expect("测试 AppId"),
        app_key_text: Some(APP_KEY.to_owned()),
        rect: Some(INCOMING_FRAME),
        display_state: DisplayState::Normal,
    });
    state.tick = 1010;
}

fn discover_new(
    runtime: &FakeRuntime,
    serial: u64,
    id: u64,
) -> Option<PendingAutoFit<FakeWindowBackend>> {
    runtime.auto_fit_discover(
        gate(serial),
        NewWindowOrigin::NewlyAppeared,
        1000,
        1010,
        FakeIdentity(id),
        Some(APP_KEY.to_owned()),
    )
}

#[test]
fn r1_写后出现用户接管时禁止恢复且保留撤销与真实partial结果() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_left_scene(&rig);
    {
        let mut state = rig.windows.state.lock().unwrap();
        state.write_summary.outcome_kind = "partial".to_owned();
        state.write_summary.reason_code = "readback_mismatch".to_owned();
    }
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    let pending = discover_new(&runtime, 10, 2).expect("应生成首次摆放候选");
    let wait_calls = AtomicUsize::new(0);
    let wait = || {
        // 写前（第 1 次）空闲；首次写窗后恢复门禁（第 2 次）检测到用户接管。
        if wait_calls.fetch_add(1, Ordering::SeqCst) == 0 {
            WaitInteractionState::NoInteraction
        } else {
            WaitInteractionState::Observed
        }
    };
    let windows = Arc::clone(&rig.windows);
    runtime.auto_fit_prewrite_checked(pending, wait, |identity| {
        windows.state.lock().unwrap().mark_calls.push(identity.0);
        Some(|_: bool| {})
    });

    let state = rig.windows.state.lock().unwrap();
    assert_eq!(state.write_no_restore_calls.len(), 1);
    assert!(
        state.restore_no_restore_calls.is_empty(),
        "用户接管后绝不得发起恢复写窗"
    );
    drop(state);
    let undo = runtime.undo_state_ipc().expect("读取撤销态");
    assert!(undo.can_undo);
    assert_eq!(undo.history_depth, 1);
    assert!(rig.logger.contains("outcome=partial"));
    assert!(rig.logger.contains("reason=readback_mismatch"));
    assert!(rig
        .logger
        .contains("recovery skipped window=10 reason=user_interacting"));
    assert!(runtime.lock_toast_service().latest().is_none());
}

#[test]
fn r1_恢复标记失败时禁止恢复且保留撤销与真实partial结果() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_left_scene(&rig);
    {
        let mut state = rig.windows.state.lock().unwrap();
        state.write_summary.outcome_kind = "partial".to_owned();
        state.write_summary.reason_code = "readback_mismatch".to_owned();
    }
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    let pending = discover_new(&runtime, 11, 2).expect("应生成首次摆放候选");
    let mark_calls = AtomicUsize::new(0);
    runtime.auto_fit_prewrite_checked(
        pending,
        || WaitInteractionState::NoInteraction,
        |_| {
            // 首次写前标记成功；恢复标记返回 None 阻止恢复。
            if mark_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Some(|_: bool| {})
            } else {
                None
            }
        },
    );

    let state = rig.windows.state.lock().unwrap();
    assert_eq!(state.write_no_restore_calls.len(), 1);
    assert!(state.restore_no_restore_calls.is_empty());
    drop(state);
    let undo = runtime.undo_state_ipc().expect("读取撤销态");
    assert!(undo.can_undo);
    assert_eq!(undo.history_depth, 1);
    assert!(rig.logger.contains("outcome=partial"));
    assert!(rig
        .logger
        .contains("recovery skipped window=11 reason=mark_idle_failed"));
    assert!(runtime.lock_toast_service().latest().is_none());
}

#[test]
fn r1_安全空闲状态下写后未达标仍正常执行自写保护恢复() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_left_scene(&rig);
    {
        let mut state = rig.windows.state.lock().unwrap();
        state.write_summary.outcome_kind = "partial".to_owned();
        state.write_summary.reason_code = "readback_mismatch".to_owned();
    }
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    let pending = discover_new(&runtime, 12, 2).expect("应生成首次摆放候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);

    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        vec![2]
    );
    let undo = runtime.undo_state_ipc().expect("读取撤销态");
    assert!(!undo.can_undo);
    assert_eq!(undo.history_depth, 0);
    assert!(rig.logger.contains("outcome=recovered"));
    assert!(runtime.lock_toast_service().latest().is_none());
}

#[test]
fn r2_跨屏第三窗侵入左屏工作区在预计算与写前均拒绝写入() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_left_scene(&rig);
    let w3_spill = win_on(
        3,
        RIGHT_MON,
        RIGHT_WORK_AREA,
        rect(1300, 160, 600, 600),
        DisplayState::Normal,
    );
    // 预计算阶段已有跨屏侵入窗 W3 -> 左屏槽位应被跳过。
    rig.windows.state.lock().unwrap().desktop_windows = Some(vec![
        win_on(
            1,
            LEFT_MON,
            LEFT_WORK_AREA,
            EXISTING_FRAME,
            DisplayState::Normal,
        ),
        w3_spill.clone(),
    ]);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));
    assert!(discover_new(&runtime, 10, 2).is_none());
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());

    // 发现期仅单窗，但写前 W3 跨屏侵入 -> desktop_changed 零写入。
    rig.windows.state.lock().unwrap().desktop_windows = Some(vec![win_on(
        1,
        LEFT_MON,
        LEFT_WORK_AREA,
        EXISTING_FRAME,
        DisplayState::Normal,
    )]);
    assert_eq!(runtime.refresh_first_placement_cache(), 1);
    let pending = discover_new(&runtime, 11, 2).expect("单窗左屏应生成候选");
    rig.windows.state.lock().unwrap().desktop_windows = Some(vec![
        win_on(
            1,
            LEFT_MON,
            LEFT_WORK_AREA,
            EXISTING_FRAME,
            DisplayState::Normal,
        ),
        w3_spill,
    ]);
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert!(rig.logger.contains("reason=desktop_changed"));
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
}

#[test]
fn r2_非可信dwm边界在发现与写前均被拒绝且零写入() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_left_scene(&rig);
    rig.windows.state.lock().unwrap().trusted_dwm_frame = false;
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    assert!(discover_new(&runtime, 10, 2).is_none());
    assert!(rig.logger.contains("reason=untrusted_frame_bounds"));
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
}

#[test]
fn r2_写后实时桌面出现侵入窗时触发恢复而非误报成功() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_left_scene(&rig);
    {
        let mut state = rig.windows.state.lock().unwrap();
        state.echo_target_on_write = true;
        // 模拟写后已有第三窗在左屏工作区内（或与回读框相交）：
        // 在 mark_if_idle 闭包中注入第三窗，确保写前复核通过而写后实况复核失败。
    }
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    let pending = discover_new(&runtime, 13, 2).expect("应生成候选");
    let windows = Arc::clone(&rig.windows);
    let injected = AtomicUsize::new(0);
    runtime.auto_fit_prewrite_checked(
        pending,
        || WaitInteractionState::NoInteraction,
        |_| {
            if injected.fetch_add(1, Ordering::SeqCst) == 0 {
                let mut state = windows.state.lock().unwrap();
                state.desktop_windows = Some(vec![
                    win_on(
                        1,
                        LEFT_MON,
                        LEFT_WORK_AREA,
                        EXISTING_FRAME,
                        DisplayState::Normal,
                    ),
                    win_on(
                        3,
                        RIGHT_MON,
                        RIGHT_WORK_AREA,
                        rect(1300, 160, 600, 600),
                        DisplayState::Normal,
                    ),
                ]);
            }
            Some(|_: bool| {})
        },
    );

    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        vec![2]
    );
    assert!(rig.logger.contains("outcome=recovered"));
    assert!(rig.logger.contains("reason=readback_postcheck_failed"));
    assert!(runtime.lock_toast_service().latest().is_none());
}

#[test]
fn r3_标记期间时钟超过候选deadline时在真实写窗前取消且零写入() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_left_scene(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    let pending = discover_new(&runtime, 14, 2).expect("应生成候选");
    let windows = Arc::clone(&rig.windows);
    runtime.auto_fit_prewrite_checked(
        pending,
        || WaitInteractionState::NoInteraction,
        |_| {
            // observed_at_ms = 1010，deadline_ms = 1310；推进到 1510（+500ms）触发最终复核取消。
            windows.state.lock().unwrap().tick = 1510;
            Some(|_: bool| {})
        },
    );

    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    assert!(rig.logger.contains("reason=candidate_expired"));
    let undo = runtime.undo_state_ipc().expect("读取撤销态");
    assert!(!undo.can_undo);
    assert_eq!(undo.history_depth, 0);
}

#[test]
fn r2_写后回弹且用户接管时保护生效不恢复且不误报成功() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
    arm_left_scene(&rig);
    {
        let mut state = rig.windows.state.lock().unwrap();
        // 首次回读报目标框 (800,166,640,660)，但最新快照与桌面列表仍回弹在原框。
        state.echo_target_on_write = false;
        state.write_summary.outcome_kind = "succeeded".to_owned();
        state.write_summary.reason_code = "succeeded".to_owned();
        state.write_summary.actual = Some(rect(800, 166, 640, 660));
    }
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_first_placement_enabled(true));

    let pending = discover_new(&runtime, 20, 2).expect("应生成首次摆放候选");
    let wait_calls = AtomicUsize::new(0);
    runtime.auto_fit_prewrite_checked(
        pending,
        || {
            if wait_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                WaitInteractionState::NoInteraction
            } else {
                WaitInteractionState::Observed
            }
        },
        |_| Some(|_: bool| {}),
    );

    let state = rig.windows.state.lock().unwrap();
    assert_eq!(state.write_no_restore_calls.len(), 1);
    assert!(state.restore_no_restore_calls.is_empty());
    drop(state);
    let undo = runtime.undo_state_ipc().expect("读取撤销态");
    assert!(undo.can_undo);
    assert_eq!(undo.history_depth, 1);
    assert!(rig.logger.contains("outcome=unconfirmed"));
    assert!(rig.logger.contains("reason=readback_postcheck_failed"));
    assert!(runtime.lock_toast_service().latest().is_none());
}

#[test]
fn r2_写后回弹或改尺寸在空闲时安全恢复且不误报成功() {
    let cases = [
        ("回弹原位", INCOMING_FRAME),
        ("改尺寸", rect(800, 166, 600, 600)),
    ];
    for (idx, (label, bounced_frame)) in cases.into_iter().enumerate() {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
        arm_left_scene(&rig);
        {
            let mut state = rig.windows.state.lock().unwrap();
            state.echo_target_on_write = false;
            state.write_summary.outcome_kind = "succeeded".to_owned();
            state.write_summary.reason_code = "succeeded".to_owned();
            state.write_summary.actual = Some(rect(800, 166, 640, 660));
            state.post_write_desktop_windows = Some(vec![
                win_on(
                    1,
                    LEFT_MON,
                    LEFT_WORK_AREA,
                    EXISTING_FRAME,
                    DisplayState::Normal,
                ),
                win_on(
                    2,
                    LEFT_MON,
                    LEFT_WORK_AREA,
                    bounced_frame,
                    DisplayState::Normal,
                ),
            ]);
        }
        assert!(runtime.set_auto_fit_dev_enabled(true));
        assert!(runtime.set_first_placement_enabled(true));
        let pending = discover_new(&runtime, 21 + idx as u64, 2).expect(label);
        runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);

        assert_eq!(
            rig.windows.state.lock().unwrap().restore_no_restore_calls,
            vec![2],
            "{label}应触发恢复"
        );
        assert!(rig.logger.contains("outcome=recovered"), "{label}");
        assert!(
            rig.logger.contains("reason=readback_postcheck_failed"),
            "{label}"
        );
        assert!(runtime.lock_toast_service().latest().is_none(), "{label}");
    }
}

#[test]
fn r2_写后桌面列表缺失新窗_新窗框不符_或原窗位移均拒绝成功() {
    let target = rect(800, 166, 640, 660);
    let existing_ok = win_on(
        1,
        LEFT_MON,
        LEFT_WORK_AREA,
        EXISTING_FRAME,
        DisplayState::Normal,
    );
    let existing_moved = win_on(
        1,
        LEFT_MON,
        LEFT_WORK_AREA,
        rect(90, 160, 880, 680),
        DisplayState::Normal,
    );
    let incoming_resized = win_on(
        2,
        LEFT_MON,
        LEFT_WORK_AREA,
        rect(800, 166, 600, 600),
        DisplayState::Normal,
    );
    let incoming_ok = win_on(2, LEFT_MON, LEFT_WORK_AREA, target, DisplayState::Normal);
    let cases = [
        ("缺失新窗", vec![existing_ok.clone()]),
        ("新窗框不符", vec![existing_ok.clone(), incoming_resized]),
        (
            "新窗重复",
            vec![existing_ok, incoming_ok.clone(), incoming_ok.clone()],
        ),
        ("原窗位移", vec![existing_moved, incoming_ok]),
    ];
    for (idx, (label, post_windows)) in cases.into_iter().enumerate() {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
        arm_left_scene(&rig);
        {
            let mut state = rig.windows.state.lock().unwrap();
            // echo_target_on_write 确保 latest snapshot pre_visible == Some(target)，
            // 随后由 post_write_desktop_windows 单独注入桌面列表不一致。
            state.echo_target_on_write = true;
            state.post_write_desktop_windows = Some(post_windows);
        }
        assert!(runtime.set_auto_fit_dev_enabled(true));
        assert!(runtime.set_first_placement_enabled(true));
        let pending = discover_new(&runtime, 30 + idx as u64, 2).expect(label);
        runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);

        assert_eq!(
            rig.windows.state.lock().unwrap().restore_no_restore_calls,
            vec![2],
            "{label}应拒绝成功并触发恢复"
        );
        assert!(rig.logger.contains("outcome=recovered"), "{label}");
        assert!(
            rig.logger.contains("reason=readback_postcheck_failed"),
            "{label}"
        );
        assert!(runtime.lock_toast_service().latest().is_none(), "{label}");
    }
}
