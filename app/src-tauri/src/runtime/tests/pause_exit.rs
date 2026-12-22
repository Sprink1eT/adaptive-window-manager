use super::super::window_fake::RestoreGate;
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::time::{Duration, Instant};
const TIMEOUT: Duration = Duration::from_secs(2);

#[test]
fn pause_during_external_write() {
    for _ in 0..20 {
        sample(false);
    }
}
#[test]
fn exit_during_external_write() {
    for _ in 0..20 {
        sample(true);
    }
}

fn sample(exit: bool) {
    let (rt, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(rt.set_auto_fit_dev_enabled(true));
    let barrier = RestoreGate::new();
    rig.windows.state.lock().unwrap().write_gate = Some(barrier.clone());
    let pending = discover(&rt, 1).unwrap();
    let worker = rt.clone();
    let write = std::thread::spawn(move || {
        worker.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction)
    });
    assert!(barrier.wait_entered(TIMEOUT));
    let (done, cleanup) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    let control = rt.clone();
    rt.set_tray_refresh_callback(std::sync::Arc::new(|_| {}));
    let gate = crate::tray::ExitGate::for_runtime(
        rt.clone(),
        move |code| {
            assert_eq!(code, 0);
            done.send(Instant::now()).unwrap();
        },
        |_| {},
    );
    let mut write = Some(write);
    if exit {
        *rt.inner.auto_fit.worker.lock().unwrap() = write.take();
    }
    let request = std::thread::spawn(move || {
        let start = Instant::now();
        if exit {
            gate.request_exit(wm_core::tray::ExitTrigger::TrayMenu);
        } else {
            assert!(control.toggle_pause());
        }
        tx.send((start, start.elapsed())).unwrap();
    });
    let result = rx.recv_timeout(TIMEOUT);
    // 请求返回后继续保持屏障，独立验证退出回调不能抢在写入结束前触发。
    std::thread::sleep(Duration::from_millis(25));
    let premature = rig.store.closed.load(Ordering::SeqCst)
        || rt.shutdown_complete()
        || cleanup.try_recv().is_ok();
    let admitted = if exit {
        rt.shutting_down()
    } else {
        rt.auto_fit_paused()
    };
    let release = Instant::now();
    barrier.release();
    if let Some(write) = write {
        write.join().unwrap();
    }
    request.join().unwrap();
    let (start, elapsed) = result.expect("外部写窗未放行时请求必须已返回");
    assert!(admitted && !premature);
    let finished = if exit {
        let finished = cleanup.recv_timeout(TIMEOUT).unwrap();
        assert!(rig.store.closed.load(Ordering::SeqCst));
        assert!(rt.shutdown_complete() && finished >= release);
        assert!(rt.inner.auto_fit.worker.lock().unwrap().is_none());
        finished.duration_since(start).as_micros()
    } else {
        assert!(rt.auto_fit_paused());
        0
    };
    assert!(rt.undo_state_ipc().unwrap().can_undo);
    assert_eq!(
        rig.windows
            .state
            .lock()
            .unwrap()
            .write_no_restore_calls
            .len(),
        1
    );
    println!(
        "exit={exit} return_us={} release_us={} cleanup_us={finished}",
        elapsed.as_micros(),
        release.duration_since(start).as_micros()
    );
}

