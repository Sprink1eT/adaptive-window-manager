//! 整表重绑的执行终态场景（T-06~T-09）：互换、回滚、落盘失败与回滚再失败。

use super::super::hotkeys::HotkeyControl;
use super::*;

use crate::ipc::error::IpcError;
use crate::ipc::types::{HotkeyAction as IpcAction, HotkeyApplyOutcome};

use super::hotkey_cases::{active_names, b, chord_of, req, saved};

#[test]
fn shutdown_rejects_hotkey_reads_and_writes_before_resources_close() {
    let (runtime, rig) = demo_runtime();
    let saved = rig.store.get_hotkey_bindings().unwrap();
    let registrations = rig.hotkeys.register_calls();
    runtime.close_shutdown_admission();
    let busy = IpcError::busy("shutting_down");
    assert_eq!(runtime.list_hotkey_bindings_ipc().unwrap_err(), busy);
    let change = req(vec![b(IpcAction::Fit, Some("Ctrl+Alt+G"))]);
    assert_eq!(runtime.set_hotkey_bindings_ipc(&change).unwrap_err(), busy);
    assert_eq!(runtime.register_startup_hotkeys().unwrap_err(), busy);
    assert_eq!(rig.hotkeys.register_calls(), registrations);
    assert_eq!(rig.store.get_hotkey_bindings().unwrap(), saved);
}

#[test]
fn shutdown_waits_for_hotkeys_already_registered_but_not_saved() {
    use std::sync::mpsc;
    use std::time::Duration;

    let (runtime, rig) = demo_runtime();
    let (saving, release) = super::auto_fit_legacy_key::gate_store(&rig.store.put_gate, "hotkeys");
    let writer = runtime.clone();
    let pending = std::thread::spawn(move || {
        writer.set_hotkey_bindings_ipc(&req(vec![b(IpcAction::Fit, Some("Ctrl+Alt+G"))]))
    });
    let timeout = Duration::from_secs(5);
    saving.recv_timeout(timeout).unwrap();
    let (done, completion) = mpsc::channel();
    runtime.request_shutdown(move || done.send(()).unwrap());
    let still_open = rig.hotkeys.active_registered().is_ok()
        && !rig.store.closed.load(std::sync::atomic::Ordering::SeqCst);
    release.send(()).unwrap();
    let result = pending.join().unwrap().unwrap();
    completion.recv_timeout(timeout).unwrap();
    assert!(still_open);
    assert_eq!(result.outcome, HotkeyApplyOutcome::Applied);
    assert_eq!(
        chord_of(&result.bindings, IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+G")
    );
    assert!(rig.hotkeys.active_registered().is_err());
    assert!(rig.store.closed.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn set_hotkey_swap_applied() {
    let (runtime, rig) = demo_runtime();
    let response = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+Z")),
            b(IpcAction::Undo, Some("Ctrl+Alt+F")),
        ]))
        .unwrap();
    assert_eq!(response.outcome, HotkeyApplyOutcome::Applied);
    assert!(response.failed_action.is_none() && response.failed_chord.is_none());
    let active = rig.hotkeys.active_registered().unwrap();
    assert_eq!(
        active.get("fit").map(|c| c.to_config_string()),
        Some("Ctrl+Alt+Z".to_owned())
    );
    assert_eq!(
        active.get("undo").map(|c| c.to_config_string()),
        Some("Ctrl+Alt+F".to_owned())
    );
    let bindings = saved(&runtime);
    assert_eq!(
        chord_of(&bindings, IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+Z")
    );
    assert_eq!(
        chord_of(&bindings, IpcAction::Undo).as_deref(),
        Some("Ctrl+Alt+F")
    );
}

#[test]
fn set_hotkey_after_startup_skip_sends_no_spurious_unregister() {
    let (runtime, rig) = build_runtime(LaunchMode::AcceptanceDemo, false);
    rig.hotkeys.fail_vk(vk_of("F"));
    runtime.start().unwrap();
    assert_eq!(active_names(&rig), ["undo"]);
    let unregisters = rig.hotkeys.unregister_calls();
    let response = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+G")),
            b(IpcAction::Undo, Some("Ctrl+Alt+Z")),
        ]))
        .unwrap();
    assert_eq!(response.outcome, HotkeyApplyOutcome::Applied);
    assert_eq!(
        rig.hotkeys.unregister_calls(),
        unregisters,
        "current 必须取实际注册集：fit 未注册不得错发注销"
    );
    assert_eq!(active_names(&rig), ["fit", "undo"]);
}

