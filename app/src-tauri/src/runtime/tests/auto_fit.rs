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

pub(super) fn gate(window_raw: u64) -> GateSnapshot {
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
) -> Option<super::super::auto_fit::discover::PendingAutoFit<super::FakeWindowBackend>> {
    runtime.auto_fit_discover(
        gate(window_raw),
        NewWindowOrigin::NewlyAppeared,
        950,
        960,
        FakeIdentity(7),
        Some(APP_KEY.to_owned()),
    )
}

fn check_result_line(kind: &str, actual: Rect, affected: bool, issued: bool) {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    let mut state = rig.windows.state.lock().unwrap();
    if !affected {
        state.by_identity.get_mut(&7).unwrap().pre_visible = Some(actual);
        state.probe_result.as_mut().unwrap().rect = Some(actual);
    }
    state.write_summary = super::super::demo_actions::WriteSummary {
        counts_as_affected: affected,
        outcome_kind: kind.to_owned(),
        reason_code: kind.to_owned(),
        actual: Some(actual),
    };
    drop(state);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 206).unwrap();
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);

    assert_eq!(
        runtime.undo_state_ipc().unwrap().history_depth,
        u32::from(affected)
    );
    assert_eq!(runtime.auto_fit_toast_state_ipc().is_some(), issued);
    let lines = rig.logger.lines.lock().unwrap();
    let rows: Vec<_> = lines
        .iter()
        .filter(|l| l.starts_with("auto_fit window="))
        .collect();
    let before = if affected {
        "50,50,400,300"
    } else {
        "10,20,800,600"
    };
    let expected = format!(
        "auto_fit window=206 window_id=w_1 elapsed_ms=50 pre_visible={before} show_cmd=1 target=10,20,800,600 actual=10,20,{},600 outcome={kind} reason={kind} affected={affected} undo_finish_ok=true toast_issued={issued}",
        actual.width
    );
    assert_eq!(rows, [&expected]);
}

#[test]
fn result_line_success() {
    check_result_line("succeeded", rect(10, 20, 800, 600), true, true);
}

#[test]
fn result_line_partial() {
    check_result_line("partial", rect(10, 20, 900, 600), true, false);
}

#[test]
fn result_line_unchanged() {
    check_result_line("unchanged", rect(10, 20, 800, 600), false, false);
}

#[test]
fn queued_old_source_cannot_become_new_generation() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let (_, old_source) = runtime.auto_fit_switch();
    assert!(runtime.set_auto_fit_dev_enabled(false));
    assert!(runtime.set_auto_fit_dev_enabled(true));
    // 模拟旧观察器的事件在开关复位后才从队列取出。
    assert!(runtime
        .auto_fit_discover_from_source(
            old_source,
            gate(190),
            NewWindowOrigin::NewlyAppeared,
            950,
            960,
            FakeIdentity(7),
            Some(APP_KEY.to_owned()),
            None,
        )
        .is_none());
    assert!(discover(&runtime, 191).is_some());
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
    // 撤销走不还原恢复：逐次还原且栈清空；恢复前先登记自写保护（P2-3）。
    runtime.execute_auto_fit_undo_last().expect("撤销应成功");
    {
        let state = rig.windows.state.lock().unwrap();
        assert_eq!(state.restore_no_restore_calls, vec![7]);
        // 适配写入前标记一次 + 撤销恢复前标记一次。
        assert_eq!(state.mark_calls, vec![7, 7]);
        assert!(state.restore_calls.is_empty(), "绝不走普通还原路径");
    }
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
    // #170 起授权自动适配计入可暂停功能：toggle 只切暂停维度，
    // 绝不打开仍关闭的开发开关（恢复暂停同样不自动开开关）。
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert!(runtime.toggle_pause(), "授权后暂停维度可切换");
    assert!(
        !runtime.is_auto_fit_dev_enabled(),
        "暂停不得绕过/打开开发开关"
    );
    let snapshot = runtime.auto_fit_snapshot_ipc();
    assert!(!snapshot.switch_enabled && snapshot.paused && !snapshot.effective_enabled);
    assert!(runtime.toggle_pause());
    assert!(!runtime.is_auto_fit_dev_enabled(), "恢复暂停不打开开关");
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

