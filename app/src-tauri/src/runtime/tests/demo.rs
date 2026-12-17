//! 显式验收演示动作场景（T-11~T-16、T-18/T-19 的 83c 部分），全走 Fake 窗口后端。

use super::super::demo_actions::{ForegroundRt, RestoreSummary, WriteSummary};
use super::super::logging::emit_undo_state_validated;
use super::*;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::ipc::error::IpcError;
use crate::ipc::types::{UndoPhase, UndoState};

fn set_foreground(rig: &TestRig, snapshot: FakeSnapshot) {
    rig.windows.state.lock().unwrap().foreground = ForegroundRt::Captured(snapshot);
}

fn write_summary(counts: bool, kind: &str, code: &str) -> WriteSummary {
    WriteSummary {
        counts_as_affected: counts,
        outcome_kind: kind.to_owned(),
        reason_code: code.to_owned(),
        actual: Some(expected_target()),
    }
}

#[test]
fn fit_no_change_not_pushed() {
    let (runtime, rig) = demo_runtime();
    rig.windows.state.lock().unwrap().write_summary =
        write_summary(false, "unchanged", "unchanged");
    runtime.execute_demo_fit();
    let state = runtime.undo_state_ipc().unwrap();
    assert_eq!(state.history_depth, 0, "无变化不得入撤销栈");
    assert!(!state.can_undo);
    assert_eq!(rig.windows.state.lock().unwrap().write_calls.len(), 1);
    assert!(rig.logger.contains("window=w_1"));
    assert!(rig.logger.contains("outcome=unchanged"));
    assert_eq!(rig.emitter.phases().last(), Some(&UndoPhase::Idle));
}

#[test]
fn fit_restored_in_place_still_counts_affected() {
    // 最大化还原后恰在容差内：changed=true 由写入层给出，运行时必须入栈。
    let (runtime, rig) = demo_runtime();
    let mut snapshot = FakeSnapshot::new(7, "notepad.exe", expected_target());
    snapshot.show_cmd = 3;
    set_foreground(&rig, snapshot);
    rig.windows.state.lock().unwrap().write_summary = write_summary(true, "succeeded", "succeeded");
    runtime.execute_demo_fit();
    let state = runtime.undo_state_ipc().unwrap();
    assert_eq!(state.history_depth, 1);
    assert!(state.can_undo);
}

#[test]
fn fit_privacy_and_elevation_fail_closed() {
    type Setup = fn(&TestRig);
    let cases: [(&str, &str, Setup); 4] = [
        ("builtin_wechat", "skipped_privacy_app", |rig| {
            set_foreground(
                rig,
                FakeSnapshot::new(7, "WeChat.exe", rect(0, 0, 800, 600)),
            )
        }),
        ("custom_privacy_list", "skipped_privacy_app", |rig| {
            set_foreground(rig, FakeSnapshot::new(7, "myapp.exe", rect(0, 0, 800, 600)));
            rig.store
                .inner
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .set_local_only_apps(&["myapp.exe".to_owned()])
                .unwrap();
        }),
        ("privacy_unverifiable", "query_failed", |rig| {
            rig.windows.state.lock().unwrap().privacy_unverifiable = true
        }),
        ("elevation_blocked", "elevation_blocked_by_uipi", |rig| {
            rig.windows.state.lock().unwrap().elevation_blocked = Some("blocked_by_uipi".to_owned())
        }),
    ];
    for (name, needle, setup) in cases {
        let (runtime, rig) = demo_runtime();
        setup(&rig);
        runtime.execute_demo_fit();
        let state = runtime.undo_state_ipc().unwrap();
        assert_eq!(state.history_depth, 0, "{name} 不得入栈");
        assert!(
            rig.windows.state.lock().unwrap().write_calls.is_empty(),
            "{name} 不得写窗"
        );
        assert!(
            rig.logger.contains(needle),
            "{name} 日志应含 {needle}: {}",
            rig.logger.joined()
        );
    }
}

#[test]
fn fit_fail_closed_without_snapshot() {
    // PMv2 未核对通过：连前台快照都不取。
    let (runtime, rig) = demo_runtime();
    rig.windows.state.lock().unwrap().pm_v2 = false;
    runtime.execute_demo_fit();
    assert_eq!(rig.windows.state.lock().unwrap().snapshot_calls, 0);
    assert!(rig.logger.contains("reason=dpi_context"));
    // 无前台 / 自身进程 / 快照错误同样不写窗。
    for (foreground, needle) in [
        (ForegroundRt::NoForeground, "no_foreground"),
        (ForegroundRt::SelfProcess, "self_process"),
        (ForegroundRt::Error("window_gone".to_owned()), "window_gone"),
    ] {
        let (runtime, rig) = demo_runtime();
        rig.windows.state.lock().unwrap().foreground = foreground;
        runtime.execute_demo_fit();
        assert!(
            rig.windows.state.lock().unwrap().write_calls.is_empty(),
            "{needle}"
        );
        assert!(
            rig.logger.contains(needle),
            "日志应含 {needle}: {}",
            rig.logger.joined()
        );
    }
}