#[test]
fn shutdown_drain_returns_while_its_log_is_blocked() {
    use crate::runtime::logging::RuntimeLogger;
    use std::sync::{Arc, Mutex};

    struct BlockingLog {
        entered: mpsc::Sender<String>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    impl RuntimeLogger for BlockingLog {
        fn log(&self, line: &str) {
            if line.starts_with("runtime shutdown") {
                let _ = self.entered.send(line.to_owned());
                let _ = self.release.lock().unwrap().recv_timeout(TIMEOUT * 2);
            }
        }
    }

    let (entered, logging) = mpsc::channel();
    let (release, log_released) = mpsc::channel();
    let (_, rig) = build_runtime(LaunchMode::Normal, false);
    let runtime = crate::runtime::AppRuntime::new(
        LaunchMode::Normal,
        rig.store.clone(),
        rig.hotkeys,
        rig.windows,
        Arc::new(BlockingLog {
            entered,
            release: Mutex::new(log_released),
        }),
        rig.emitter,
    );
    let (done, drained) = mpsc::channel();
    runtime.request_shutdown(move || {
        let _ = done.send(());
    });
    let log_line = logging.recv_timeout(TIMEOUT);
    let result_before_releasing_log = drained.recv_timeout(TIMEOUT);
    let _ = release.send(());

    assert_eq!(log_line.as_deref(), Ok("runtime shutdown drain returned"));
    assert_eq!(result_before_releasing_log, Ok(()));
    assert!(runtime.shutdown_complete());
    assert!(rig.store.closed.load(Ordering::SeqCst));
}

#[test]
fn paused_manual_record_and_resume() {
    let (rt, rig) = build_runtime(LaunchMode::Normal, false);
    arm(&rig);
    assert!(rt.set_auto_fit_dev_enabled(true));
    let generation = rt.auto_fit_switch().1;
    assert!(rt.toggle_pause());
    if let Some(_dispatch) = rt.begin_observation(generation) {
        rt.auto_fit_on_manual_ended(
            gate(4),
            &FakeIdentity(7),
            Some(APP_KEY.into()),
            Some(rect(30, 40, 700, 500)),
            DisplayState::Normal,
            GeometrySource::ManualCompleted,
            1_000,
        );
    }
    assert_eq!(
        rig.logger
            .lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("manual_recorded"))
            .count(),
        1
    );
    assert_eq!(rig.store.get_manual_geometry(APP_KEY).unwrap().width, 700);
    assert_eq!(rig.store.manual_puts.load(Ordering::SeqCst), 1);
    assert!(discover(&rt, 2).is_none());
    assert!(rt.toggle_pause());
    assert!(discover(&rt, 3).is_none());
    // 隐藏 CREATE 在暂停期，SHOW 在恢复后。即使观察来源未换也不能追认。
    assert!(rt
        .auto_fit_discover(
            gate(6),
            NewWindowOrigin::NewlyAppeared,
            990,
            1060,
            FakeIdentity(7),
            Some(APP_KEY.into())
        )
        .is_none());
    assert!(rt
        .auto_fit_discover(
            gate(7),
            NewWindowOrigin::NewlyAppeared,
            1000,
            1060,
            FakeIdentity(7),
            Some(APP_KEY.into())
        )
        .is_none());
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    rig.windows.state.lock().unwrap().tick = 1100;
    let pending = rt
        .auto_fit_discover(
            gate(5),
            NewWindowOrigin::NewlyAppeared,
            1050,
            1060,
            FakeIdentity(7),
            Some(APP_KEY.into()),
        )
        .unwrap();
    rt.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction);
    assert_eq!(
        rig.windows.state.lock().unwrap().write_no_restore_calls,
        vec![(7, rect(30, 40, 700, 500))]
    );
    assert!(rt.set_auto_fit_dev_enabled(false));
    assert!(rt.set_auto_fit_dev_enabled(true));
    assert!(rt.begin_observation(generation).is_none());
}

