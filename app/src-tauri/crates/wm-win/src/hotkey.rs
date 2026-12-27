//! Win32 全局热键引擎：启动逐条注册、运行中原子重绑与失败回滚（任务 83a）。
//! 保存表与实际注册表分离：占键只能跳过不能当作解绑，计划 `current` 取实际注册集。
mod native;
mod runtime;
#[cfg(test)]
mod tests;
pub use runtime::{HotkeyEventCallback, HotkeyRuntimeError, Win32HotkeyRuntime};
use std::collections::{BTreeMap, BTreeSet};
use wm_core::hotkey::{
    plan_rebind, BindingTable, HotkeyCombo, RebindError, RebindPlan, RebindStep, RESERVED_COMBOS,
};
/// `RegisterHotKey` 失败且组合已被其他程序占用的 Win32 错误码。
pub const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
pub const MIN_HOTKEY_ID: i32 = 1;
pub const MAX_HOTKEY_ID: i32 = 0xBFFF;
/// 调用方注入的匿名日志接口；条目不携带窗口标题、原始 HWND、PID（规则 6）。
pub trait HotkeyLogger: Send + Sync {
    fn record_hotkey_event(&self, entry: &HotkeyLogEntry);
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyLogStage {
    StartupRegister,
    RebindUnregister,
    RebindRegister,
    RollbackUnregister,
    RollbackRegister,
    ShutdownUnregister,
    PausedIgnored,
    CallbackDispatch,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyLogEntry {
    pub action: String,
    pub combo: String,
    pub stage: HotkeyLogStage,
    pub succeeded: bool,
    pub last_error: Option<u32>,
}
/// 平台操作面；`register` 失败返回 Win32 错误码（真实实现保证调用前清零）。
pub trait HotkeyBackend {
    fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32>;
    fn unregister(&mut self, id: i32) -> Result<(), u32>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupSkipReason {
    NotPersistent,
    Reserved,
    Duplicate,
    AlreadyRegistered,
    PlatformError(u32),
    NoAvailableId,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedHotkey {
    pub action: String,
    pub combo: HotkeyCombo,
    pub reason: StartupSkipReason,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartupHotkeyReport {
    pub registered: Vec<String>,
    pub skipped: Vec<SkippedHotkey>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollbackFailure {
    pub step: RebindStep,
    pub last_error: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyUnregisterFailure {
    pub action: String,
    pub combo: HotkeyCombo,
    pub last_error: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebindOutcome {
    Applied {
        active: BindingTable,
    },
    RolledBack {
        failed_action: String,
        failed_combo: HotkeyCombo,
        last_error: u32,
        active: BindingTable,
    },
    RollbackFailed {
        failed_action: String,
        failed_combo: HotkeyCombo,
        last_error: u32,
        rollback_failures: Vec<RollbackFailure>,
        active: BindingTable,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebindValidationError {
    NotPersistent { action: String, combo: HotkeyCombo },
    Plan(RebindError),
}
impl std::fmt::Display for RebindValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotPersistent { action, combo } => write!(f, "{action} 的 {combo} 非持久化"),
            Self::Plan(error) => write!(f, "{error}"),
        }
    }
}
impl std::error::Error for RebindValidationError {}
pub struct HotkeyEngine<B: HotkeyBackend> {
    backend: B,
    active_registered: BindingTable,
    ids_by_action: BTreeMap<String, i32>,
    next_id: i32,
    paused: bool,
}
fn record(
    logger: &dyn HotkeyLogger,
    action: &str,
    combo: HotkeyCombo,
    stage: HotkeyLogStage,
    succeeded: bool,
    last_error: Option<u32>,
) {
    logger.record_hotkey_event(&HotkeyLogEntry {
        action: action.to_string(),
        combo: combo.to_config_string(),
        stage,
        succeeded,
        last_error,
    });
}
impl<B: HotkeyBackend> HotkeyEngine<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            active_registered: BTreeMap::new(),
            ids_by_action: BTreeMap::new(),
            next_id: MIN_HOTKEY_ID,
            paused: false,
        }
    }
    pub(crate) fn backend(&self) -> &B {
        &self.backend
    }
    pub fn active_registered(&self) -> &BindingTable {
        &self.active_registered
    }
    pub fn is_paused(&self) -> bool {
        self.paused
    }
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }
    fn allocate_id(&mut self) -> Option<i32> {
        const SPAN: i32 = MAX_HOTKEY_ID - MIN_HOTKEY_ID + 1;
        for _ in 0..SPAN {
            let candidate = self.next_id;
            self.next_id = MIN_HOTKEY_ID + (candidate + 1 - MIN_HOTKEY_ID).rem_euclid(SPAN);
            if !self.ids_by_action.values().any(|held| *held == candidate) {
                return Some(candidate);
            }
        }
        None
    }
    fn do_register(
        &mut self,
        action: &str,
        combo: HotkeyCombo,
        stage: HotkeyLogStage,
        logger: &dyn HotkeyLogger,
    ) -> Result<(), u32> {
        let Some(id) = self.allocate_id() else {
            record(logger, action, combo, stage, false, None);
            return Err(0);
        };
        let modifiers = u32::from(combo.register_modifiers(false));
        if let Err(code) = self.backend.register(id, modifiers, u32::from(combo.vk())) {
            record(logger, action, combo, stage, false, Some(code));
            return Err(code);
        }
        self.active_registered.insert(action.to_string(), combo);
        self.ids_by_action.insert(action.to_string(), id);
        record(logger, action, combo, stage, true, None);
        Ok(())
    }
    fn do_unregister(
        &mut self,
        action: &str,
        combo: HotkeyCombo,
        stage: HotkeyLogStage,
        logger: &dyn HotkeyLogger,
    ) -> Result<(), u32> {
        let Some(&id) = self.ids_by_action.get(action) else {
            record(logger, action, combo, stage, false, None);
            return Err(0);
        };
        if let Err(code) = self.backend.unregister(id) {
            record(logger, action, combo, stage, false, Some(code));
            return Err(code);
        }
        self.ids_by_action.remove(action);
        self.active_registered.remove(action);
        record(logger, action, combo, stage, true, None);
        Ok(())
    }
    /// 启动逐条注册：校验不过或平台失败只跳过该项，其余照常注册。
    pub fn register_startup(
        &mut self,
        entries: &BindingTable,
        logger: &dyn HotkeyLogger,
    ) -> StartupHotkeyReport {
        let stage = HotkeyLogStage::StartupRegister;
        let mut report = StartupHotkeyReport::default();
        // 已见组合含既存实际注册与本轮先行项：同表重复只试探一次。
        let mut seen: BTreeSet<HotkeyCombo> = self.active_registered.values().copied().collect();
        for (action, combo) in entries {
            let combo = *combo;
            let reason = if !combo.is_persistent() {
                Some(StartupSkipReason::NotPersistent)
            } else if RESERVED_COMBOS.contains(&combo) {
                Some(StartupSkipReason::Reserved)
            } else if seen.contains(&combo) || self.active_registered.contains_key(action) {
                Some(StartupSkipReason::Duplicate)
            } else {
                None
            };
            if let Some(reason) = reason {
                record(logger, action, combo, stage, false, None);
                report.skipped.push(SkippedHotkey {
                    action: action.clone(),
                    combo,
                    reason,
                });
                continue;
            }
            seen.insert(combo);
            match self.do_register(action, combo, stage, logger) {
                Ok(()) => report.registered.push(action.clone()),
                Err(code) => {
                    let reason = match code {
                        ERROR_HOTKEY_ALREADY_REGISTERED => StartupSkipReason::AlreadyRegistered,
                        0 => StartupSkipReason::NoAvailableId,
                        other => StartupSkipReason::PlatformError(other),
                    };
                    report.skipped.push(SkippedHotkey {
                        action: action.clone(),
                        combo,
                        reason,
                    });
                }
            }
        }
        report
    }
    /// 运行中原子重绑：整表校验先行，计划取实际注册表，失败回滚到原态。
    pub fn rebind_atomic(
        &mut self,
        target: &BindingTable,
        logger: &dyn HotkeyLogger,
    ) -> Result<RebindOutcome, RebindValidationError> {
        // #119-1：逐条强制持久化，任一不过整表拒绝、系统零改动。
        for (action, combo) in target {
            if !combo.is_persistent() {
                return Err(RebindValidationError::NotPersistent {
                    action: action.clone(),
                    combo: *combo,
                });
            }
        }
        // #119-2：current 只认真实注册集，启动跳过项不会被错发注销。
        let plan = plan_rebind(&self.active_registered, target, RESERVED_COMBOS)
            .map_err(RebindValidationError::Plan)?;
        Ok(self.execute_plan(&plan, logger))
    }
    /// 把系统回滚到旧实际快照（83c 数据库落盘失败时调用，IC-3）。
    pub fn restore_snapshot(
        &mut self,
        snapshot: &BindingTable,
        logger: &dyn HotkeyLogger,
    ) -> Result<RebindOutcome, RebindValidationError> {
        self.rebind_atomic(snapshot, logger)
    }
    fn execute_step(
        &mut self,
        step: &RebindStep,
        rollback: bool,
        logger: &dyn HotkeyLogger,
    ) -> Result<(), u32> {
        let stage = match (rollback, step.is_register()) {
            (true, true) => HotkeyLogStage::RollbackRegister,
            (true, false) => HotkeyLogStage::RollbackUnregister,
            (false, true) => HotkeyLogStage::RebindRegister,
            (false, false) => HotkeyLogStage::RebindUnregister,
        };
        let (action, combo) = (step.action(), step.combo());
        if step.is_register() {
            self.do_register(action, combo, stage, logger)
        } else {
            self.do_unregister(action, combo, stage, logger)
        }
    }
    fn execute_plan(&mut self, plan: &RebindPlan, logger: &dyn HotkeyLogger) -> RebindOutcome {
        let mut completed = 0usize;
        for step in plan.steps() {
            match self.execute_step(step, false, logger) {
                Ok(()) => completed += 1,
                Err(code) => return self.rollback(plan, completed, step, code, logger),
            }
        }
        RebindOutcome::Applied {
            active: self.active_registered.clone(),
        }
    }
    fn rollback(
        &mut self,
        plan: &RebindPlan,
        completed: usize,
        failed_step: &RebindStep,
        last_error: u32,
        logger: &dyn HotkeyLogger,
    ) -> RebindOutcome {
        let stage = HotkeyLogStage::RollbackRegister;
        let mut failures = Vec::new();
        // 单步失败只记录、继续后续恢复步（尽力回滚，不得中途放弃）。
        for step in plan.rollback_steps(completed) {
            if step.is_register() && self.ids_by_action.contains_key(step.action()) {
                // 对应注销回滚失败、动作仍持有新键：再注册原键会覆写映射让旧 ID 永久泄漏。
                record(logger, step.action(), step.combo(), stage, false, None);
                failures.push(RollbackFailure {
                    step,
                    last_error: 0,
                });
                continue;
            }
            if let Err(code) = self.execute_step(&step, true, logger) {
                failures.push(RollbackFailure {
                    step,
                    last_error: code,
                });
            }
        }
        let failed_action = failed_step.action().to_string();
        let failed_combo = failed_step.combo();
        let active = self.active_registered.clone();
        if failures.is_empty() {
            RebindOutcome::RolledBack {
                failed_action,
                failed_combo,
                last_error,
                active,
            }
        } else {
            RebindOutcome::RollbackFailed {
                failed_action,
                failed_combo,
                last_error,
                rollback_failures: failures,
                active,
            }
        }
    }
    /// `WM_HOTKEY` 分发：未知 ID 静默忽略；暂停只记日志不返回动作。
    pub fn handle_hotkey_id(
        &self,
        id: i32,
        logger: &dyn HotkeyLogger,
    ) -> Option<(String, HotkeyCombo)> {
        let action = self
            .ids_by_action
            .iter()
            .find(|(_, held)| **held == id)
            .map(|(action, _)| action.clone())?;
        let combo = *self.active_registered.get(&action)?;
        let (stage, ok) = if self.paused {
            (HotkeyLogStage::PausedIgnored, false)
        } else {
            (HotkeyLogStage::CallbackDispatch, true)
        };
        record(logger, &action, combo, stage, ok, None);
        if self.paused {
            return None;
        }
        Some((action, combo))
    }
    /// 全部注销（退出清理）：逐项尽力，失败项保留在实际注册表并上报。
    pub fn unregister_all(&mut self, logger: &dyn HotkeyLogger) -> Vec<HotkeyUnregisterFailure> {
        let entries: Vec<_> = self.active_registered.clone().into_iter().collect();
        let mut failures = Vec::new();
        for (action, combo) in entries {
            if let Err(code) =
                self.do_unregister(&action, combo, HotkeyLogStage::ShutdownUnregister, logger)
            {
                failures.push(HotkeyUnregisterFailure {
                    action,
                    combo,
                    last_error: code,
                });
            }
        }
        failures
    }
}