#[test]
fn fit_then_undo_restores_back_to_idle() {
    let (runtime, rig) = demo_runtime();
    runtime.execute_demo_fit();
    let state = runtime.undo_state_ipc().unwrap();
    assert_eq!(state.history_depth, 1);
    assert!(state.can_undo);
    assert!(rig.logger.contains("pre_visible=100,100,800,600"));
    assert!(rig.logger.contains("show_cmd=1"));
    let target = expected_target();
    assert!(rig.logger.contains(&format!(
        "target={},{},{},{}",
        target.x, target.y, target.width, target.height
    )));
    let undone = runtime.execute_undo_last().unwrap();
    assert_eq!(undone.phase, UndoPhase::Idle);
    assert_eq!(undone.history_depth, 0);
    assert!(undone.last_failure.is_none());
    assert_eq!(rig.windows.state.lock().unwrap().restore_calls, [7]);
    assert_eq!(
        rig.emitter.phases(),
        [UndoPhase::Idle, UndoPhase::Restoring, UndoPhase::Idle],
        "fit 提交、开始恢复、逐项确认都应发事件"
    );
    assert_eq!(
        runtime.execute_undo_last().unwrap_err(),
        IpcError::undo_empty()
    );
}

#[test]
fn undo_failure_retry_required_then_retry_succeeds() {
    let (runtime, rig) = demo_runtime();
    runtime.execute_demo_fit();
    rig.windows.state.lock().unwrap().restore_results.insert(
        7,
        RestoreSummary {
            succeeded: false,
            reason_code: "window_gone".to_owned(),
        },
    );
    let failed = runtime.execute_undo_last().unwrap();
    assert_eq!(failed.phase, UndoPhase::RetryRequired);
    assert_eq!(failed.failed_count, 1);
    assert!(!failed.can_undo);
    let failure = failed.last_failure.clone().expect("应保留最近失败");
    assert_eq!(failure.window_id, "w_1");
    assert_eq!(failure.reason_code, "window_gone", "保留真实匿名失败码");
    assert!(failed.validate().is_ok());
    assert_eq!(
        runtime.execute_undo_last().unwrap_err(),
        IpcError::busy("undo_in_progress")
    );
    rig.windows.state.lock().unwrap().restore_results.insert(
        7,
        RestoreSummary {
            succeeded: true,
            reason_code: "succeeded".to_owned(),
        },
    );
    let retried = runtime.execute_retry_undo().unwrap();
    assert_eq!(retried.phase, UndoPhase::Idle);
    assert!(retried.last_failure.is_none());
    assert_eq!(rig.windows.state.lock().unwrap().restore_calls, [7, 7]);
}

#[test]
fn abandon_undo_returns_ids_and_logs_each_window() {
    let (runtime, rig) = demo_runtime();
    runtime.execute_demo_fit();
    rig.windows.state.lock().unwrap().restore_results.insert(
        7,
        RestoreSummary {
            succeeded: false,
            reason_code: "identity_mismatch".to_owned(),
        },
    );
    runtime.execute_undo_last().unwrap();
    let (state, ids) = runtime.execute_abandon_undo().unwrap();
    assert_eq!(state.phase, UndoPhase::Idle);
    assert_eq!(ids, ["w_1"]);
    let joined = rig.logger.joined();
    assert!(joined.contains("undo abandon window=w_1 outcome=abandoned"));
    assert!(
        !joined
            .lines()
            .filter(|line| line.contains("undo abandon"))
            .any(|line| line.contains("succeeded")),
        "放弃绝不能记成功"
    );
    assert_eq!(
        runtime.execute_abandon_undo().unwrap_err(),
        IpcError::undo_empty()
    );
    assert_eq!(
        runtime.execute_retry_undo().unwrap_err(),
        IpcError::undo_empty()
    );
}

