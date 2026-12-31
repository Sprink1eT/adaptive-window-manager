//! 只在现有引擎线程读写。独立示例没有跨启动授权入口，旧的一次性许可不升级。
use super::{Notice, Ordering, Rule, State};
use std::{collections::HashSet, path::Path};
use wm_store::{default_db_path, SettingsStore, TrayChange, TrayGrant, TrayMemory};

const UNREADABLE: &str = "无法核实本机授权，已停止自动适配。仍可手动试调和撤销。";
const UNSAVED: &str = "自动适配已在本次运行中停止，但未能确认保存。下次启动前请检查本机授权。";

pub(super) struct Memory {
    store: Option<SettingsStore>,
    snapshot: TrayMemory,
    blocked: bool,
    // 旧名单重启默认暂停。只恢复全局许可时，不把原有单独规则一起放行。
    held: HashSet<String>,
}

impl Memory {
    pub(super) fn load(root: &Path, hosted: bool, rules: &[Rule]) -> Self {
        let mut result = Self {
            store: None,
            snapshot: TrayMemory::default(),
            blocked: true,
            held: HashSet::new(),
        };

        if !hosted {
            match wm_store::read_tray_memory_readonly(&default_db_path(root)) {
                Ok(snapshot) => {
                    result.snapshot = snapshot;
                    result.blocked = false;
                }
                Err(error) => {
                    super::super::diag::log(
                        root,
                        &format!("smart_tray memory load failed stage=readonly error={error:?}"),
                    );
                }
            }
            return result;
        }
        let store = match SettingsStore::open(&default_db_path(root)) {
            Ok(store) => store,
            Err(error) => {
                super::super::diag::log(
                    root,
                    &format!("smart_tray memory load failed stage=open error={error:?}"),
                );
                return result;
            }
        };
        let snapshot = match store.get_tray_memory() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                super::super::diag::log(
                    root,
                    &format!("smart_tray memory load failed stage=read error={error:?}"),
                );
                return result;
            }
        };
        if snapshot.grant() != TrayGrant::Off {
            result
                .held
                .extend(rules.iter().filter(|r| r.enabled).map(|r| r.key.clone()));
        }
        result.snapshot = snapshot;
        result.store = Some(store);
        result.blocked = false;
        result
    }

    pub(super) fn remembered(&self) -> bool {
        self.store.is_some() && self.snapshot.grant() != TrayGrant::Off
    }
    pub(super) fn status(&self, paused: bool) -> Option<bool> {
        if self.blocked
            || (self.remembered() && (self.snapshot.grant() == TrayGrant::Paused) != paused)
        {
            None
        } else {
            Some(self.remembered())
        }
    }

    pub(super) fn ready(&self) -> Result<(), &'static str> {
        if self.blocked {
            Err(UNREADABLE)
        } else {
            Ok(())
        }
    }

    pub(super) fn excluded(&self, key: &str) -> bool {
        self.snapshot.skips(key)
    }

    pub(super) fn skips(&self, key: &str) -> bool {
        self.blocked || (self.snapshot.skips(key)) || self.held.contains(key)
    }

    pub(super) fn allow_rule(&self, key: &str) -> Result<(), &'static str> {
        self.ready()?;
        if self.snapshot.skips(key) {
            return Err("此应用已设为始终跳过。请先解除该例外。");
        }
        Ok(())
    }

    pub(super) fn confirmed(&mut self, key: &str) {
        self.held.remove(key);
    }

    fn change(
        &mut self,
        action: TrayChange,
        current: impl FnOnce() -> bool,
    ) -> Result<bool, &'static str> {
        self.ready()?;
        let store = self.store.as_mut().ok_or(UNREADABLE)?;
        let Some(next) = store
            .change_tray_memory_if(&self.snapshot, action, current)
            .map_err(|_| UNSAVED)?
        else {
            return Ok(false);
        };
        self.snapshot = next;
        Ok(true)
    }
}

impl State {
    pub(super) fn load_permissions(&mut self, hotkeys: bool) {
        if self.memory.blocked {
            self.report(true);
            (self.notify)(Notice::Problem(UNREADABLE));
            return;
        }
        let grant = self.memory.snapshot.grant();
        if !self.memory.remembered() {
            self.report(true);
            return;
        }
        self.scope.approved = true;
        self.paused = true;
        if grant == TrayGrant::Active {
            if !hotkeys {
                // 首页和原生页都会说明快捷键未启用。已暂停就不另弹窗，存储失败仍须告知。
                if let Err(problem) = self.pause_all() {
                    (self.notify)(Notice::Problem(problem));
                }
                return;
            }
            if let Err(reason) = self.start() {
                // 写入暂停后再发布，恢复时仍需明确告知跨启动授权。写入失败则保持封锁。
                let problem = self.pause_all().err().unwrap_or(reason);
                (self.notify)(Notice::Problem(problem));
                return;
            }
            self.paused = false;
        }
        self.refresh();
    }

