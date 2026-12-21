//! ADR 0013 的同步只读源。由同一会话串行调用，不安装钩子、不启动观察线程。
//! 只在前台变化时投递 Foreground，Enter 在提交区逐个 recheck。
//! WindowInstance 属于此源的会话，整个组目录与各轮选择必须共用一个源。
//! 先建立有序的窗口生命周期通知再采样。通知断流时须停用并清退会话，
//! 仅靠快照无法证明同一进程同一线程没有在两次采样间复用 HWND。

mod native;
#[cfg(test)]
mod tests;

use super::core::raw_hwnd;
use super::native::NativeObservationApi;
use super::{ObservationConfig, ObservationCore, WinEventKind};
use crate::window_snapshot::{SnapshotError, WindowIdentity, WindowSnapshot};
use native::Windows;
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::WindowInstance;
use wm_core::selection::Target;

/// 每次传当前配置。只有提示宿主确能持续不激活显示时，才可置 true。
#[derive(Clone, Copy)]
pub struct SelectionPolicy<'a> {
    pub local_only_apps: &'a [String],
    pub fullscreen_hint_guaranteed: bool,
}

pub struct ForegroundSource {
    // 只用观察器的实例表与分配器。绝不跑适配门禁、枚举或输入探测。
    slots: ObservationCore<NativeObservationApi>,
    invalidated: Vec<WindowInstance>,
}

impl Default for ForegroundSource {
    fn default() -> Self {
        Self {
            slots: ObservationCore::new(ObservationConfig::default(), NativeObservationApi),
            invalidated: Vec::new(),
        }
    }
}

trait Reader {
    fn foreground(&self) -> HWND;
    fn snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError>;
    fn inspect(
        &self,
        snapshot: &WindowSnapshot,
        policy: SelectionPolicy<'_>,
    ) -> Result<bool, Target>;
}

impl ForegroundSource {
    /// 首窗和前台切换都只认当前实际前台，不追溯排队时的句柄，不改投 owner。
    pub fn current(&mut self, policy: SelectionPolicy<'_>) -> Target {
        self.current_with(&Windows, policy)
    }

    /// 逐个独立回读，非前台成员也要重验。绝不把旧键改投同槽新窗。
    pub fn recheck(&mut self, member: WindowInstance, policy: SelectionPolicy<'_>) -> Target {
        self.recheck_with(&Windows, member, policy)
    }

    /// 采样发现销毁或身份漂移也要及时剔除。每次采样后先处理这些旧键，
    /// 再向仍有效的轮次投递新前台。Enter 自身已会剔除未通过重验者。
    pub fn take_invalidated(&mut self) -> Vec<WindowInstance> {
        std::mem::take(&mut self.invalidated)
    }

    /// 只转入窗口自身的 CREATE/DESTROY。即使四元组相同也切断旧代；
    /// 调用方将返回值交给 Lost 和已有组的失效处理。
    pub fn lifecycle(
        &mut self,
        kind: WinEventKind,
        hwnd: HWND,
        object: i32,
        child: i32,
    ) -> Option<WindowInstance> {
        if object != 0
            || child != 0
            || !matches!(kind, WinEventKind::Created | WinEventKind::Destroyed)
        {
            return None;
        }
        self.slots
            .active
            .remove(&raw_hwnd(hwnd))
            .map(|slot| slot.observed().instance_key())
    }

    fn current_with(&mut self, reader: &impl Reader, policy: SelectionPolicy<'_>) -> Target {
        let hwnd = reader.foreground();
        if hwnd.0.is_null() {
            return Target::Unknown;
        }
        let result = self.probe(reader, hwnd, None, policy);
        if reader.foreground() != hwnd {
            return Target::Unknown;
        }
        let (identity, protected) = match result {
            Ok(pair) => pair,
            Err(reason) => return reason,
        };
        let id = self
            .slots
            .insert_tracked(hwnd, Some(identity), None, true, false, None)
            .instance_key();
        target(id, protected)
    }

    fn recheck_with(
        &mut self,
        reader: &impl Reader,
        member: WindowInstance,
        policy: SelectionPolicy<'_>,
    ) -> Target {
        let Some(identity) = self
            .slots
            .active
            .values()
            .find(|slot| slot.observed().instance_key() == member)
            .and_then(|slot| slot.identity)
        else {
            return Target::Unknown;
        };
        match self.probe(reader, identity.hwnd(), Some(identity), policy) {
            Ok((_, protected)) => target(member, protected),
            Err(reason) => reason,
        }
    }

    fn probe(
        &mut self,
        reader: &impl Reader,
        hwnd: HWND,
        expected: Option<WindowIdentity>,
        policy: SelectionPolicy<'_>,
    ) -> Result<(WindowIdentity, bool), Target> {
        let first = self.read(reader, hwnd)?;
        if expected.is_some_and(|id| id != first.identity) {
            return Err(Target::Unknown);
        }
        // 进程、权限和显示器查询不是原子操作。漂移的身份或状态不能拼成一个许可。
        let verdict = reader.inspect(&first, policy);
        if self.read(reader, hwnd)? != first {
            return Err(Target::Unknown);
        }
        let protected = verdict?;
        // cloak、owner 等不在 WINDOWPLACEMENT 里，不能只凭两份快照相同放行。
        let confirmed = reader.inspect(&first, policy);
        if self.read(reader, hwnd)? != first || confirmed != Ok(protected) {
            return Err(Target::Unknown);
        }
        Ok((first.identity, protected))
    }

    fn read(&mut self, reader: &impl Reader, hwnd: HWND) -> Result<WindowSnapshot, Target> {
        let raw = raw_hwnd(hwnd);
        let result = reader.snapshot(hwnd);
        let stale = match &result {
            Ok(snapshot) => self
                .slots
                .active
                .get(&raw)
                .is_some_and(|slot| slot.identity != Some(snapshot.identity)),
            Err(SnapshotError::WindowGone | SnapshotError::IdentityMismatch) => true,
            // 临时不可读不能把仍有归属的窗口重新编号，绕过一窗一组。
            Err(_) => false,
        };
        if stale {
            if let Some(old) = self.slots.active.remove(&raw) {
                self.invalidated.push(old.observed().instance_key());
            }
        }
        result.map_err(|_| Target::Unknown)
    }
}

fn target(id: WindowInstance, protected: bool) -> Target {
    if protected {
        Target::Protected(id)
    } else {
        Target::Ordinary(id)
    }
}