#[test]
fn undo_commands_busy_while_pending() {
    let (runtime, _rig) = demo_runtime();
    let token = runtime.lock_undo().begin().expect("应能开始待决组");
    assert_eq!(
        runtime.execute_undo_last().unwrap_err(),
        IpcError::busy("undo_in_progress")
    );
    assert_eq!(
        runtime.execute_retry_undo().unwrap_err(),
        IpcError::busy("undo_in_progress")
    );
    assert_eq!(
        runtime.execute_abandon_undo().unwrap_err(),
        IpcError::busy("undo_in_progress")
    );
    runtime
        .lock_undo()
        .finish_fit(&token, &FakeIdentity(0), false)
        .expect("清理待决组");
}

#[test]
fn invalid_undo_state_event_is_not_emitted() {
    let (_runtime, rig) = demo_runtime();
    let invalid = UndoState {
        can_undo: false,
        phase: UndoPhase::RetryRequired,
        history_depth: 0,
        active_item_count: 0,
        failed_count: 0,
        last_failure: None,
    };
    assert!(!emit_undo_state_validated(
        &invalid,
        &*rig.emitter,
        &*rig.logger
    ));
    assert!(
        rig.emitter.events.lock().unwrap().is_empty(),
        "违规绝不发射"
    );
    assert!(rig.logger.contains("undo event violation"));
}

#[test]
fn logs_and_events_never_contain_secrets_or_raw_ids() {
    let (runtime, rig) = demo_runtime();
    set_foreground(
        &rig,
        FakeSnapshot::new(
            424242,
            r"C:\Users\secretuser\hidden\notepad.exe",
            rect(100, 100, 800, 600),
        ),
    );
    runtime.execute_demo_fit();
    runtime.execute_undo_last().unwrap();
    let joined = rig.logger.joined();
    for needle in ["secretuser", "notepad", "424242", "C:"] {
        assert!(!joined.contains(needle), "日志泄漏 {needle}: {joined}");
    }
    assert!(
        joined.contains("window=w_1"),
        "应只有不透明 windowId: {joined}"
    );
    let events_debug = format!("{:?}", rig.emitter.events.lock().unwrap());
    for needle in ["secretuser", "notepad", "424242"] {
        assert!(!events_debug.contains(needle), "事件泄漏 {needle}");
    }
}

#[test]
fn demo_worker_executes_fit_and_undo_asynchronously() {
    let (runtime, rig) = demo_runtime();
    runtime.start_demo_worker();
    assert!(runtime.request_demo_action("fit"));
    assert!(!runtime.request_demo_action("unknown_action"));
    wait_until(|| {
        runtime
            .undo_state_ipc()
            .map(|s| s.history_depth == 1)
            .unwrap_or(false)
    });
    assert!(runtime.request_demo_action("undo"));
    wait_until(|| {
        runtime
            .undo_state_ipc()
            .map(|s| s.phase == UndoPhase::Idle && s.history_depth == 0)
            .unwrap_or(false)
    });
    assert_eq!(rig.windows.state.lock().unwrap().restore_calls, [7]);
}

#[test]
fn shutdown_unregisters_hotkeys_stops_worker_and_closes_store() {
    let (runtime, rig) = demo_runtime();
    runtime.start_demo_worker();
    runtime.shutdown();
    assert_eq!(
        rig.hotkeys.unregister_calls(),
        2,
        "退出必须注销全部已注册热键"
    );
    assert!(rig.store.closed.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!runtime.request_demo_action("fit"), "停机后不得再投递");
    runtime.shutdown();
    assert_eq!(rig.hotkeys.unregister_calls(), 2, "重复 shutdown 必须幂等");
}

#[test]
fn exit_rejects_queued_fit_and_preserves_admitted_fit() {
    let (runtime, rig) = demo_runtime();
    let gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().write_gate = Some(gate.clone());
    runtime.start_demo_worker();
    assert!(runtime.request_demo_action("fit"));
    let timeout = Duration::from_secs(2);
    let entered = gate.wait_entered(timeout);
    let queued = runtime.request_demo_action("fit");
    let (done, completion) = mpsc::channel();
    runtime.request_shutdown(move || {
        let _ = done.send(());
    });
    let completed_early = runtime.shutdown_complete();
    gate.release();

    assert!(entered && queued);
    assert!(!completed_early);
    completion.recv_timeout(timeout).unwrap();
    assert_eq!(rig.windows.state.lock().unwrap().write_calls.len(), 1);
    assert_eq!(runtime.undo_state_ipc().unwrap().history_depth, 1);
    assert!(rig.logger.contains("outcome=succeeded"));
}

