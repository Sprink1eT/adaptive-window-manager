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
        assert!(rig.logger.contains("runtime shutdown complete"));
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
