use super::hotkeys::{HotkeyControl, HotkeyControlError, RebindOutcomeRt};
#[cfg(windows)]
use super::{hotkeys::binding_subset, win32_backend, StorePort};
use super::{LaunchMode, Mutex, ProductionRuntime};
#[cfg(windows)]
use std::sync::mpsc;
use wm_core::hotkey::BindingTable;
use wm_store::HotkeyAction;
#[cfg(windows)]
use wm_win::selection::native::{run_groups, Error, GroupCommand, GroupControl};

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    #[cfg_attr(not(windows), allow(dead_code))]
    Starting,
    #[cfg_attr(not(windows), allow(dead_code))]
    Ready,
    #[cfg_attr(not(windows), allow(dead_code))]
    Conflict,
    #[default]
    Unavailable,
}

#[derive(Default)]
struct State {
    status: Availability,
    #[cfg(windows)]
    changes: Option<mpsc::Sender<GroupCommand>>,
}

#[derive(Default)]
pub(super) struct Service {
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    state: Mutex<State>,
}

impl Service {
    pub(super) fn join(&self) {
        let handle = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn can_pause(&self) -> bool {
        #[cfg(windows)]
        {
            let state = self.state();
            // 部分切换键冲突时，固定入口与标签仍可用，仍须可暂停。
            state.changes.is_some()
                && matches!(state.status, Availability::Ready | Availability::Conflict)
        }
        #[cfg(not(windows))]
        false
    }

    pub(super) fn target<'a>(&self, fallback: &'a dyn HotkeyControl) -> RebindTarget<'a> {
        #[cfg(windows)]
        if let Some(changes) = self.state().changes.clone() {
            return RebindTarget::Groups(changes);
        }
        RebindTarget::Base(fallback)
    }

    pub(super) fn conflict(&self, conflict: bool) {
        #[cfg(windows)]
        {
            let mut state = self.state();
            if state.changes.is_some() {
                state.status = if conflict {
                    Availability::Conflict
                } else {
                    Availability::Ready
                };
            }
        }
        #[cfg(not(windows))]
        let _ = conflict;
    }

    #[cfg(windows)]
    fn stop(&self, status: Availability) {
        *self.state() = State {
            status,
            changes: None,
        };
    }
}

#[cfg(windows)]
const GROUP_ACTIONS: [HotkeyAction; 2] = [HotkeyAction::CycleStack, HotkeyAction::CycleStackBack];

/// 读快照、重绑和落盘失败后的恢复始终交给同一个接收者。等待回执时不持有服务锁。
pub(super) enum RebindTarget<'a> {
    Base(&'a dyn HotkeyControl),
    #[cfg(windows)]
    Groups(mpsc::Sender<GroupCommand>),
}

impl RebindTarget<'_> {
    pub(super) fn actions(&self, mode: LaunchMode) -> Vec<HotkeyAction> {
        match self {
            Self::Base(_) => mode.active_hotkey_actions(),
            #[cfg(windows)]
            Self::Groups(_) => GROUP_ACTIONS.to_vec(),
        }
    }

    pub(super) fn active(&self) -> Result<BindingTable, HotkeyControlError> {
        match self {
            Self::Base(control) => control.active_registered(),
            #[cfg(windows)]
            Self::Groups(changes) => request(changes, GroupCommand::Snapshot),
        }
    }

    pub(super) fn apply(
        &self,
        table: &BindingTable,
        restore: bool,
    ) -> Result<RebindOutcomeRt, HotkeyControlError> {
        match self {
            Self::Base(control) if restore => control.restore_snapshot(table),
            Self::Base(control) => control.rebind_atomic(table),
            #[cfg(windows)]
            Self::Groups(changes) => {
                request(changes, |reply| GroupCommand::Rebind(table.clone(), reply))?
                    .map(win32_backend::convert_outcome)
                    .map_err(|_| HotkeyControlError::Failed("validation"))
            }
        }
    }
}

#[cfg(windows)]
fn request<T>(
    changes: &mpsc::Sender<GroupCommand>,
    command: impl FnOnce(mpsc::Sender<T>) -> GroupCommand,
) -> Result<T, HotkeyControlError> {
    let (reply, receipt) = mpsc::channel();
    let closed = HotkeyControlError::Failed("group_channel_closed");
    changes.send(command(reply)).map_err(|_| closed.clone())?;
    receipt.recv().map_err(|_| closed)
}

impl ProductionRuntime {
    pub fn group_availability(&self) -> Availability {
        self.inner.groups.state().status
    }

