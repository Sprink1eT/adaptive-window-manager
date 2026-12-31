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
    last_foreground: Option<usize>,
}

impl Default for ForegroundSource {
    fn default() -> Self {
        Self {
            slots: ObservationCore::new(ObservationConfig::default(), NativeObservationApi),
            invalidated: Vec::new(),
            last_foreground: None,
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
    /// 仅供新轮首窗，采样不稳也要返回 Unknown 以便提示。
    pub fn initial(&mut self, policy: SelectionPolicy<'_>) -> Target {
        self.initial_with(&Windows, policy)
    }

    /// 轮内只将 Some 交给 Foreground。None 不代表离开，仍须处理失效实例。
    pub fn foreground_event(&mut self, policy: SelectionPolicy<'_>) -> Option<Target> {
        self.event_with(&Windows, policy)
    }

    /// 独立一轮的入口及后续采样都绑定外层前台。即使两次内读一致也不能改投其他窗口。
    pub(crate) fn sample_at(
        &mut self,
        expected: HWND,
        event_thread: Option<u32>,
        policy: SelectionPolicy<'_>,
    ) -> Result<Option<Target>, ()> {
        self.sample_with(&Windows, policy, Some(expected), event_thread)
    }

    pub(crate) fn tracked_identity(&self, hwnd: HWND) -> Option<WindowIdentity> {
        self.slots.active.get(&raw_hwnd(hwnd))?.identity
    }

    pub(crate) fn identity_for(&self, member: WindowInstance) -> Option<WindowIdentity> {
        self.slots
            .active
            .values()
            .find(|slot| slot.observed().instance_key() == member)?
            .identity
    }

    pub(crate) fn tracks(&self, hwnd: HWND) -> bool {
        self.slots.active.contains_key(&raw_hwnd(hwnd))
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

    fn initial_with(&mut self, reader: &impl Reader, policy: SelectionPolicy<'_>) -> Target {
        self.last_foreground = None;
        self.event_with(reader, policy).unwrap_or(Target::Unknown)
    }

    fn event_with(&mut self, reader: &impl Reader, policy: SelectionPolicy<'_>) -> Option<Target> {
        self.sample_with(reader, policy, None, None).ok().flatten()
    }

    fn sample_with(
        &mut self,
        reader: &impl Reader,
        policy: SelectionPolicy,
        expected: Option<HWND>,
        event_thread: Option<u32>,
    ) -> Result<Option<Target>, ()> {
        let hwnd = reader.foreground();
        if expected.is_some_and(|outer| outer != hwnd) {
            return Err(());
        }
        if hwnd.0.is_null() {
            return Ok(None);
        }
        let result = self.probe(reader, hwnd, None, policy);
        // 旧代前台通知先于销毁通知到达时，不能把它改投同槽的另一线程。
        if reader.foreground() != hwnd
            || result
                .as_ref()
                .is_ok_and(|(id, _)| event_thread.is_some_and(|thread| !id.matches_thread(thread)))
        {
            return Err(());
        }
        // 只有两次一致的前台读数才能证明离开。同窗暂时不可选不应解除撤回，
        // 但确认无法持续提示的全屏要立即取消，核实的新代也须交给选择器。
        let changed = self.last_foreground.replace(raw_hwnd(hwnd)) != Some(raw_hwnd(hwnd));
        let (identity, protected) = match result {
            Ok(pair) => pair,
            Err(reason) => {
                return Ok((changed || reason == Target::FullscreenBlocked).then_some(reason))
            }
        };
        let id = self
            .slots
            .insert_tracked(hwnd, Some(identity), None, true, false, None)
            .instance_key();
        Ok(Some(target(id, protected)))
    }

    fn recheck_with(
        &mut self,
        reader: &impl Reader,
        member: WindowInstance,
        policy: SelectionPolicy<'_>,
    ) -> Target {
        let Some(identity) = self.identity_for(member) else {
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
        if self.read(reader, hwnd)? != first {
            return Err(Target::Unknown);
        }
        // 同一窗口在复核时已无法持续提示，不能按普通资格漂移静默跳过。
        if confirmed == Err(Target::FullscreenBlocked) {
            return Err(Target::FullscreenBlocked);
        }
        if confirmed != Ok(protected) {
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

/// 单窗试用不切换前台。按已选身份复用编组的普通窗口筛选，隐私目标一律跳过。
pub fn permits_window_trial(snapshot: &WindowSnapshot, local_only_apps: &[String]) -> bool {
    let policy = SelectionPolicy {
        local_only_apps,
        fullscreen_hint_guaranteed: false,
    };
    snapshot.state == crate::window_snapshot::WindowState::Normal
        && matches!(Windows.inspect(snapshot, policy), Ok(false))
        && Windows.snapshot(snapshot.identity.hwnd()) == Ok(*snapshot)
}

/// 显式记住布局和写前检查都以程序身份成键。同名程序不能互用授权。
pub fn memory_app_key(
    snapshot: &WindowSnapshot,
    local_only_apps: &[String],
) -> Option<super::AppKey> {
    use super::ObservationApi;
    if !permits_window_trial(snapshot, local_only_apps) {
        return None;
    }
    NativeObservationApi.app_key(snapshot.identity.hwnd(), &snapshot.identity)
}

/// 同一次进程查询同时返回不透明应用键和小写程序名，减少重复 `OpenProcess`。
pub fn memory_app_key_and_name(
    snapshot: &WindowSnapshot,
    local_only_apps: &[String],
) -> Option<(super::AppKey, String)> {
    if !permits_window_trial(snapshot, local_only_apps) {
        return None;
    }
    super::native::read_window_app_key_and_name(snapshot.identity.hwnd(), &snapshot.identity)
}
