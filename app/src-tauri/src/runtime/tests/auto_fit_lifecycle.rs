//! 普通模式零热键，空临时库不枚举显示器；只替换平台观察器，绝不装钩子。
use super::super::{auto_fit::AutoFitObservationHandle, production::assemble_runtime, LaunchMode};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc, Arc,
};
use wm_core::auto_fit_policy::WaitInteractionState;
use wm_win::window_observation::{ObservationEvent, ObservationSkipReason, ObservedWindow};

struct Handle {
    stops: Arc<AtomicUsize>,
    fail_shutdown: bool,
}
impl AutoFitObservationHandle for Handle {
    fn shutdown(&mut self) -> Result<(), String> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        if self.fail_shutdown {
            return Err("injected_shutdown_failure".to_owned());
        }
        Ok(())
    }
    fn wait_state(&self, _: &ObservedWindow) -> WaitInteractionState {
        unreachable!()
    }
    fn mark_programmatic_identity(&self, _: &wm_win::window_snapshot::WindowIdentity) -> bool {
        unreachable!()
    }
}

#[test]
fn production_switch_serializes_install_restart_queue_and_exit() {
    let dir = std::env::temp_dir().join(format!(
        "awm-217-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let runtime = assemble_runtime(LaunchMode::Normal, &dir, None, None).unwrap();
    runtime.set_auto_fit_authorized(true);
    let stops = Arc::new(AtomicUsize::new(0));
    let counter = stops.clone();
    let installs = AtomicUsize::new(0);
    let (send, recv) = mpsc::channel();
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let ready = barrier.clone();
    runtime.bind_observer(
        Box::new(move |_, sink| {
            let n = installs.fetch_add(1, Ordering::SeqCst);
            if n == 0 || n == 5 {
                return Err("injected".into());
            }
            // 安装期间入队，必须等整次切换发布成功后才能分发。
            if n == 3 {
                sink.on_observation(&ObservationEvent::Skipped {
                    window: None,
                    reason: ObservationSkipReason::ExistingAtStartup,
                });
            }
            send.send(sink).unwrap();
            if n == 1 {
                ready.wait();
            }
            Ok(Box::new(Handle {
                stops: counter.clone(),
                fail_shutdown: false,
            }))
        }),
        None,
    );
    assert!(!runtime.enable_auto_fit_dev());
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert!(runtime.inner.auto_fit.observation.lock().unwrap().is_none());
    assert!(runtime.inner.auto_fit.worker.lock().unwrap().is_none());
    assert!(runtime.inner.auto_fit.worker_tx.lock().unwrap().is_none());
    let concurrent = runtime.clone();
    let start = std::thread::spawn(move || concurrent.set_auto_fit_dev_enabled(true));
    let old = recv
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let concurrent = runtime.clone();
    let stop = std::thread::spawn(move || concurrent.disable_auto_fit_dev());
    barrier.wait();
    assert!(start.join().unwrap());
    stop.join().unwrap();
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert!(runtime.enable_auto_fit_dev());
    assert_new_serial(&runtime);
    assert!(runtime.set_auto_fit_dev_enabled(false));
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert_new_serial(&runtime);
    recv.recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    assert!(runtime.set_auto_fit_dev_enabled(true));
    let new = recv
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    assert!(recv.try_recv().is_err());
    old.on_observation(&ObservationEvent::Skipped {
        window: None,
        reason: ObservationSkipReason::DuplicateEvent,
    });
    new.on_observation(&ObservationEvent::Skipped {
        window: None,
        reason: ObservationSkipReason::UnknownOrigin,
    });
    let path = wm_core::log_dir(&dir).join("adaptive-wm.log");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let log = std::fs::read_to_string(&path).unwrap();
        if log.contains("reason=unknown_origin") {
            assert!(!log.contains("reason=duplicate_event"));
            assert!(log.contains("reason=existing_at_startup"));
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(runtime.toggle_pause());
    assert!(runtime.is_auto_fit_dev_enabled());
    assert!(!runtime.auto_fit_switch().0);
    assert!(
        runtime.inner.auto_fit.observation.lock().unwrap().is_some(),
        "暂停期间手调观察器必须保留"
    );
    let generation = runtime.auto_fit_switch().1;
    assert!(runtime.begin_observation(generation).is_some());
    assert!(runtime.toggle_pause());
    assert_eq!(runtime.auto_fit_switch(), (true, generation));
    assert!(recv.try_recv().is_err());
    // 暂停中切换开关仍安装观察器，重装失败必须回退关闭。
    assert!(runtime.toggle_pause());
    assert!(runtime.toggle_auto_fit_from_tray());
    assert!(runtime.begin_observation(generation).is_none());
    assert!(runtime.toggle_auto_fit_from_tray());
    recv.recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    assert!(runtime.inner.auto_fit.observation.lock().unwrap().is_some());
    assert!(!runtime.auto_fit_switch().0);
    assert!(runtime.toggle_pause());
    assert_new_serial(&runtime);
    assert!(runtime.toggle_auto_fit_from_tray());
    assert!(!runtime.toggle_auto_fit_from_tray());
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert!(!runtime.auto_fit_paused());
    assert!(runtime.inner.auto_fit.observation.lock().unwrap().is_none());
    assert!(runtime.toggle_auto_fit_from_tray());
    assert!(runtime.auto_fit_switch().0);
    recv.recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    assert!(runtime.toggle_auto_fit_from_tray());
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert!(runtime.toggle_auto_fit_from_tray());
    recv.recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    runtime.set_auto_fit_authorized(false);
    assert!(!runtime.toggle_auto_fit_from_tray());
    assert!(runtime.inner.auto_fit.observation.lock().unwrap().is_none());
    runtime.set_auto_fit_authorized(true);
    assert!(runtime.enable_auto_fit_dev());
    runtime.shutdown();
    assert!(!runtime.enable_auto_fit_dev());
    assert_eq!(stops.load(Ordering::SeqCst), 7);
    assert!(runtime.inner.auto_fit.worker.lock().unwrap().is_none());
    assert!(runtime.inner.auto_fit.worker_tx.lock().unwrap().is_none());
    assert!(runtime.inner.auto_fit.observation.lock().unwrap().is_none());
    drop(runtime);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 模拟观察器重建后从序号 1 开始；只操作生产策略，不构造平台身份或调用窗口后端。
fn assert_new_serial(runtime: &super::super::ProductionRuntime) {
    use wm_core::auto_fit_policy::{
        DiscoveryDecision, DiscoveryObservation, DisplayState, GeometrySource,
        ManualGeometryObservation, NewWindowOrigin,
    };
    let gate = super::auto_fit::gate(1);
    let (switch_enabled, switch_generation) = runtime.auto_fit_switch();
    let mut policy = runtime.inner.auto_fit.policy.lock().unwrap();
    policy.record_manual_geometry(ManualGeometryObservation {
        gate,
        rect: super::rect(10, 20, 800, 600),
        display_state: DisplayState::Normal,
        source: GeometrySource::ManualCompleted,
    });
    let result = policy.discover_new_window(DiscoveryObservation {
        gate,
        origin: NewWindowOrigin::NewlyAppeared,
        switch_enabled,
        switch_generation,
        appeared_at_ms: 100,
        observed_at_ms: 150,
    });
    assert!(matches!(result, DiscoveryDecision::Propose { .. }));
}

// 普通模式使用 NoopHotkeyControl，只在内存中替换观察器，故障不会启动原生消息泵。
#[test]
fn disable_reports_failed_observer_shutdown() {
    let root =
        std::env::temp_dir().join(format!("awm-248-observer-shutdown-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let runtime = assemble_runtime(LaunchMode::Normal, &root, None, None).unwrap();
    let stops = Arc::new(AtomicUsize::new(0));
    let counter = stops.clone();
    runtime.set_auto_fit_authorized(true);
    runtime.bind_observer(
        Box::new(move |_, _| {
            Ok(Box::new(Handle {
                stops: counter.clone(),
                fail_shutdown: true,
            }))
        }),
        None,
    );
    assert!(runtime.set_auto_fit_dev_enabled(true));
    assert!(!runtime.set_auto_fit_dev_enabled(false));
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert!(!runtime.is_auto_fit_dev_enabled());
    assert!(runtime.inner.auto_fit.observation.lock().unwrap().is_none());
    // 幂等关闭返回成功，调用方必须保留首次退订失败。
    assert!(runtime.set_auto_fit_dev_enabled(false));
    runtime.shutdown();
    drop(runtime);
    std::fs::remove_dir_all(root).unwrap();
}