#[test]
fn exit_rejects_fit_with_preflight_still_pending() {
    let (runtime, rig) = demo_runtime();
    let gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().work_area_gate = Some(gate.clone());
    runtime.start_demo_worker();
    assert!(runtime.request_demo_action("fit"));
    let timeout = Duration::from_secs(2);
    let entered = gate.wait_entered(timeout);
    let (done, completion) = mpsc::channel();
    runtime.request_shutdown(move || {
        let _ = done.send(());
    });
    gate.release();

    assert!(entered);
    completion.recv_timeout(timeout).unwrap();
    assert!(rig.windows.state.lock().unwrap().write_calls.is_empty());
    let state = runtime.undo_state_ipc().unwrap();
    assert_eq!(state.phase, UndoPhase::Idle);
    assert_eq!((state.history_depth, state.active_item_count), (0, 0));
}

#[test]
fn exit_rejects_new_undo_without_consuming_history() {
    let (runtime, rig) = demo_runtime();
    runtime.execute_demo_fit();
    runtime.shutdown();

    assert_eq!(runtime.execute_undo_last(), Err(IpcError::internal()));
    assert!(rig.windows.state.lock().unwrap().restore_calls.is_empty());
    let state = runtime.undo_state_ipc().unwrap();
    assert_eq!(state.phase, UndoPhase::Idle);
    assert_eq!(state.history_depth, 1);
}

#[test]
fn exit_closes_write_admission_and_drains_while_log_is_blocked() {
    use wm_core::tray::{ExitDecision, ExitTrigger};

    let (runtime, rig) = demo_runtime();
    let timeout = Duration::from_secs(2);
    let (entered, logging) = mpsc::channel();
    let (release, log_released) = mpsc::channel();
    let log_released = Mutex::new(log_released);
    let (exit, completion) = mpsc::channel();
    let gate = Arc::new(crate::tray::ExitGate::for_runtime(
        runtime.clone(),
        move |code| {
            let _ = exit.send(code);
        },
        move |_| {
            let _ = entered.send(());
            let _ = log_released.lock().unwrap().recv_timeout(timeout * 2);
        },
    ));
    let first_gate = gate.clone();
    let (returned, first_result) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = returned.send(first_gate.request_exit(ExitTrigger::TrayMenu));
    });
    assert_eq!(logging.recv_timeout(timeout), Ok(()));

    runtime.execute_demo_fit();
    let admitted_writes = rig.windows.state.lock().unwrap().write_calls.len();
    let shutting_down = runtime.shutting_down();
    let duplicate_gate = gate.clone();
    let (duplicate_returned, duplicate_result) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = duplicate_returned
            .send(duplicate_gate.request_exit(ExitTrigger::TrayRegistrationTimeout));
    });
    let duplicate = duplicate_result.recv_timeout(timeout);
    let completion_before_log_release = completion.recv_timeout(timeout);
    let _ = release.send(());

    assert_eq!(admitted_writes, 0);
    assert!(shutting_down);
    assert_eq!(duplicate, Ok(ExitDecision::AlreadyExiting));
    assert_eq!(completion_before_log_release, Ok(0));
    assert!(runtime.shutdown_complete());
    assert_eq!(
        first_result.recv_timeout(timeout),
        Ok(ExitDecision::BeginExit { exit_code: 0 })
    );
    drop(gate);
    assert_eq!(
        completion.recv_timeout(timeout),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert!(logging.try_recv().is_err());
}

