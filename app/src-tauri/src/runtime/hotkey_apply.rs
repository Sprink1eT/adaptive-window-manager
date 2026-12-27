//! 整表热键设置执行层：校验 → 活跃子集原子重绑 → 落盘，
//! 落盘失败回滚系统热键到旧实际快照（IC-3 双重原子回滚）。

use wm_core::hotkey::{BindingTable, HotkeyCombo};
use wm_store::{HotkeyAction as StoreAction, StoreError, StoredHotkeyTable};

use crate::ipc::error::IpcError;
use crate::ipc::types::{
    HotkeyApplyOutcome, HotkeyBinding, ListHotkeyBindingsResponse, SetHotkeyBindingsRequest,
    SetHotkeyBindingsResponse,
};

use super::groups::RebindTarget;
use super::hotkeys::{
    active_binding_table, binding_subset, ipc_request_to_saved_table, saved_table_to_ipc,
    store_to_ipc_action, HotkeyControlError, RebindOutcomeRt,
};
use super::{log_store_error, store_error_kind, AppRuntime, StorePort, WindowBackend};

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// 与退出清理共用一把锁。排队期间可能已关闭准入，取得锁后再决定。
    fn admit_hotkey_operation(&self) -> Result<std::sync::MutexGuard<'_, ()>, IpcError> {
        let guard = self
            .inner
            .hotkey_rebind
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.shutting_down() {
            return Err(IpcError::busy("shutting_down"));
        }
        Ok(guard)
    }

    /// 列出已保存的十动作表（与实际注册表分离，启动跳过不回写）。
    pub fn list_hotkey_bindings_ipc(&self) -> Result<ListHotkeyBindingsResponse, IpcError> {
        let _guard = self.admit_hotkey_operation()?;
        let saved = self
            .inner
            .store
            .get_hotkey_bindings()
            .map_err(|error| self.store_failed("list_hotkey_bindings", &error))?;
        Ok(ListHotkeyBindingsResponse {
            bindings: saved_table_to_ipc(&saved),
        })
    }

    /// 整表设置：校验全过后在串行锁内只对活跃子集重绑，成功才落盘全表。
    pub fn set_hotkey_bindings_ipc(
        &self,
        request: &SetHotkeyBindingsRequest,
    ) -> Result<SetHotkeyBindingsResponse, IpcError> {
        let target_saved = ipc_request_to_saved_table(request)?;
        // 串行化「读原表 → 读活跃快照 → 重绑 → 落盘 → 必要时回滚」，防并发改键交错分叉。
        let _rebind_guard = self.admit_hotkey_operation()?;
        let prev_saved = self
            .inner
            .store
            .get_hotkey_bindings()
            .map_err(|error| self.store_failed("set_hotkey_bindings_read", &error))?;
        let target = self.inner.groups.target(self.inner.hotkeys.as_ref());
        let actions = target.actions(self.inner.mode);
        let prev_active = target
            .active()
            .map_err(|error| self.hotkey_control_failed("active_registered", &error))?;
        let active_target = binding_subset(&target_saved, &actions);
        let outcome = target
            .apply(&active_target, false)
            .map_err(|error| self.hotkey_control_failed("rebind_atomic", &error))?;
        let (result, has_hotkeys) = match outcome {
            RebindOutcomeRt::Applied { active } => self.persist_applied_bindings(
                &target,
                &target_saved,
                &prev_active,
                !active.is_empty(),
            ),
            RebindOutcomeRt::RolledBack {
                failed_action,
                failed_combo,
                active,
            } => (
                self.rollback_response(&prev_saved, &failed_action, &failed_combo),
                !active.is_empty(),
            ),
            RebindOutcomeRt::RollbackFailed {
                failed_action,
                failed_combo,
                active,
            } => (
                self.rollback_failed_response(
                    &actions,
                    &prev_saved,
                    &active,
                    &failed_action,
                    &failed_combo,
                ),
                !active.is_empty(),
            ),
        };
        // 三种终态都可能已改动活跃注册集（如回滚后实际表变化），统一刷新托盘显隐。
        self.refresh_after_hotkeys(has_hotkeys);
        result
    }

    /// 系统已应用后落盘全表；落盘失败立刻回滚系统热键并报内部错误。
    fn persist_applied_bindings(
        &self,
        target: &RebindTarget<'_>,
        target_saved: &StoredHotkeyTable,
        prev_active: &BindingTable,
        has_hotkeys: bool,
    ) -> (Result<SetHotkeyBindingsResponse, IpcError>, bool) {
        match self.inner.store.set_hotkey_bindings(target_saved) {
            Ok(readback) => {
                self.inner.groups.conflict(false);
                (
                    validate_response(SetHotkeyBindingsResponse {
                        outcome: HotkeyApplyOutcome::Applied,
                        bindings: saved_table_to_ipc(&readback),
                        failed_action: None,
                        failed_chord: None,
                    }),
                    has_hotkeys,
                )
            }
            Err(error) => {
                self.inner.logger.log(&format!(
                    "hotkey persist failed after system apply error={}",
                    store_error_kind(&error)
                ));
                // 以回滚回执为准，不能用拟写入的表推断实际注册态。
                let restored = self.rollback_system_after_persist_failure(target, prev_active);
                (Err(IpcError::internal()), restored)
            }
        }
    }

    fn rollback_system_after_persist_failure(
        &self,
        target: &RebindTarget<'_>,
        prev_active: &BindingTable,
    ) -> bool {
        match target.apply(prev_active, true) {
            Ok(RebindOutcomeRt::Applied { active }) => {
                self.inner
                    .logger
                    .log("hotkey system rolled back after persist failure outcome=applied");
                !active.is_empty()
            }
            Ok(RebindOutcomeRt::RolledBack {
                failed_action,
                failed_combo,
                active,
            }) => {
                self.inner.groups.conflict(true);
                self.inner.logger.log(&format!(
                    "hotkey system rolled back after persist failure outcome=rolled_back failed_action={failed_action} failed_chord={}",
                    failed_combo.to_config_string()
                ));
                !active.is_empty()
            }
            Ok(RebindOutcomeRt::RollbackFailed {
                failed_action,
                failed_combo,
                active,
            }) => {
                self.inner.groups.conflict(true);
                self.inner.logger.log(&format!(
                    "hotkey system rolled back after persist failure outcome=rollback_failed failed_action={failed_action} failed_chord={} active_count={}",
                    failed_combo.to_config_string(),
                    active.len()
                ));
                !active.is_empty()
            }
            Err(error) => {
                self.inner.logger.log(&format!(
                    "hotkey system rollback failed after persist failure error={error}"
                ));
                false
            }
        }
    }

    fn rollback_response(
        &self,
        prev_saved: &StoredHotkeyTable,
        failed_action: &str,
        failed_combo: &HotkeyCombo,
    ) -> Result<SetHotkeyBindingsResponse, IpcError> {
        validate_response(SetHotkeyBindingsResponse {
            outcome: HotkeyApplyOutcome::RolledBack,
            bindings: saved_table_to_ipc(prev_saved),
            failed_action: ipc_action_from_name_pub(failed_action),
            failed_chord: Some(failed_combo.to_config_string()),
        })
    }

    /// 回滚再失败：活跃项取实际态、非活跃项取原保存表，如实拼回读表。
    fn rollback_failed_response(
        &self,
        active_actions: &[StoreAction],
        prev_saved: &StoredHotkeyTable,
        active: &BindingTable,
        failed_action: &str,
        failed_combo: &HotkeyCombo,
    ) -> Result<SetHotkeyBindingsResponse, IpcError> {
        self.inner.groups.conflict(true);
        let bindings = StoreAction::ALL
            .iter()
            .map(|action| {
                let chord = if active_actions.contains(action) {
                    active
                        .get(action.as_str())
                        .map(|combo| combo.to_config_string())
                } else {
                    prev_saved
                        .get(action)
                        .and_then(|chord| *chord)
                        .map(|combo| combo.to_config_string())
                };
                HotkeyBinding {
                    action: store_to_ipc_action(*action),
                    chord,
                }
            })
            .collect();
        self.inner.logger.log(&format!(
            "hotkey rollback failed action={failed_action} chord={}",
            failed_combo.to_config_string()
        ));
        validate_response(SetHotkeyBindingsResponse {
            outcome: HotkeyApplyOutcome::RollbackFailed,
            bindings,
            failed_action: ipc_action_from_name_pub(failed_action),
            failed_chord: Some(failed_combo.to_config_string()),
        })
    }

    /// 启动注册：只注册活跃子集，单条失败跳过并匿名记日志，不回写保存表。
    pub(crate) fn register_startup_hotkeys(&self) -> Result<(), IpcError> {
        let _rebind_guard = self.admit_hotkey_operation()?;
        let saved = self
            .inner
            .store
            .get_hotkey_bindings()
            .map_err(|error| self.store_failed("startup_hotkeys_read", &error))?;
        let entries = active_binding_table(&saved, self.inner.mode);
        let report = self
            .inner
            .hotkeys
            .register_startup(&entries)
            .map_err(|error| self.hotkey_control_failed("register_startup", &error))?;
        for skipped in &report.skipped {
            self.inner.logger.log(&format!(
                "hotkey startup skipped action={} chord={} reason={} last_error={:?}",
                skipped.action, skipped.combo, skipped.reason, skipped.last_error
            ));
        }
        self.inner.logger.log(&format!(
            "hotkey startup registered={} skipped={} mode={}",
            report.registered.len(),
            report.skipped.len(),
            self.inner.mode.as_str()
        ));
        // 启动注册决定托盘「暂停/恢复」是否出现，完成后刷新一次（回调未注入时无操作）。
        self.refresh_after_hotkeys(!report.registered.is_empty());
        Ok(())
    }

    fn store_failed(&self, context: &str, error: &StoreError) -> IpcError {
        log_store_error(&*self.inner.logger, context, error);
        IpcError::internal()
    }

    fn hotkey_control_failed(&self, context: &str, error: &HotkeyControlError) -> IpcError {
        // 控制面不可用时不能再用前次热键回执展示可暂停。
        if self.inner.mode == super::LaunchMode::AcceptanceDemo {
            self.refresh_after_hotkeys(false);
        }
        self.inner.logger.log(&format!(
            "hotkey control failed context={context} error={error}"
        ));
        IpcError::internal()
    }
}

fn ipc_action_from_name_pub(name: &str) -> Option<crate::ipc::types::HotkeyAction> {
    StoreAction::from_str(name).map(store_to_ipc_action)
}

/// 响应条件必填自检：不合契约的响应绝不发出去，转内部错误。
fn validate_response(
    response: SetHotkeyBindingsResponse,
) -> Result<SetHotkeyBindingsResponse, IpcError> {
    response.validate()?;
    Ok(response)
}