fn set_outcome_tap(
    runtime: &FakeRuntime,
    sink: std::sync::Arc<std::sync::Mutex<Vec<super::super::auto_fit::AutoFitAuditRecord>>>,
) {
    let tap: std::sync::Arc<dyn Fn(&super::super::auto_fit::AutoFitAuditRecord) + Send + Sync> =
        std::sync::Arc::new(move |record| sink.lock().unwrap().push(record.clone()));
    *runtime.inner.auto_fit.outcome_tap.lock().unwrap() = Some(tap);
}

#[test]
fn 隐私名单读取失败_写前跳过且零标记零写入() {
    // P1-1 回归：读库失败时门禁隐私置 Unknown 并经策略跳过，绝不放行。
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 201).expect("应命中候选");
    rig.store
        .fail_local_only
        .store(true, std::sync::atomic::Ordering::SeqCst);
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    let state = rig.windows.state.lock().unwrap();
    assert!(state.write_no_restore_calls.is_empty());
    assert!(state.mark_calls.is_empty());
    assert!(rig.logger.contains("reason=privacy_unknown"));
}

#[test]
fn 隐私名单读取失败_生产启用回退关闭() {
    // P1-1 回归（生产启用路径）：存储关闭后读名单失败，启用拒绝且开关保持关闭。
    let dir = std::env::temp_dir().join(format!(
        "awm-auto-fit-privacy-{}-enable",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let runtime = super::super::production::create_production_runtime(LaunchMode::Normal, &dir)
        .expect("临时生产运行时应创建");
    runtime.inner.store.close();
    assert!(!runtime.enable_auto_fit_dev());
    assert!(!runtime.is_auto_fit_dev_enabled());
    runtime.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 跳过不标记自写保护_随后手拖可正常记录() {
    // P1-2 回归：等待期被跳过的窗口零自写标记，随后真实手动结束正常入缓存。
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 202).expect("应命中候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::Observed);
    assert!(rig.windows.state.lock().unwrap().mark_calls.is_empty());
    runtime.auto_fit_on_manual_ended(
        gate(202),
        &FakeIdentity(7),
        Some(APP_KEY.to_owned()),
        Some(rect(40, 50, 600, 450)),
        DisplayState::Normal,
        GeometrySource::ManualCompleted,
    );
    let stored = rig
        .store
        .get_manual_geometry(APP_KEY)
        .expect("手动结束应正常入缓存");
    assert_eq!((stored.offset_x, stored.offset_y), (40, 50));
    assert!(rig.logger.contains("auto_fit manual_recorded"));
}

#[test]
fn 离线跳过零标记_随后手拖可正常记录() {
    // P1-2 回归（换算跳过分支）：monitor_offline 跳过时同样零自写标记。
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_gone");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 203).expect("策略缓存命中在先");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert!(rig.windows.state.lock().unwrap().mark_calls.is_empty());
    assert!(rig.logger.contains("reason=monitor_offline"));
    runtime.auto_fit_on_manual_ended(
        gate(203),
        &FakeIdentity(7),
        Some(APP_KEY.to_owned()),
        Some(rect(60, 70, 500, 400)),
        DisplayState::Normal,
        GeometrySource::ManualCompleted,
    );
    assert!(rig.store.get_manual_geometry(APP_KEY).is_some());
}

#[test]
fn 撤销失败重试保持不还原模式() {
    // P2-3 回归：自动适配组进入待重试后，重试仍走不还原路径并先标记。
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 204).expect("应命中候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    rig.windows.state.lock().unwrap().restore_results.insert(
        7,
        super::super::demo_actions::RestoreSummary {
            succeeded: false,
            reason_code: "window_gone".to_owned(),
        },
    );
    runtime.execute_auto_fit_undo_last().expect("首轮撤销执行");
    assert_eq!(
        runtime.undo_state_ipc().unwrap().phase,
        crate::ipc::types::UndoPhase::RetryRequired
    );
    rig.windows.state.lock().unwrap().restore_results.remove(&7);
    runtime.execute_retry_undo().expect("重试应成功");
    let state = rig.windows.state.lock().unwrap();
    assert_eq!(state.restore_no_restore_calls, vec![7, 7]);
    assert!(state.restore_calls.is_empty(), "重试绝不走普通还原");
    assert_eq!(state.mark_calls.len(), 3, "适配 1 次 + 恢复 2 次均先标记");
}

#[test]
fn 撤销服务_逐组模式与重试模式保持() {
    // P2-3 服务层回归：不还原组待重试后模式不丢失，普通组模式为还原。
    use super::super::undo_service::UndoService;
    let mut service: UndoService<FakeIdentity, FakeSnapshot> = UndoService::new();
    let snap = FakeSnapshot::new(7, "app.exe", rect(50, 50, 400, 300));
    let token = service.begin().expect("开始待决组");
    service
        .record(&token, FakeIdentity(7), snap.clone())
        .expect("记录");
    service
        .finish_fit_with_mode(&token, &FakeIdentity(7), true, true)
        .expect("提交不还原组");
    service.begin_undo().expect("开始撤销");
    assert!(service.restore_no_restore_mode());
    let item = service
        .next_restore_item()
        .expect("取项应成功")
        .expect("应有恢复项");
    service
        .confirm_restore(&item.0, false, Some("window_gone"))
        .expect("确认失败");
    service.begin_retry().expect("开始重试");
    assert!(service.restore_no_restore_mode(), "重试保持不还原模式");
    let item = service
        .next_restore_item()
        .expect("取重试项应成功")
        .expect("应有重试项");
    service
        .confirm_restore(&item.0, true, None)
        .expect("确认成功");
    // 普通组模式为还原（默认）。
    let token = service.begin().expect("开始普通组");
    service
        .record(&token, FakeIdentity(7), snap)
        .expect("记录普通组");
    service
        .finish_fit(&token, &FakeIdentity(7), true)
        .expect("提交普通组");
    service.begin_undo().expect("开始普通撤销");
    assert!(!service.restore_no_restore_mode());
}

#[test]
fn 未变化不发射撤销事件且审计不计成功() {
    // S-1 + P2-1 回归：unchanged 不发撤销事件、不计 adapted。
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    {
        let mut state = rig.windows.state.lock().unwrap();
        let target = rect(10, 20, 800, 600);
        state.by_identity.get_mut(&7).unwrap().pre_visible = Some(target);
        state.probe_result.as_mut().unwrap().rect = Some(target);
    }
    rig.windows.state.lock().unwrap().write_summary = super::super::demo_actions::WriteSummary {
        counts_as_affected: false,
        outcome_kind: "unchanged".to_owned(),
        reason_code: "unchanged".to_owned(),
        actual: Some(rect(10, 20, 800, 600)),
    };
    let records = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    set_outcome_tap(&runtime, records.clone());
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 205).expect("应命中候选");
    runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert!(rig.emitter.phases().is_empty(), "未变化绝不发射撤销事件");
    assert!(!runtime.undo_state_ipc().unwrap().can_undo);
    let records = records.lock().unwrap();
    let last = records.last().expect("应有审计记录");
    assert!(!last.adapted && !last.changed);
    assert_eq!(last.outcome_kind, "unchanged");
}

#[test]
fn discovery_without_first_show_context_keeps_existing_grace_period() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(runtime
        .auto_fit_discover(
            gate(193),
            NewWindowOrigin::NewlyAppeared,
            100_000,
            130_001,
            FakeIdentity(7),
            Some(APP_KEY.to_owned())
        )
        .is_none());
    assert!(rig.logger.contains("candidate_expired"));
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
}

