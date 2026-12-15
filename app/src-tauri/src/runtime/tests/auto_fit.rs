//! 自动适配协调器单测（#168）：Fake 后端驱动两阶段与真实撤销栈。

use wm_core::auto_fit_policy::{
    AdjustPermission, AppId, DisplayState, ElevationState, GateSnapshot, GeometrySource,
    IdentityState, InteractionState, NewWindowOrigin, PrivacyState, WaitInteractionState, WindowId,
    WindowValidity,
};
use wm_core::frame_geometry::Rect;
use wm_store::ManualGeometry;

use super::super::demo_actions::AutoFitProbeRt;
use super::super::{LaunchMode, StorePort};
use super::window_fake::{FakeIdentity, FakeSnapshot};
use super::{build_runtime, rect, FakeRuntime};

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

fn seed_record(rig_store: &dyn StorePort, monitor_key: &str) {
    rig_store
        .put_manual_geometry(&ManualGeometry {
            app_key: APP_KEY.to_owned(),
            offset_x: 10,
            offset_y: 20,
            width: 800,
            height: 600,
            dpi: 96,
            monitor_key: monitor_key.to_owned(),
        })
        .expect("种子记录应落库");
}

/// 布防 Fake：身份 7 的快照、探针通过、时钟 1000。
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

fn discover(
    runtime: &FakeRuntime,
    window_raw: u64,
) -> Option<super::super::auto_fit::PendingAutoFit<super::FakeWindowBackend>> {
    runtime.auto_fit_discover(
        gate(window_raw),
        NewWindowOrigin::NewlyAppeared,
        950,
        960,
        FakeIdentity(7),
        Some(APP_KEY.to_owned()),
    )
}

#[test]
fn 开发开关默认关闭_有缓存也零写零撤销() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    // 从未启用：发现即登记并以开关关闭跳过，绝不进入写前。
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert!(discover(&runtime, 100).is_none());
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    assert!(!runtime.undo_state_ipc().unwrap().can_undo);
    assert!(rig.logger.contains("reason=switch_disabled"));
}

#[test]
fn 显式启用后适配并可撤销_计时入日志() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 101).expect("应命中候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    {
        let state = rig.windows.state.lock().unwrap();
        assert_eq!(
            state.write_no_restore_calls,
            vec![(7, rect(10, 20, 800, 600))]
        );
    }
    assert!(runtime.undo_state_ipc().unwrap().can_undo);
    assert!(rig.logger.contains("elapsed_ms=50"));
    // 撤销走不还原恢复：逐次还原且栈清空。
    runtime.execute_auto_fit_undo_last().expect("撤销应成功");
    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        vec![7]
    );
    assert!(!runtime.undo_state_ipc().unwrap().can_undo);
}

#[test]
fn 关再开不追溯已有窗() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime.set_auto_fit_dev_enabled(false));
    // 关闭期间出现的窗口先登记（开关关闭跳过）。
    assert!(discover(&runtime, 102).is_none());
    assert!(runtime.set_auto_fit_dev_enabled(true));
    // 重开后同实例再次发现：已登记 → 重复事件跳过，绝不追溯适配。
    assert!(discover(&runtime, 102).is_none());
    assert!(rig.logger.contains("reason=duplicate_window_event"));
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
}

#[test]
fn 暂停切换不得绕过开发开关() {
    let (runtime, _rig) = build_runtime(LaunchMode::Normal, false);
    // 普通模式无可暂停功能：toggle 为安全无操作，开关仍关闭。
    assert!(!runtime.toggle_pause());
    assert!(!runtime.is_auto_fit_dev_enabled());
}

#[test]
fn 原屏离线写前跳过且零写入() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_gone");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 103).expect("策略缓存命中在先");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    assert!(!runtime.undo_state_ipc().unwrap().can_undo);
    assert!(rig.logger.contains("reason=monitor_offline"));
}

#[test]
fn 等待期交互跳过() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 104).expect("应命中候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::Observed);
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    assert!(rig.logger.contains("reason=user_interacting"));
}

#[test]
fn 最大化探针跳过且不走还原() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    rig.windows.state.lock().unwrap().probe_result = Ok(AutoFitProbeRt {
        app_id: AppId::new(APP_RAW).expect("测试 AppId"),
        app_key_text: Some(APP_KEY.to_owned()),
        rect: Some(rect(0, 0, 1920, 1040)),
        display_state: DisplayState::Maximized,
    });
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 105).expect("应命中候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    assert!(rig.logger.contains("reason=non_normal_state"));
}

#[test]
fn 手动结束写库后新窗命中_自动来源不入缓存() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    // 自动适配来源几何先行拒绝：存储仍为空。
    runtime.auto_fit_on_manual_ended(
        gate(106),
        &FakeIdentity(7),
        Some(APP_KEY.to_owned()),
        Some(rect(30, 40, 700, 500)),
        DisplayState::Normal,
        GeometrySource::AutoFit,
    );
    assert!(rig.store.get_manual_geometry(APP_KEY).is_none());
    // 真实手动完成：写库（相对 mon_main 工作区原点）并更新策略缓存。
    runtime.auto_fit_on_manual_ended(
        gate(106),
        &FakeIdentity(7),
        Some(APP_KEY.to_owned()),
        Some(rect(30, 40, 700, 500)),
        DisplayState::Normal,
        GeometrySource::ManualCompleted,
    );
    let stored = rig
        .store
        .get_manual_geometry(APP_KEY)
        .expect("手动几何应入快照");
    assert_eq!(
        (
            stored.offset_x,
            stored.offset_y,
            stored.width,
            stored.height
        ),
        (30, 40, 700, 500)
    );
    assert_eq!(stored.monitor_key, "mon_main");
    // 新窗命中刚记录几何并写入。
    let pending = discover(&runtime, 107).expect("应命中手动缓存");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert_eq!(
        rig.windows.state.lock().unwrap().write_no_restore_calls,
        vec![(7, rect(30, 40, 700, 500))]
    );
}

#[test]
fn 验收演示模式拒绝启用开发开关() {
    let (runtime, _rig) = build_runtime(LaunchMode::AcceptanceDemo, false);
    assert!(!runtime.set_auto_fit_dev_enabled(true));
    assert!(!runtime.is_auto_fit_dev_enabled());
}

#[test]
fn 销毁后同槽新实例可重新命中() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let first = discover(&runtime, 108).expect("首次候选");
    runtime.auto_fit_on_destroyed(wm_core::auto_fit_policy::WindowInstance {
        window_id: WindowId::new(108).expect("测试 WindowId"),
        generation: 1,
    });
    drop(first);
    // 销毁清理后同序列号新实例（新代次门禁）仍可发现；代次由上层喂入。
    let mut g2 = gate(108);
    g2.window_generation = 2;
    let pending = runtime.auto_fit_discover(
        g2,
        NewWindowOrigin::NewlyAppeared,
        950,
        960,
        FakeIdentity(7),
        Some(APP_KEY.to_owned()),
    );
    assert!(pending.is_some(), "清理后新实例应可重新命中");
    let _: Rect = rect(0, 0, 1, 1);
}