    // 未能确认写入时不继续使用可能已过期的名单或许可。手动操作仍用原观察器。
    fn save_grant(&mut self, change: TrayChange) -> Result<(), &'static str> {
        self.save_checked(change, |_| Ok(()))
    }

    fn save_checked(
        &mut self,
        change: TrayChange,
        valid: impl FnOnce(u64) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let mut reason = None;
        let generation = &self.generation;
        match self.memory.change(change, || {
            reason = valid(generation.load(Ordering::Acquire)).err();
            reason.is_none()
        }) {
            Ok(true) => Ok(()),
            Ok(false) => Err(reason.unwrap_or("conflict")),
            Err(error) => {
                self.memory.blocked = true;
                self.paused = true;
                self.refresh();
                Err(error)
            }
        }
    }

    pub(super) fn change_exclusion(
        &mut self,
        key: &str,
        restore: bool,
        valid: impl Fn(u64) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let change = if restore {
            TrayChange::Restore(key.into())
        } else {
            TrayChange::AlwaysSkip(key.into())
        };
        self.save_checked(change, valid)?;
        // 解除例外不代表用户要同时启用旧单独规则。仍须走原有显式确认。
        if restore && self.layouts.iter().any(|r| r.enabled && r.key == key) {
            self.memory.held.insert(key.to_owned());
        }
        self.refresh();
        Ok(())
    }

    pub(super) fn pause_all(&mut self) -> Result<(), &'static str> {
        self.trials.clear();
        self.paused = true;
        if self.memory.remembered() && self.memory.snapshot.grant() == TrayGrant::Active {
            self.save_grant(TrayChange::Pause)?;
        }
        self.refresh();
        Ok(())
    }

    pub(super) fn end_global(&mut self) -> Result<(), &'static str> {
        self.scope.approved = false;
        if self.memory.remembered() {
            self.save_grant(TrayChange::Revoke)?;
        }
        self.refresh();
        Ok(())
    }

    pub(super) fn restore_grant(
        &mut self,
        valid: impl Fn(u64) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        self.memory.ready()?;
        valid(self.generation.load(Ordering::Acquire))?;
        if self.memory.remembered() && self.memory.snapshot.grant() == TrayGrant::Paused {
            self.save_checked(TrayChange::Resume, valid)?;
        }
        self.paused = false;
        self.refresh();
        Ok(())
    }

    // 仅供后续单独的长期确认使用；既有 Grant 与原生 All(true) 都不能进入此路径。
    pub(super) fn remember(
        &mut self,
        valid: impl Fn(u64) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        self.memory.ready()?;
        if self.memory.store.is_none()
            || self.memory.snapshot.grant() != TrayGrant::Off
            || self.paused
            || self.pending.is_some()
        {
            return Err("conflict");
        }
        valid(self.generation.load(Ordering::Acquire))?;
        self.start().map_err(|_| "unavailable")?;
        valid(self.generation.load(Ordering::Acquire))?;
        self.save_checked(TrayChange::Remember, valid)?;
        self.scope.approved = true;
        self.refresh();
        Ok(())
    }
}

#[test]
fn hotkey_failure_persists_pause_without_starting_observer() {
    use super::{Recent, Scope, Trials};
    let mut store = SettingsStore::open_in_memory().unwrap();
    let snapshot = store
        .change_tray_memory(&TrayMemory::default(), TrayChange::Remember)
        .unwrap();
    let mut state = State {
        memory: Memory {
            store: Some(store),
            snapshot,
            blocked: false,
            held: HashSet::new(),
        },
        root: Default::default(),
        path: Default::default(),
        paused: false,
        hotkey_failure: false,
        scope: Scope::default(),
        trials: Trials::new(),
        choices: Vec::new(),
        layouts: Vec::new(),
        active: Default::default(),
        undo: Default::default(),
        recent: Recent::default(),
        generation: Default::default(),
        watch: None,
        tx: std::sync::mpsc::channel().0,
        watched_pid: 0,
        notify: Box::new(|_| {}),
        pending: None,
        accepted: 0,
    };
    state.load_permissions(false);
    assert!(state.paused && state.scope.approved && state.watch.is_none());
    assert_eq!(state.memory.status(true), Some(true));
    let saved = state
        .memory
        .store
        .as_ref()
        .unwrap()
        .get_tray_memory()
        .unwrap();
    assert_eq!(saved.grant(), TrayGrant::Paused);
    let receipt = state.recent.replace(
        crate::tray_session::AutomaticOutcome::Adjusted,
        String::new(),
        Some(("test.exe", String::new())),
    );
    for failed in [false, true] {
        state.bindings_changed(failed).unwrap();
        assert!(state.paused && state.scope.approved && state.watch.is_none());
        assert_eq!(state.hotkey_failure, failed);
        assert!(state.recent.undo_ticket().unwrap().matches(&receipt));
    }
    state.end_global().unwrap();
    assert!(state.recent.undo_ticket().is_none());
    assert!(!state.scope.approved && !state.memory.remembered());
}