#[test]
fn stale_pending_never_queries_new_observer() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 194).unwrap();
    assert!(runtime.set_auto_fit_dev_enabled(false));
    assert!(runtime.set_auto_fit_dev_enabled(true));
    runtime.auto_fit_prewrite_with(pending, || panic!("不得查询新代观察器"));
    let state = rig.windows.state.lock().unwrap();
    assert!(state.write_no_restore_calls.is_empty() && state.mark_calls.is_empty());
}

#[path = "pause_exit.rs"]
mod pause_exit;

#[test]
fn input_after_policy_check_cancels_pending_undo_and_write() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let pending = discover(&runtime, 196).unwrap();
    let count = std::cell::Cell::new(0);
    runtime.auto_fit_prewrite_with(pending, || {
        count.set(count.get() + 1);
        if count.get() == 1 {
            WaitInteractionState::NoInteraction
        } else {
            WaitInteractionState::Observed
        }
    });
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    let undo = runtime.undo_state_ipc().unwrap();
    assert_eq!(undo.history_depth, 0);
    assert_eq!(undo.active_item_count, 0);
    assert!(rig.windows.state.lock().unwrap().mark_calls.is_empty());
    assert!(rig.logger.contains("interaction_unknown"));
}

#[test]
fn first_show_deadline_applies_after_final_mark_wait() {
    for (elapsed, writes) in [(249, true), (250, true), (251, false)] {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
        seed_record(&*rig.store, "mon_main");
        arm(&rig);
        assert!(runtime.set_auto_fit_dev_enabled(true));
        let mut pending = discover(&runtime, 207).unwrap();
        pending.first_show = Some(super::super::auto_fit::discover::FirstShowFit {
            visible_at: 950,
            rect: rect(50, 50, 400, 300),
        });
        runtime.auto_fit_prewrite_checked(
            pending,
            || WaitInteractionState::NoInteraction,
            |_| {
                rig.windows.state.lock().unwrap().tick = 950 + elapsed;
                Some(|_: bool| {})
            },
        );
        assert_eq!(
            rig.windows
                .state
                .lock()
                .unwrap()
                .write_no_restore_calls
                .len(),
            usize::from(writes),
            "elapsed={elapsed}"
        );
        assert_eq!(
            runtime.undo_state_ipc().unwrap().history_depth,
            u32::from(writes)
        );
    }
}

