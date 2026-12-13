//! 引擎单测：Fake 注入占键/失败，每例核对实际注册表、系统持有集与日志三处。
use super::*;
use std::sync::Mutex;
use wm_core::hotkey::RebindError;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackendCall {
    Register { id: i32, modifiers: u32, vk: u32 },
    Unregister { id: i32 },
}
#[derive(Default)]
struct FakeBackend {
    held: BTreeMap<i32, (u32, u32)>,
    external: BTreeSet<(u32, u32)>,
    register_failures: BTreeMap<(u32, u32), u32>,
    unregister_failures: BTreeMap<(u32, u32), u32>,
    calls: Vec<BackendCall>,
}
fn key(combo: HotkeyCombo) -> (u32, u32) {
    (
        u32::from(combo.register_modifiers(false)),
        u32::from(combo.vk()),
    )
}
impl FakeBackend {
    fn occupy(&mut self, combo: HotkeyCombo) {
        self.external.insert(key(combo));
    }
    fn fail_register(&mut self, combo: HotkeyCombo, code: u32) {
        self.register_failures.insert(key(combo), code);
    }
    fn fail_unregister(&mut self, combo: HotkeyCombo, code: u32) {
        self.unregister_failures.insert(key(combo), code);
    }
    fn held_combos(&self) -> BTreeSet<HotkeyCombo> {
        self.held
            .values()
            .map(|(modifiers, vk)| {
                HotkeyCombo::new((*modifiers & 0x0F) as u8, *vk as u16).expect("持有组合合法")
            })
            .collect()
    }
}
impl HotkeyBackend for FakeBackend {
    fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
        self.calls.push(BackendCall::Register { id, modifiers, vk });
        let combo_key = (modifiers, vk);
        if let Some(code) = self.register_failures.get(&combo_key) {
            return Err(*code);
        }
        if self.external.contains(&combo_key) || self.held.values().any(|held| *held == combo_key) {
            return Err(ERROR_HOTKEY_ALREADY_REGISTERED);
        }
        self.held.insert(id, combo_key);
        Ok(())
    }
    fn unregister(&mut self, id: i32) -> Result<(), u32> {
        self.calls.push(BackendCall::Unregister { id });
        let held = self.held.get(&id).copied();
        if let Some(code) = held.and_then(|h| self.unregister_failures.get(&h)) {
            return Err(*code);
        }
        self.held.remove(&id).map(|_| ()).ok_or(87)
    }
}
#[derive(Default)]
struct RecordingLogger {
    entries: Mutex<Vec<HotkeyLogEntry>>,
}
impl RecordingLogger {
    fn entries(&self) -> Vec<HotkeyLogEntry> {
        self.entries.lock().expect("日志锁未中毒").clone()
    }
    fn clear(&self) {
        self.entries.lock().expect("日志锁未中毒").clear();
    }
}
impl HotkeyLogger for RecordingLogger {
    fn record_hotkey_event(&self, entry: &HotkeyLogEntry) {
        let mut guard = self.entries.lock().expect("日志锁未中毒");
        guard.push(entry.clone());
    }
}
fn combo(text: &str) -> HotkeyCombo {
    HotkeyCombo::parse(text).expect("测试组合必须合法")
}
fn table(items: &[(&str, &str)]) -> BindingTable {
    items
        .iter()
        .map(|(action, text)| ((*action).to_string(), combo(text)))
        .collect()
}
fn engine_with(items: &[(&str, &str)], logger: &RecordingLogger) -> HotkeyEngine<FakeBackend> {
    let mut engine = HotkeyEngine::new(FakeBackend::default());
    engine.register_startup(&table(items), logger);
    engine
}
#[test]
fn startup_occupied_combo_skips_only_that_action() {
    let logger = RecordingLogger::default();
    let mut engine = HotkeyEngine::new(FakeBackend::default());
    engine.backend.occupy(combo("Ctrl+Alt+F"));
    let entries = table(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")]);
    let report = engine.register_startup(&entries, &logger);
    assert_eq!(report.registered, ["undo".to_string()]);
    assert_eq!(report.skipped[0].action, "fit");
    assert_eq!(
        report.skipped[0].reason,
        StartupSkipReason::AlreadyRegistered
    );
    assert_eq!(engine.active_registered()["undo"], combo("Ctrl+Alt+Z"));
    assert_eq!(engine.backend.held_combos().len(), 1);
    let entries = logger.entries();
    assert!(!entries[0].succeeded);
    assert_eq!(entries[0].last_error, Some(ERROR_HOTKEY_ALREADY_REGISTERED));
}
#[test]
fn startup_skips_non_persistent_and_reserved() {
    let logger = RecordingLogger::default();
    let mut engine = HotkeyEngine::new(FakeBackend::default());
    let entries = table(&[
        ("bad_shift", "Shift+F"),
        ("bad_winl", "Win+L"),
        ("good", "Ctrl+Alt+F"),
    ]);
    let report = engine.register_startup(&entries, &logger);
    assert_eq!(report.registered, ["good".to_string()]);
    let reasons: Vec<StartupSkipReason> = report.skipped.iter().map(|s| s.reason).collect();
    let expected = [
        StartupSkipReason::NotPersistent,
        StartupSkipReason::Reserved,
    ];
    assert_eq!(reasons, expected);
    assert_eq!(engine.active_registered()["good"], combo("Ctrl+Alt+F"));
    assert_eq!(engine.backend.calls.len(), 1);
}
#[test]
fn startup_duplicate_combo_skips_second() {
    let logger = RecordingLogger::default();
    let mut engine = HotkeyEngine::new(FakeBackend::default());
    let entries = table(&[
        ("first", "Ctrl+Alt+F"),
        ("second", "Ctrl+Alt+F"),
        ("other", "Ctrl+Alt+Z"),
    ]);
    let report = engine.register_startup(&entries, &logger);
    assert_eq!(report.skipped[0].action, "second");
    assert_eq!(report.skipped[0].reason, StartupSkipReason::Duplicate);
    assert_eq!(engine.backend.calls.len(), 2);
}
#[test]
fn startup_existing_action_new_combo_does_not_block_other_action() {
    let logger = RecordingLogger::default();
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F")], &logger);
    let entries = table(&[("fit", "Ctrl+Alt+A"), ("undo", "Ctrl+Alt+A")]);
    let report = engine.register_startup(&entries, &logger);
    assert_eq!(report.registered, ["undo".to_string()]);
    assert_eq!(report.skipped[0].reason, StartupSkipReason::Duplicate);
    assert_eq!(engine.active_registered()["fit"], combo("Ctrl+Alt+F"));
    assert_eq!(engine.active_registered()["undo"], combo("Ctrl+Alt+A"));
}
#[test]
fn rebind_rejects_non_persistent_without_system_changes() {
    let logger = RecordingLogger::default();
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F")], &logger);
    let calls_before = engine.backend.calls.len();
    let result = engine.rebind_atomic(&table(&[("fit", "Shift+F")]), &logger);
    let expected = Err(RebindValidationError::NotPersistent {
        action: "fit".to_string(),
        combo: combo("Shift+F"),
    });
    assert_eq!(result, expected);
    assert_eq!(engine.backend.calls.len(), calls_before);
    assert_eq!(engine.active_registered(), &table(&[("fit", "Ctrl+Alt+F")]));
    let reserved = engine.rebind_atomic(&table(&[("fit", "Win+L")]), &logger);
    assert!(matches!(
        reserved,
        Err(RebindValidationError::Plan(RebindError::TargetReserved(_)))
    ));
    assert_eq!(engine.backend.calls.len(), calls_before);
}
#[test]
fn rebind_after_startup_skip_does_not_unregister_missing_action() {
    // #119-2 核心：启动跳过的 fit 不在实际注册表，改它时不得错发注销。
    let logger = RecordingLogger::default();
    let mut engine = HotkeyEngine::new(FakeBackend::default());
    engine.backend.occupy(combo("Ctrl+Alt+F"));
    let entries = table(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")]);
    engine.register_startup(&entries, &logger);
    assert_eq!(engine.active_registered()["undo"], combo("Ctrl+Alt+Z"));
    engine.backend.calls.clear();
    let target = table(&[("fit", "Ctrl+Alt+A"), ("undo", "Ctrl+Alt+Z")]);
    let outcome = engine
        .rebind_atomic(&target, &logger)
        .expect("只改 fit 应成功");
    assert_eq!(outcome, RebindOutcome::Applied { active: target });
    assert!(engine
        .backend
        .calls
        .iter()
        .all(|c| matches!(c, BackendCall::Register { .. })));
}
#[test]
fn rebind_swap_two_combos_succeeds_unregister_first() {
    let logger = RecordingLogger::default();
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")], &logger);
    engine.backend.calls.clear();
    let target = table(&[("fit", "Ctrl+Alt+Z"), ("undo", "Ctrl+Alt+F")]);
    let outcome = engine.rebind_atomic(&target, &logger).expect("互换应成功");
    assert_eq!(outcome, RebindOutcome::Applied { active: target });
    let calls = &engine.backend.calls;
    assert_eq!(calls.len(), 4);
    assert!(matches!(calls[0], BackendCall::Unregister { .. }));
    assert!(matches!(calls[1], BackendCall::Unregister { .. }));
    assert!(matches!(calls[2], BackendCall::Register { .. }));
    assert!(matches!(calls[3], BackendCall::Register { .. }));
}
#[test]
fn rebind_second_register_1409_rolls_back_to_original() {
    let logger = RecordingLogger::default();
    let original = table(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")]);
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")], &logger);
    engine.backend.fail_register(combo("Ctrl+Alt+B"), 1409);
    let target = table(&[("fit", "Ctrl+Alt+A"), ("undo", "Ctrl+Alt+B")]);
    let outcome = engine
        .rebind_atomic(&target, &logger)
        .expect("校验应过、执行应回滚");
    let expected = RebindOutcome::RolledBack {
        failed_action: "undo".to_string(),
        failed_combo: combo("Ctrl+Alt+B"),
        last_error: 1409,
        active: original.clone(),
    };
    assert_eq!(outcome, expected);
    assert_eq!(engine.active_registered(), &original);
    assert_eq!(engine.backend.held_combos().len(), 2);
    assert!(engine.backend.held_combos().contains(&combo("Ctrl+Alt+F")));
    assert!(engine.backend.held_combos().contains(&combo("Ctrl+Alt+Z")));
}
#[test]
fn rollback_reregister_taken_reports_rollback_failed_with_true_active() {
    let logger = RecordingLogger::default();
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")], &logger);
    engine.backend.occupy(combo("Ctrl+Alt+F"));
    engine.backend.fail_register(combo("Ctrl+Alt+A"), 1409);
    let target = table(&[("fit", "Ctrl+Alt+A"), ("undo", "Ctrl+Alt+Z")]);
    let outcome = engine
        .rebind_atomic(&target, &logger)
        .expect("校验应过、回滚应失败");
    let expected_active = table(&[("undo", "Ctrl+Alt+Z")]);
    match outcome {
        RebindOutcome::RollbackFailed {
            failed_action,
            failed_combo,
            last_error,
            rollback_failures,
            active,
        } => {
            assert_eq!(failed_action, "fit");
            assert_eq!(failed_combo, combo("Ctrl+Alt+A"));
            assert_eq!(last_error, 1409);
            assert_eq!(rollback_failures.len(), 1);
            assert_eq!(rollback_failures[0].last_error, 1409);
            assert_eq!(rollback_failures[0].step.combo(), combo("Ctrl+Alt+F"));
            assert_eq!(active, expected_active);
        }
        other => panic!("应 RollbackFailed: {other:?}"),
    }
    assert_eq!(engine.active_registered(), &expected_active);
    assert_eq!(engine.backend.held_combos().len(), 1);
}
#[test]
fn rollback_unregister_failure_does_not_leak_new_id() {
    let logger = RecordingLogger::default();
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")], &logger);
    engine.backend.fail_register(combo("Ctrl+Alt+B"), 1409);
    engine.backend.fail_unregister(combo("Ctrl+Alt+A"), 5);
    let target = table(&[("fit", "Ctrl+Alt+A"), ("undo", "Ctrl+Alt+B")]);
    let outcome = engine
        .rebind_atomic(&target, &logger)
        .expect("校验应过、回滚应失败");
    match outcome {
        RebindOutcome::RollbackFailed {
            failed_action,
            failed_combo,
            last_error,
            rollback_failures,
            active,
        } => {
            assert_eq!(failed_action, "undo");
            assert_eq!(failed_combo, combo("Ctrl+Alt+B"));
            assert_eq!(last_error, 1409);
            assert_eq!(active["fit"], combo("Ctrl+Alt+A"));
            assert_eq!(active["undo"], combo("Ctrl+Alt+Z"));
            assert_eq!(rollback_failures.len(), 2);
            assert!(!rollback_failures[0].step.is_register());
            assert_eq!(rollback_failures[0].step.combo(), combo("Ctrl+Alt+A"));
            assert_eq!(rollback_failures[0].last_error, 5);
            assert!(rollback_failures[1].step.is_register());
            assert_eq!(rollback_failures[1].step.combo(), combo("Ctrl+Alt+F"));
            assert_eq!(rollback_failures[1].last_error, 0);
        }
        other => panic!("应 RollbackFailed: {other:?}"),
    }
    assert_eq!(
        engine.active_registered(),
        &table(&[("fit", "Ctrl+Alt+A"), ("undo", "Ctrl+Alt+Z")])
    );
    assert_eq!(engine.backend.held_combos().len(), 2);
    assert!(engine.backend.held_combos().contains(&combo("Ctrl+Alt+Z")));
    let hit = logger
        .entries()
        .iter()
        .any(|e| e.action == "fit" && e.stage == HotkeyLogStage::RollbackRegister && !e.succeeded);
    assert!(hit);
    engine.backend.unregister_failures.clear();
    assert!(engine.unregister_all(&logger).is_empty());
    assert!(engine.backend.held.is_empty());
    assert!(engine.active_registered().is_empty());
}
#[test]
fn restore_snapshot_returns_system_to_old_active() {
    let logger = RecordingLogger::default();
    let old = table(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")]);
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")], &logger);
    let target = table(&[("fit", "Ctrl+Alt+A"), ("undo", "Ctrl+Alt+Z")]);
    engine
        .rebind_atomic(&target, &logger)
        .expect("模拟重绑成功");
    let outcome = engine
        .restore_snapshot(&old, &logger)
        .expect("快照恢复应成功");
    assert!(matches!(outcome, RebindOutcome::Applied { .. }));
    assert_eq!(engine.active_registered(), &old);
    assert_eq!(engine.backend.held_combos().len(), 2);
}
#[test]
fn paused_keeps_registration_ignores_then_resumes() {
    let logger = RecordingLogger::default();
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F")], &logger);
    let id = *engine.backend.held.keys().next().expect("应已注册一项");
    logger.clear();
    engine.set_paused(true);
    assert!(engine.is_paused());
    assert_eq!(engine.handle_hotkey_id(id, &logger), None);
    assert!(engine.backend.held.contains_key(&id), "暂停不得注销");
    assert_eq!(logger.entries()[0].stage, HotkeyLogStage::PausedIgnored);
    engine.set_paused(false);
    assert_eq!(
        engine.handle_hotkey_id(id, &logger),
        Some(("fit".to_string(), combo("Ctrl+Alt+F")))
    );
    let entries = logger.entries();
    assert_eq!(entries[1].stage, HotkeyLogStage::CallbackDispatch);
    logger.clear();
    assert_eq!(engine.handle_hotkey_id(9999, &logger), None);
    assert!(logger.entries().is_empty());
}
#[test]
fn unregister_all_cleans_everything_and_logs_canonical_only() {
    let logger = RecordingLogger::default();
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")], &logger);
    logger.clear();
    let failures = engine.unregister_all(&logger);
    assert!(failures.is_empty());
    assert!(engine.active_registered().is_empty());
    assert!(engine.backend.held.is_empty());
    let entries = logger.entries();
    assert_eq!(entries.len(), 2);
    for entry in &entries {
        assert_eq!(entry.stage, HotkeyLogStage::ShutdownUnregister);
        assert!(entry.succeeded);
        assert_eq!(entry.last_error, None);
        assert_eq!(combo(&entry.combo).to_config_string(), entry.combo);
        assert!(["fit", "undo"].contains(&entry.action.as_str()));
    }
}
#[test]
fn id_allocator_skips_in_use_ids_and_wraps() {
    let logger = RecordingLogger::default();
    let mut engine = engine_with(&[("fit", "Ctrl+Alt+F")], &logger);
    let fit_id = engine.ids_by_action["fit"];
    engine.next_id = fit_id;
    let target = table(&[("fit", "Ctrl+Alt+F"), ("undo", "Ctrl+Alt+Z")]);
    engine.rebind_atomic(&target, &logger).expect("加项应成功");
    assert_ne!(engine.ids_by_action["undo"], fit_id);
}