#[test]
fn pause_and_resume_during_mark_allows_next_manual_record() {
    let (rt, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(rt.set_auto_fit_dev_enabled(true));
    let barrier = RestoreGate::new();
    rig.windows.state.lock().unwrap().mark_gate = Some(barrier.clone());
    let pending = discover(&rt, 1).unwrap();
    let active_mark = Arc::new(AtomicBool::new(false));
    let worker = rt.clone();
    let fake_mark = active_mark.clone();
    let fake_windows = rig.windows.clone();
    let write = std::thread::spawn(move || {
        use crate::runtime::demo_actions::WindowBackend;
        worker.auto_fit_prewrite_checked(
            pending,
            || WaitInteractionState::NoInteraction,
            |identity| {
                fake_mark.store(true, Ordering::SeqCst);
                assert!(fake_windows.mark_programmatic_identity(identity));
                Some(move |will_write| fake_mark.store(will_write, Ordering::SeqCst))
            },
        );
    });
    assert!(barrier.wait_entered(TIMEOUT));
    assert!(active_mark.load(Ordering::SeqCst));
    let (tx, rx) = mpsc::channel();
    let control = rt.clone();
    let request = std::thread::spawn(move || {
        tx.send(control.toggle_pause() && control.toggle_pause())
            .unwrap()
    });
    let returned = rx.recv_timeout(TIMEOUT);
    barrier.release();
    request.join().unwrap();
    write.join().unwrap();
    assert_eq!(returned, Ok(true));
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    let undo = rt.undo_state_ipc().unwrap();
    assert!(!undo.can_undo);
    assert_eq!((undo.history_depth, undo.active_item_count), (0, 0));
    assert!(rig.logger.contains("stale_observation_source"));
    let puts_before = rig.store.manual_puts.load(Ordering::SeqCst);
    // 替身模拟观察器。在自写保护期内，紧接的手调会被归为程序性。
    let source = if active_mark.load(Ordering::SeqCst) {
        GeometrySource::Programmatic
    } else {
        GeometrySource::ManualCompleted
    };
    rt.auto_fit_on_manual_ended(
        gate(1),
        &FakeIdentity(7),
        Some(APP_KEY.into()),
        Some(rect(30, 40, 700, 500)),
        DisplayState::Normal,
        source,
        1_000,
    );
    assert_eq!(
        rig.store.manual_puts.load(Ordering::SeqCst) - puts_before,
        1
    );
    assert_eq!(rig.store.get_manual_geometry(APP_KEY).unwrap().width, 700);
}

#[test]
fn exit_waits_for_inflight_undo_off_main_thread() {
    let (rt, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(rt.set_auto_fit_dev_enabled(true));
    rt.auto_fit_prewrite(
        discover(&rt, 1).unwrap(),
        WaitInteractionState::NoInteraction,
    );
    let barrier = RestoreGate::new();
    rig.windows.state.lock().unwrap().restore_gate = Some(barrier.clone());
    let worker = rt.clone();
    let undo = std::thread::spawn(move || worker.execute_auto_fit_undo_last());
    assert!(barrier.wait_entered(TIMEOUT));
    let (done, cleanup) = mpsc::channel();
    let gate = crate::tray::ExitGate::for_runtime(
        rt.clone(),
        move |code| done.send(code).unwrap(),
        |_| {},
    );
    let (tx, rx) = mpsc::channel();
    let request = std::thread::spawn(move || {
        gate.request_exit(wm_core::tray::ExitTrigger::TrayMenu);
        tx.send(()).unwrap();
    });
    let returned = rx.recv_timeout(TIMEOUT);
    let early = cleanup.recv_timeout(Duration::from_millis(100));
    barrier.release();
    request.join().unwrap();
    undo.join().unwrap().unwrap();
    assert!(returned.is_ok());
    assert_eq!(early, Err(mpsc::RecvTimeoutError::Timeout));
    assert_eq!(cleanup.recv_timeout(TIMEOUT), Ok(0));
    assert!(rt.shutdown_complete());
    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        vec![7]
    );
}

#[test]
fn queued_toggles_close_admission_and_commit_every_click_in_order() {
    let (rt, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(rt.set_auto_fit_dev_enabled(true));
    let generation = rt.auto_fit_switch().1;
    let pending = discover(&rt, 240).unwrap();
    let marking = RestoreGate::new();
    rig.windows.state.lock().unwrap().mark_gate = Some(marking.clone());
    let writer = rt.clone();
    let write = std::thread::spawn(move || {
        writer.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction)
    });
    assert!(marking.wait_entered(TIMEOUT));
    let (tx, rx) = mpsc::channel();
    rt.set_tray_refresh_callback(std::sync::Arc::new(move |snapshot| {
        let _ = tx.send(snapshot.auto_fit_checked);
    }));
    for _ in 0..3 {
        rt.request_auto_fit_toggle();
    }
    // 已受理关，但标记还没返回，写入尚未过最后准入；此时不能同步改开关或写窗。
    assert!(rt.is_auto_fit_dev_enabled());
    assert!(rx.try_recv().is_err());
    marking.release();
    write.join().unwrap();
    for expected in [false, true, false] {
        assert_eq!(rx.recv_timeout(TIMEOUT), Ok(Some(expected)));
    }
    assert_eq!(rt.auto_fit_switch(), (false, generation + 3));
    assert!(rt.begin_observation(generation).is_none());
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    let undo = rt.undo_state_ipc().unwrap();
    assert_eq!((undo.history_depth, undo.active_item_count), (0, 0));
    assert!(rt.auto_fit_toast_state_ipc().is_none());
    rt.shutdown();
}

#[test]
fn exit_discards_queued_enable_and_waits_for_control_worker() {
    let (rt, rig) = build_runtime(LaunchMode::Normal, false);
    let lifecycle = rt.inner.auto_fit.lifecycle.lock().unwrap();
    let (tx, rx) = mpsc::channel();
    rt.request_auto_fit_toggle();
    rt.request_shutdown(move || tx.send(()).unwrap());
    rt.request_auto_fit_toggle();
    assert!(rt.shutting_down());
    assert!(!rt.shutdown_complete());
    assert!(!rig.store.closed.load(Ordering::SeqCst));
    drop(lifecycle);
    rx.recv_timeout(TIMEOUT).unwrap();
    assert!(rt.shutdown_complete() && rig.store.closed.load(Ordering::SeqCst));
    assert!(!rig.logger.contains("dev switch enabled=true"));
    assert!(!rt.is_auto_fit_dev_enabled());
}

#[test]
fn missing_mark_blocks_auto_fit_but_keeps_undo_available() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    rig.windows.state.lock().unwrap().mark_result = false;
    runtime.auto_fit_prewrite(
        discover(&runtime, 1).unwrap(),
        WaitInteractionState::NoInteraction,
    );
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    let undo = runtime.undo_state_ipc().unwrap();
    assert_eq!((undo.history_depth, undo.active_item_count), (0, 0));

    rig.windows.state.lock().unwrap().mark_result = true;
    runtime.auto_fit_prewrite(
        discover(&runtime, 2).unwrap(),
        WaitInteractionState::NoInteraction,
    );
    rig.windows.state.lock().unwrap().mark_result = false;
    assert_eq!(runtime.execute_undo_last().unwrap().history_depth, 0);
    let state = rig.windows.state.lock().unwrap();
    assert_eq!(state.mark_calls, [7, 7, 7]);
    assert_eq!(state.restore_no_restore_calls, [7]);
}