    // 仅常规托盘确认就绪后装配，不在观察验收等入口注册。
    pub(crate) fn start_groups(&self) {
        #[cfg(windows)]
        {
            // 读取到安装控制通道之间不能漏掉一次设置变更。组线程禁止等待此锁。
            let _rebind = self
                .inner
                .hotkey_rebind
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let service = &self.inner.groups;
            let mut slot = service.worker.lock().unwrap_or_else(|e| e.into_inner());
            if self.inner.mode != LaunchMode::Normal || self.shutting_down() || slot.is_some() {
                return;
            }
            let Ok(apps) = self.inner.store.get_local_only_apps() else {
                return;
            };
            let Ok(saved) = self.inner.store.get_hotkey_bindings() else {
                return;
            };
            let initial = binding_subset(&saved, &GROUP_ACTIONS);
            let (sender, changes) = mpsc::channel();
            *service.state() = State {
                status: Availability::Starting,
                changes: Some(sender),
            };
            let runtime = self.clone();
            *slot = std::thread::Builder::new()
                .name("window-groups".into())
                .spawn(move || {
                    let service = &runtime.inner.groups;
                    let logger = win32_backend::HotkeyLogAdapter(runtime.inner.logger.clone());
                    // 不能阻塞等待设置锁，持锁者可能正在等本线程重绑或回滚。
                    let idle = || {
                        !matches!(
                            runtime.inner.hotkey_rebind.try_lock(),
                            Err(std::sync::TryLockError::WouldBlock)
                        )
                    };
                    let control = GroupControl {
                        idle: &idle,
                        initial,
                        changes,
                        logger: &logger,
                        permission: &|| runtime.group_permission(),
                    };
                    let result = run_groups(
                        &apps,
                        control,
                        |conflict| {
                            service.conflict(conflict);
                            runtime.refresh_tray();
                        },
                        || runtime.shutting_down() && idle(),
                    );
                    service.stop(match result {
                        Err(Error::Rejected(wm_core::selection::Notice::PartialKeys)) => {
                            Availability::Conflict
                        }
                        _ => Availability::Unavailable,
                    });
                    runtime.refresh_tray();
                    if result.is_err() {
                        crate::append_log("group service unavailable");
                    }
                })
                .ok();
            if slot.is_none() {
                service.stop(Availability::Unavailable);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::ipc::types::{
        HotkeyAction as Action, HotkeyApplyOutcome, HotkeyBinding, SetHotkeyBindingsRequest,
    };
    use crate::runtime::tests::build_runtime;
    use std::sync::atomic::Ordering;
    use wm_win::hotkey::RebindOutcome;

    fn bind(action: Action, chord: &str) -> SetHotkeyBindingsRequest {
        SetHotkeyBindingsRequest {
            bindings: vec![HotkeyBinding {
                action,
                chord: Some(chord.into()),
            }],
        }
    }

    #[test]
    fn saved_subset_paused_rebind_persist_rollback_and_unbind() {
        let (runtime, rig) = build_runtime(LaunchMode::Normal, true);
        runtime.set_auto_fit_authorized(false);
        assert!(!runtime.tray_inputs().has_pauseable_feature);
        let mut saved = bind(Action::CycleStack, "Ctrl+Alt+N");
        saved
            .bindings
            .extend(bind(Action::Fit, "Ctrl+Alt+G").bindings);
        runtime.set_hotkey_bindings_ipc(&saved).unwrap();
        let table = rig.store.get_hotkey_bindings().unwrap();
        let mut active = binding_subset(&table, &GROUP_ACTIONS);
        assert_eq!(active.len(), 1);
        assert_eq!(active["cycle_stack"].to_config_string(), "Ctrl+Alt+N");

        // 只应答控制通道，不接触系统热键、观察器或真实窗口。
        let service = &runtime.inner.groups;
        let (sender, changes) = mpsc::channel();
        *service.state() = State {
            status: Availability::Starting,
            changes: Some(sender),
        };
        let worker = std::thread::spawn(move || {
            for request in changes {
                match request {
                    GroupCommand::Snapshot(reply) => reply.send(active.clone()).unwrap(),
                    GroupCommand::Rebind(next, reply) => {
                        active = next;
                        reply
                            .send(Ok(RebindOutcome::Applied {
                                active: active.clone(),
                            }))
                            .unwrap();
                    }
                }
            }
            active
        });
        service.conflict(true);
        assert!(runtime.tray_inputs().has_pauseable_feature);
        assert_eq!(runtime.auto_fit_tray_checked(), None);
        let epoch = runtime.group_permission().unwrap();
        assert!(runtime.toggle_pause());
        assert_eq!(runtime.group_permission(), None);
        let reverse = bind(Action::CycleStackBack, "Ctrl+Alt+P");
        let outcome = runtime.set_hotkey_bindings_ipc(&reverse).unwrap();
        assert_eq!(outcome.outcome, HotkeyApplyOutcome::Applied);
        assert!(matches!(service.state().status, Availability::Ready));
        assert_eq!(runtime.group_permission(), None);
        assert!(runtime.toggle_pause());
        assert_ne!(runtime.group_permission().unwrap(), epoch);

        rig.store.fail_bindings.store(true, Ordering::SeqCst);
        assert!(runtime.set_hotkey_bindings_ipc(&saved).is_err());
        rig.store.fail_bindings.store(false, Ordering::SeqCst);
        let held = service.target(rig.hotkeys.as_ref()).active().unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!(held["cycle_stack_back"].to_config_string(), "Ctrl+Alt+P");
        runtime
            .set_hotkey_bindings_ipc(&SetHotkeyBindingsRequest { bindings: vec![] })
            .unwrap();
        assert!(runtime.has_pauseable_feature());
        runtime.close_shutdown_admission();
        assert_eq!(runtime.group_permission(), None);
        service.stop(Availability::Unavailable);
        assert!(worker.join().unwrap().is_empty());
        assert!(!runtime.has_pauseable_feature());
        assert_eq!(rig.hotkeys.register_calls(), 0);
    }
}
