//! Fake 热键控制：经 83a 真实引擎执行計劃與回滾，平台按 vk 注入 1409。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use wm_core::hotkey::BindingTable;
use wm_win::hotkey::{
    HotkeyBackend, HotkeyEngine, HotkeyLogEntry, HotkeyLogger, RebindOutcome, StartupHotkeyReport,
};

use super::super::hotkeys::{
    HotkeyControl, HotkeyControlError, RebindOutcomeRt, SkippedHotkeyRt, StartupReportRt,
};

struct NoopHotkeyLogger;
impl HotkeyLogger for NoopHotkeyLogger {
    fn record_hotkey_event(&self, _entry: &HotkeyLogEntry) {}
}

/// Fake 平台热键状态：按 vk 注入 1409，并统计真实调用次数。
#[derive(Default)]
pub(crate) struct FakePlatState {
    pub fail_vks: BTreeSet<u32>,
    pub register_calls: usize,
    pub unregister_calls: usize,
    pub active: BTreeMap<i32, (u32, u32)>,
}

struct FakeHotkeyPlatform {
    state: Arc<Mutex<FakePlatState>>,
}

impl HotkeyBackend for FakeHotkeyPlatform {
    fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
        let mut state = self.state.lock().unwrap();
        state.register_calls += 1;
        if state.fail_vks.contains(&vk) || state.active.values().any(|v| *v == (modifiers, vk)) {
            return Err(1409);
        }
        state.active.insert(id, (modifiers, vk));
        Ok(())
    }
    fn unregister(&mut self, id: i32) -> Result<(), u32> {
        let mut state = self.state.lock().unwrap();
        state.unregister_calls += 1;
        state.active.remove(&id).map(|_| ()).ok_or(87)
    }
}

/// 经 83a 真实引擎的热键控制替身：计划与回滚逻辑与生产同源。
pub(crate) struct FakeHotkeyControl {
    engine: Mutex<Option<HotkeyEngine<FakeHotkeyPlatform>>>,
    pub state: Arc<Mutex<FakePlatState>>,
}

impl FakeHotkeyControl {
    pub fn new() -> Self {
        let state = Arc::new(Mutex::new(FakePlatState::default()));
        Self {
            engine: Mutex::new(Some(HotkeyEngine::new(FakeHotkeyPlatform {
                state: state.clone(),
            }))),
            state,
        }
    }
    /// 独占替身引擎，模拟热键消息泵暂时无法响应任何同步请求。
    pub fn while_busy<T>(&self, f: impl FnOnce() -> T) -> T {
        let _busy = self.engine.lock().unwrap();
        f()
    }
    pub fn fail_vk(&self, vk: u32) {
        self.state.lock().unwrap().fail_vks.insert(vk);
    }
    pub fn register_calls(&self) -> usize {
        self.state.lock().unwrap().register_calls
    }
    pub fn unregister_calls(&self) -> usize {
        self.state.lock().unwrap().unregister_calls
    }
}

impl HotkeyControl for FakeHotkeyControl {
    fn register_startup(
        &self,
        entries: &BindingTable,
    ) -> Result<StartupReportRt, HotkeyControlError> {
        let mut slot = self.engine.lock().unwrap();
        let engine = slot
            .as_mut()
            .ok_or(HotkeyControlError::Failed("shutdown"))?;
        Ok(convert_startup(
            engine.register_startup(entries, &NoopHotkeyLogger),
        ))
    }
    fn active_registered(&self) -> Result<BindingTable, HotkeyControlError> {
        let slot = self.engine.lock().unwrap();
        let engine = slot
            .as_ref()
            .ok_or(HotkeyControlError::Failed("shutdown"))?;
        Ok(engine.active_registered().clone())
    }
    fn rebind_atomic(&self, target: &BindingTable) -> Result<RebindOutcomeRt, HotkeyControlError> {
        let mut slot = self.engine.lock().unwrap();
        let engine = slot
            .as_mut()
            .ok_or(HotkeyControlError::Failed("shutdown"))?;
        engine
            .rebind_atomic(target, &NoopHotkeyLogger)
            .map(convert_outcome)
            .map_err(|_| HotkeyControlError::Failed("validation"))
    }
    fn restore_snapshot(
        &self,
        snapshot: &BindingTable,
    ) -> Result<RebindOutcomeRt, HotkeyControlError> {
        self.rebind_atomic(snapshot)
    }
    fn set_paused(&self, paused: bool) -> Result<(), HotkeyControlError> {
        let mut slot = self.engine.lock().unwrap();
        let engine = slot
            .as_mut()
            .ok_or(HotkeyControlError::Failed("shutdown"))?;
        engine.set_paused(paused);
        Ok(())
    }
    fn shutdown(&self) {
        if let Ok(mut slot) = self.engine.lock() {
            if let Some(mut engine) = slot.take() {
                let _ = engine.unregister_all(&NoopHotkeyLogger);
            }
        }
    }
}

fn convert_startup(report: StartupHotkeyReport) -> StartupReportRt {
    StartupReportRt {
        registered: report.registered,
        skipped: report
            .skipped
            .into_iter()
            .map(|s| {
                let (reason, last_error) = match s.reason {
                    wm_win::hotkey::StartupSkipReason::NotPersistent => ("not_persistent", None),
                    wm_win::hotkey::StartupSkipReason::Reserved => ("reserved", None),
                    wm_win::hotkey::StartupSkipReason::Duplicate => ("duplicate", None),
                    wm_win::hotkey::StartupSkipReason::AlreadyRegistered => {
                        ("already_registered", Some(1409))
                    }
                    wm_win::hotkey::StartupSkipReason::PlatformError(c) => {
                        ("platform_error", Some(c))
                    }
                    wm_win::hotkey::StartupSkipReason::NoAvailableId => ("no_available_id", None),
                };
                SkippedHotkeyRt {
                    action: s.action,
                    combo: s.combo.to_config_string(),
                    reason,
                    last_error,
                }
            })
            .collect(),
    }
}

fn convert_outcome(outcome: RebindOutcome) -> RebindOutcomeRt {
    match outcome {
        RebindOutcome::Applied { active } => RebindOutcomeRt::Applied { active },
        RebindOutcome::RolledBack {
            failed_action,
            failed_combo,
            active,
            ..
        } => RebindOutcomeRt::RolledBack {
            failed_action,
            failed_combo,
            active,
        },
        RebindOutcome::RollbackFailed {
            failed_action,
            failed_combo,
            active,
            ..
        } => RebindOutcomeRt::RollbackFailed {
            failed_action,
            failed_combo,
            active,
        },
    }
}