#[test]
fn set_hotkey_register_failure_rolls_back() {
    let (runtime, rig) = demo_runtime();
    rig.hotkeys.fail_vk(vk_of("G"));
    let response = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+G")),
            b(IpcAction::Undo, Some("Ctrl+Alt+Z")),
        ]))
        .unwrap();
    assert_eq!(response.outcome, HotkeyApplyOutcome::RolledBack);
    assert_eq!(response.failed_action, Some(IpcAction::Fit));
    assert_eq!(response.failed_chord.as_deref(), Some("Ctrl+Alt+G"));
    assert_eq!(
        chord_of(&response.bindings, IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F")
    );
    assert_eq!(
        chord_of(&saved(&runtime), IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F"),
        "不写库"
    );
    let active = rig.hotkeys.active_registered().unwrap();
    assert_eq!(
        active.get("fit").map(|c| c.to_config_string()),
        Some("Ctrl+Alt+F".to_owned())
    );
}

#[test]
fn set_hotkey_persist_failure_rolls_back_system() {
    let (runtime, rig) = demo_runtime();
    rig.store
        .fail_bindings
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let error = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+G")),
            b(IpcAction::Undo, Some("Ctrl+Alt+Z")),
        ]))
        .unwrap_err();
    assert_eq!(error, IpcError::internal());
    rig.store
        .fail_bindings
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let active = rig.hotkeys.active_registered().unwrap();
    assert_eq!(
        active.get("fit").map(|c| c.to_config_string()),
        Some("Ctrl+Alt+F".to_owned()),
        "落盘失败必须把系统热键滚回旧快照，绝不静默分叉"
    );
    assert_eq!(
        chord_of(&saved(&runtime), IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F")
    );
    assert!(rig
        .logger
        .contains("hotkey persist failed after system apply"));
    assert!(rig.logger.contains("rolled back after persist failure"));
}

#[test]
fn set_hotkey_rollback_failure_reported_honestly() {
    let (runtime, rig) = demo_runtime();
    rig.hotkeys.fail_vk(vk_of("G"));
    rig.hotkeys.fail_vk(vk_of("F"));
    let response = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+G")),
            b(IpcAction::Undo, Some("Ctrl+Alt+H")),
        ]))
        .unwrap();
    assert_eq!(response.outcome, HotkeyApplyOutcome::RollbackFailed);
    assert_eq!(response.failed_action, Some(IpcAction::Fit));
    assert_eq!(response.failed_chord.as_deref(), Some("Ctrl+Alt+G"));
    // 活跃项如图实：fit 已注销未恢复为 null，undo 恢复原键；非活跃项保留原保存值。
    assert_eq!(chord_of(&response.bindings, IpcAction::Fit), None);
    assert_eq!(
        chord_of(&response.bindings, IpcAction::Undo).as_deref(),
        Some("Ctrl+Alt+Z")
    );
    assert_eq!(
        chord_of(&response.bindings, IpcAction::CycleStack).as_deref(),
        Some("Ctrl+Alt+.")
    );
    assert_eq!(
        chord_of(&saved(&runtime), IpcAction::Fit).as_deref(),
        Some("Ctrl+Alt+F"),
        "不写库"
    );
    assert_eq!(active_names(&rig), ["undo"]);
    assert!(rig.logger.contains("hotkey rollback failed action=fit"));
}

#[test]
fn persist_failure_secondary_rollback_failure_logs_failed_action_and_count() {
    let (runtime, rig) = demo_runtime();
    rig.store
        .fail_bindings
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // 换键后系统新注册 Ctrl+Alt+G 成功，随后落盘失败触发回滚到原 Ctrl+Alt+F；
    // 让原 F 与 G 同时在回滚时失效，触发二次 RollbackFailed 并验证匿名明细日志。
    rig.hotkeys.fail_vk(vk_of("F"));
    let error = runtime
        .set_hotkey_bindings_ipc(&req(vec![
            b(IpcAction::Fit, Some("Ctrl+Alt+G")),
            b(IpcAction::Undo, Some("Ctrl+Alt+Z")),
        ]))
        .unwrap_err();
    assert_eq!(error, IpcError::internal());
    let joined = rig.logger.joined();
    assert!(
        joined.contains("outcome=rolled_back") || joined.contains("outcome=rollback_failed"),
        "二次回滚失败必须记录细化结果: {joined}"
    );
    assert!(
        joined.contains("failed_action=fit") && joined.contains("failed_chord=Ctrl+Alt+F"),
        "二次回滚失败必须记录失败动作与规范弦: {joined}"
    );
}

#[test]
fn concurrent_set_hotkey_bindings_keeps_store_and_active_consistent() {
    let (runtime, rig) = demo_runtime();
    let req_a = req(vec![
        b(IpcAction::Fit, Some("Ctrl+Alt+G")),
        b(IpcAction::Undo, Some("Ctrl+Alt+Z")),
    ]);
    let req_b = req(vec![
        b(IpcAction::Fit, Some("Ctrl+Alt+H")),
        b(IpcAction::Undo, Some("Ctrl+Alt+Z")),
    ]);
    std::thread::scope(|scope| {
        let rt1 = runtime.clone();
        let rt2 = runtime.clone();
        let h1 = scope.spawn(move || rt1.set_hotkey_bindings_ipc(&req_a).unwrap());
        let h2 = scope.spawn(move || rt2.set_hotkey_bindings_ipc(&req_b).unwrap());
        assert_eq!(h1.join().unwrap().outcome, HotkeyApplyOutcome::Applied);
        assert_eq!(h2.join().unwrap().outcome, HotkeyApplyOutcome::Applied);
    });
    let saved_fit = chord_of(&saved(&runtime), IpcAction::Fit);
    let active_fit = rig
        .hotkeys
        .active_registered()
        .unwrap()
        .get("fit")
        .map(|c| c.to_config_string());
    assert_eq!(
        saved_fit, active_fit,
        "并发改键串行后数据库与系统实际注册表必须完全一致"
    );
}