#[test]
fn first_show_deadline_applies_inside_window_backend() {
    use super::window_fake::RestoreGate;
    use std::time::Duration;

    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let mut pending = discover(&runtime, 208).unwrap();
    pending.first_show = Some(super::super::auto_fit::discover::FirstShowFit {
        visible_at: 950,
        rect: rect(50, 50, 400, 300),
    });
    let write_gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().write_gate = Some(write_gate.clone());
    std::thread::scope(|scope| {
        let writing =
            scope.spawn(|| runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction));
        let entered = write_gate.wait_entered(Duration::from_secs(5));
        rig.windows.state.lock().unwrap().tick = 1201;
        write_gate.release();
        writing.join().unwrap();
        assert!(entered, "应已通过写前标记并进入 Fake 窗口后端");
    });
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    assert_eq!(runtime.undo_state_ipc().unwrap().history_depth, 0);
}

#[test]
fn first_show_requires_unchanged_geometry_at_probe_and_snapshot() {
    for missing_probe in [true, false] {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
        seed_record(&*rig.store, "mon_main");
        arm(&rig);
        assert!(runtime.set_auto_fit_dev_enabled(true));
        let mut pending = discover(&runtime, 209).unwrap();
        pending.first_show = Some(super::super::auto_fit::discover::FirstShowFit {
            visible_at: 950,
            rect: rect(50, 50, 400, 300),
        });
        {
            let mut state = rig.windows.state.lock().unwrap();
            if missing_probe {
                state.probe_result.as_mut().unwrap().rect = None;
            } else {
                state.by_identity.get_mut(&7).unwrap().pre_visible = Some(rect(51, 50, 400, 300));
            }
        }
        runtime.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
        assert!(rig
            .windows
            .state
            .lock()
            .unwrap()
            .write_no_restore_calls
            .is_empty());
        assert_eq!(runtime.undo_state_ipc().unwrap().history_depth, 0);
    }
}

#[test]
fn first_show_of_long_hidden_create_uses_show_time_but_keeps_pause_watermark() {
    use super::super::auto_fit::discover::FirstShowFit;
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    rig.windows.state.lock().unwrap().tick = 40_010;
    let (_, generation) = runtime.auto_fit_switch();
    let discover = |serial| {
        runtime.auto_fit_discover_from_source(
            generation,
            gate(serial),
            NewWindowOrigin::NewlyAppeared,
            500,
            40_005,
            FakeIdentity(7),
            Some(APP_KEY.to_owned()),
            Some(FirstShowFit {
                visible_at: 40_000,
                rect: rect(50, 50, 400, 300),
            }),
        )
    };
    assert!(discover(210).is_some(), "隐藏时长不能耗掉首显机会");
    assert!(runtime.toggle_pause());
    assert!(runtime.toggle_pause());
    assert!(discover(211).is_none(), "首显不能绕过 CREATE 的恢复水位");
}