#[test]
fn exit_budget_expires_during_a_blocked_drain_and_waits_for_confirmation() {
    use wm_core::tray::{ExitDecision, ExitTrigger};

    let (runtime, rig) = demo_runtime();
    let write_gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().write_gate = Some(write_gate.clone());
    runtime.start_demo_worker();
    assert!(runtime.request_demo_action("fit"));
    let entered_write = write_gate.wait_entered(Duration::from_secs(2));

    let (logs, recorded) = mpsc::channel();
    let (release_request_log, request_log_release) = mpsc::channel();
    let request_log_release = Mutex::new(request_log_release);
    let (release_log, log_release) = mpsc::channel();
    let log_release = Mutex::new(log_release);
    let (exit, completed) = mpsc::channel();
    let gate = crate::tray::ExitGate::for_runtime(
        runtime.clone(),
        move |code| {
            let _ = exit.send(code);
        },
        move |line| {
            let _ = logs.send((Instant::now(), line.to_owned()));
            if line.contains("outcome=unconfirmed") {
                let _ = log_release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3));
            } else {
                let _ = request_log_release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
            }
        },
    );
    let started_at = Instant::now();
    let first = gate.request_exit(ExitTrigger::TrayMenu);
    let request_log =
        recorded.recv_timeout(Duration::from_secs(2).saturating_sub(started_at.elapsed()));
    let too_early =
        recorded.recv_timeout(Duration::from_secs(3).saturating_sub(started_at.elapsed()));
    let second = gate.request_exit(ExitTrigger::TrayRegistrationTimeout);
    let timeout_log =
        recorded.recv_timeout(Duration::from_secs(7).saturating_sub(started_at.elapsed()));
    let before_write_release = completed.try_recv();
    let complete_at_timeout = runtime.shutdown_complete();
    let shutting_down_at_timeout = runtime.shutting_down();
    let snapshots_before_retry = rig.windows.state.lock().unwrap().snapshot_calls;
    runtime.execute_demo_fit();
    let snapshots_after_retry = rig.windows.state.lock().unwrap().snapshot_calls;
    write_gate.release();
    let actual_completion = completed.recv_timeout(Duration::from_secs(2));
    let _ = release_log.send(());
    let _ = release_request_log.send(());

    assert!(entered_write);
    assert_eq!(first, ExitDecision::BeginExit { exit_code: 0 });
    assert!(request_log
        .unwrap()
        .1
        .contains("exit requested via tray menu"));
    assert_eq!(too_early, Err(mpsc::RecvTimeoutError::Timeout));
    assert_eq!(second, ExitDecision::AlreadyExiting);
    let (deadline_reported_at, timeout_message) = timeout_log.unwrap();
    assert!(deadline_reported_at.duration_since(started_at) >= Duration::from_secs(5));
    assert!(timeout_message.contains("outcome=unconfirmed reason=deadline"));
    assert_eq!(before_write_release, Err(mpsc::TryRecvError::Empty));
    assert!(!complete_at_timeout);
    assert!(shutting_down_at_timeout);
    assert_eq!(snapshots_after_retry, snapshots_before_retry);
    assert_eq!(actual_completion, Ok(0));
    assert!(runtime.shutdown_complete());
    assert_eq!(rig.windows.state.lock().unwrap().write_calls.len(), 1);
    drop(gate);
    assert_eq!(
        completed.recv_timeout(Duration::from_secs(2)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert!(recorded.try_recv().is_err());
}

#[test]
fn exit_timer_start_failure_does_not_lose_the_drain_callback() {
    assert_exit_worker_start_failure("exit-deadline", "monitor_start_failed", true);
}

#[test]
fn exit_drain_start_failure_keeps_admission_closed_without_exiting() {
    assert_exit_worker_start_failure("runtime-shutdown", "drain_start_failed", false);
}

fn assert_exit_worker_start_failure(worker_name: &str, reason: &str, should_exit: bool) {
    use wm_core::tray::{ExitDecision, ExitTrigger};

    let (runtime, rig) = demo_runtime();
    let (reports, reported) = mpsc::channel();
    let (exit, exited) = mpsc::channel();
    let spawn: crate::runtime::ShutdownSpawn = match worker_name {
        "exit-deadline" => |name, task| spawn_except("exit-deadline", name, task),
        _ => |name, task| spawn_except("runtime-shutdown", name, task),
    };
    let gate = crate::tray::ExitGate::for_runtime_with_spawn(
        runtime.clone(),
        move |code| {
            let _ = exit.send(code);
        },
        move |line| {
            if line.contains("outcome=unconfirmed") {
                let _ = reports.send(line.to_owned());
            }
        },
        spawn,
    );
    assert_eq!(
        gate.request_exit(ExitTrigger::TrayInitFailed),
        ExitDecision::BeginExit { exit_code: 1 }
    );
    let status_log = reported.recv_timeout(Duration::from_secs(2));
    runtime.execute_demo_fit();
    assert!(runtime.shutting_down());
    assert_eq!(rig.windows.state.lock().unwrap().snapshot_calls, 0);
    assert!(status_log.unwrap().contains(reason));
    if should_exit {
        assert_eq!(exited.recv_timeout(Duration::from_secs(2)), Ok(1));
        assert!(runtime.shutdown_complete());
    } else {
        assert_eq!(exited.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(!runtime.shutdown_complete());
    }
}

fn spawn_except(
    failed_worker: &str,
    worker_name: &'static str,
    task: Box<dyn FnOnce() + Send>,
) -> std::io::Result<()> {
    if worker_name == failed_worker {
        return Err(std::io::Error::other("fake worker spawn failure"));
    }
    std::thread::Builder::new()
        .name(worker_name.to_owned())
        .spawn(task)?;
    Ok(())
}

fn wait_until(condition: impl Fn() -> bool) {
    for _ in 0..400 {
        if condition() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("等待异步演示动作超时");
}
