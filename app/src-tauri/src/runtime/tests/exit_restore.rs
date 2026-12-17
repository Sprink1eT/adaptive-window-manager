use std::sync::mpsc;
use std::time::Duration;

use crate::ipc::error::IpcError;
use crate::ipc::types::UndoPhase;
use crate::runtime::tests::{demo_runtime, rect, FakeSnapshot, RestoreGate};

#[test]
fn exit_finishes_admitted_restore_without_writing_next_window() {
    let (runtime, rig) = demo_runtime();
    {
        // 模拟已经存有两扇受影响窗的组，保留真实撤销队列及逐项确认。
        let first = FakeSnapshot::new(7, "fake.exe", rect(100, 100, 800, 600));
        let second = FakeSnapshot::new(8, "fake.exe", rect(100, 100, 800, 600));
        let mut undo = runtime.lock_undo();
        let token = undo.begin().unwrap();
        undo.record(&token, first.identity, first.clone()).unwrap();
        undo.record(&token, second.identity, second.clone())
            .unwrap();
        undo.history
            .commit(&token, &[first.identity, second.identity])
            .unwrap();
        undo.group_modes.push_back(true);
        undo.group_ids.push_back(1);
        undo.next_group_seq = 1;
    }
    let gate = RestoreGate::new();
    rig.windows.state.lock().unwrap().restore_gate = Some(gate.clone());
    let restorer = runtime.clone();
    let (restored, restore_result) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = restored.send(restorer.execute_undo_last());
    });
    let timeout = Duration::from_secs(2);
    let entered = gate.wait_entered(timeout);
    let (done, completion) = mpsc::channel();
    runtime.request_shutdown(move || {
        let _ = done.send(());
    });
    let completed_early = runtime.shutdown_complete();
    gate.release();

    assert!(entered);
    assert!(!completed_early);
    let state = restore_result.recv_timeout(timeout).unwrap().unwrap();
    completion.recv_timeout(timeout).unwrap();
    assert_eq!(
        rig.windows.state.lock().unwrap().restore_no_restore_calls,
        [7]
    );
    assert_eq!(state.phase, UndoPhase::RetryRequired);
    assert_eq!(state.failed_count, 1);
    let failure = state.last_failure.as_ref().unwrap();
    assert_eq!(failure.window_id, "w_2");
    assert_eq!(failure.reason_code, "shutdown");
    assert!(rig
        .logger
        .contains("undo restore window=w_2 outcome=not_restored reason=shutdown"));

    let after_cleanup = runtime.undo_state_ipc().unwrap();
    assert_eq!(after_cleanup, state);
    let before_commands = rig.emitter.phases();
    let retry = runtime.execute_retry_undo();
    let abandon = runtime.execute_abandon_undo();
    assert_eq!(retry, Err(IpcError::internal()));
    assert_eq!(abandon, Err(IpcError::internal()));
    assert_eq!(runtime.undo_state_ipc().unwrap(), after_cleanup);
    assert_eq!(rig.emitter.phases(), before_commands);
    let windows = rig.windows.state.lock().unwrap();
    assert!(windows.restore_calls.is_empty());
    assert_eq!(windows.restore_no_restore_calls, [7]);
}