#[test]
fn auto_undo_keeps_observer_generation_until_restore_returns() {
    let (runtime, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(runtime.set_auto_fit_dev_enabled(true));
    runtime.auto_fit_prewrite(
        discover(&runtime, 1).unwrap(),
        WaitInteractionState::NoInteraction,
    );
    let gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().restore_gate = Some(gate.clone());
    let worker = runtime.clone();
    let undo = std::thread::spawn(move || worker.execute_undo_last());
    let entered = gate.wait_entered(TIMEOUT);
    let protected = matches!(
        runtime.inner.auto_fit.lifecycle.try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    );
    gate.release();
    undo.join().unwrap().unwrap();
    assert!(entered && protected);
    assert!(runtime.set_auto_fit_dev_enabled(false));
}

#[test]
fn failed_mark_does_not_let_undo_overlap_overwrite_manual_geometry() {
    let (rt, rig) = build_runtime(LaunchMode::Normal, false);
    arm(&rig);
    rig.windows
        .state
        .lock()
        .unwrap()
        .by_identity
        .insert(8, FakeSnapshot::new(8, "app.exe", rect(0, 0, 300, 200)));
    assert!(rt.set_auto_fit_dev_enabled(true));
    rt.execute_demo_fit();
    let mut state = rig.windows.state.lock().unwrap();
    state.tick = 5_000;
    state.mark_result = false;
    drop(state);
    assert_eq!(rt.execute_undo_last().unwrap().history_depth, 0);
    let record = |id, width| {
        let _dispatch = rt.begin_observation(rt.auto_fit_switch().1).unwrap();
        let verified = rt.auto_fit_on_manual_ended(
            gate(id),
            &FakeIdentity(id),
            Some(APP_KEY.into()),
            Some(rect(30, 40, width, 500)),
            DisplayState::Normal,
            GeometrySource::ManualCompleted,
            4_999,
        );
        assert_eq!(verified.is_some(), id != 7 || width == 900);
    };
    rig.windows.state.lock().unwrap().tick = 12_000;
    record(7, 700);
    assert!(rig.store.get_manual_geometry(APP_KEY).is_none());
    record(8, 800);
    assert_eq!(rig.store.get_manual_geometry(APP_KEY).unwrap().width, 800);
    assert!(rt.set_auto_fit_dev_enabled(false));
    assert!(rt.set_auto_fit_dev_enabled(true));
    record(7, 900);
    assert_eq!(rig.store.get_manual_geometry(APP_KEY).unwrap().width, 900);
}

#[test]
fn long_auto_fit_does_not_let_delayed_manual_end_replace_the_seed() {
    for finished in [2_200, 6_000] {
        let (rt, rig) = build_runtime(LaunchMode::Normal, false);
        seed_record(&*rig.store, "mon_main");
        arm(&rig);
        assert!(rt.set_auto_fit_dev_enabled(true));
        let pending = discover(&rt, 1).unwrap();
        let barrier = RestoreGate::new();
        rig.windows.state.lock().unwrap().write_gate = Some(barrier.clone());
        let worker = rt.clone();
        let write = std::thread::spawn(move || {
            worker.auto_fit_prewrite(pending, WaitInteractionState::NoInteraction)
        });
        let entered = barrier.wait_entered(TIMEOUT);
        rig.windows.state.lock().unwrap().tick = finished;
        barrier.release();
        write.join().unwrap();
        assert!(entered);
        rig.windows.state.lock().unwrap().tick = 12_000;
        let _dispatch = rt.begin_observation(rt.auto_fit_switch().1).unwrap();
        for (start, expected_width) in [
            (finished, 800),
            (finished + 1_200, 800),
            (finished + 1_201, 700),
        ] {
            let verified = rt.auto_fit_on_manual_ended(
                gate(1),
                &FakeIdentity(7),
                Some(APP_KEY.into()),
                Some(rect(30, 40, 700, 500)),
                DisplayState::Normal,
                GeometrySource::ManualCompleted,
                start,
            );
            assert_eq!(verified.is_some(), start > finished + 1_200);
            assert_eq!(
                rig.store.get_manual_geometry(APP_KEY).unwrap().width,
                expected_width
            );
        }
    }
}

#[test]
fn placement_context_changed_during_mark_cancels_without_undo_or_write() {
    use crate::runtime::auto_fit::prewrite::PlacementCheck;
    let (rt, rig) = build_runtime(LaunchMode::Normal, false);
    seed_record(&*rig.store, "mon_main");
    arm(&rig);
    assert!(rt.set_auto_fit_dev_enabled(true));
    let pending = discover(&rt, 1).unwrap();
    let changed = std::cell::Cell::new(false);
    let committed = std::cell::Cell::new(None);
    rt.auto_fit_prewrite_inner(
        pending,
        || WaitInteractionState::NoInteraction,
        |_| {
            changed.set(true);
            Some(|will_write| committed.set(Some(will_write)))
        },
        Some(PlacementCheck {
            started_ms: 0,
            deadline_ms: u64::MAX,
            verify: &|_| !changed.get(),
            readback_clear: &|_| true,
        }),
    );
    assert_eq!(committed.get(), Some(false));
    assert!(rig
        .windows
        .state
        .lock()
        .unwrap()
        .write_no_restore_calls
        .is_empty());
    let undo = rt.undo_state_ipc().unwrap();
    assert_eq!((undo.history_depth, undo.active_item_count), (0, 0));
    assert!(rig.logger.contains("placement_context_changed"));
}
