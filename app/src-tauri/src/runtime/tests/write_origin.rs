use super::super::demo_actions::RestoreSummary;
use super::*;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(2);

#[test]
fn fit_and_each_restore_attempt_mark_the_original_identity() {
    let (runtime, rig) = demo_runtime();
    runtime.execute_demo_fit();
    {
        let mut state = rig.windows.state.lock().unwrap();
        assert_eq!(state.mark_calls, [7]);
        state.foreground = super::super::demo_actions::ForegroundRt::NoForeground;
        state.restore_results.insert(
            7,
            RestoreSummary {
                succeeded: false,
                reason_code: "readback_failed".to_owned(),
            },
        );
    }
    assert_eq!(
        runtime.execute_undo_last().unwrap().phase,
        UndoPhase::RetryRequired
    );
    rig.windows.state.lock().unwrap().restore_results.clear();
    assert_eq!(runtime.execute_retry_undo().unwrap().phase, UndoPhase::Idle);
    let state = rig.windows.state.lock().unwrap();
    assert_eq!(state.mark_calls, [7, 7, 7]);
    assert_eq!(state.restore_calls, [7, 7]);
}

#[test]
fn absent_observer_does_not_disable_fit_or_undo() {
    let (runtime, rig) = demo_runtime();
    rig.windows.state.lock().unwrap().mark_result = false;
    assert!(!runtime.is_auto_fit_dev_enabled());
    runtime.execute_demo_fit();
    assert!(runtime.undo_state_ipc().unwrap().can_undo);
    assert_eq!(runtime.execute_undo_last().unwrap().history_depth, 0);
    let state = rig.windows.state.lock().unwrap();
    assert_eq!(state.mark_calls, [7, 7]);
    assert_eq!(state.write_calls.len(), 1);
    assert_eq!(state.restore_calls, [7]);
}

#[test]
fn rejected_fit_does_not_mark_or_write() {
    let (runtime, rig) = demo_runtime();
    rig.windows.state.lock().unwrap().privacy_unverifiable = true;
    runtime.execute_demo_fit();
    let state = rig.windows.state.lock().unwrap();
    assert!(state.mark_calls.is_empty() && state.write_calls.is_empty());
}

#[test]
fn shutdown_during_fit_mark_cancels_pending_group_before_write() {
    let (runtime, rig) = demo_runtime();
    let gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().mark_gate = Some(gate.clone());
    let worker = runtime.clone();
    let fit = std::thread::spawn(move || worker.execute_demo_fit());
    let entered = gate.wait_entered(TIMEOUT);
    runtime.close_shutdown_admission();
    gate.release();
    fit.join().unwrap();
    assert!(entered);
    assert!(rig.windows.state.lock().unwrap().write_calls.is_empty());
    let state = runtime.undo_state_ipc().unwrap();
    assert_eq!(
        (state.phase, state.history_depth, state.active_item_count),
        (UndoPhase::Idle, 0, 0)
    );
}

#[test]
fn shutdown_during_undo_mark_preserves_unrestored_item() {
    let (runtime, rig) = demo_runtime();
    runtime.execute_demo_fit();
    let gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().mark_gate = Some(gate.clone());
    let worker = runtime.clone();
    let undo = std::thread::spawn(move || worker.execute_undo_last());
    let entered = gate.wait_entered(TIMEOUT);
    runtime.close_shutdown_admission();
    gate.release();
    let state = undo.join().unwrap().unwrap();
    assert!(entered);
    assert!(rig.windows.state.lock().unwrap().restore_calls.is_empty());
    assert_eq!(state.phase, UndoPhase::RetryRequired);
    assert_eq!(state.last_failure.unwrap().reason_code, "shutdown");
}
