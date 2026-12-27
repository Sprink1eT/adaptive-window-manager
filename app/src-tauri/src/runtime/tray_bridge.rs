//! 托盘运行时联动（任务 84c）：暂停状态、托盘输入快照与撤销投递。
//!
//! 本模块只维护运行时侧状态并发出输入快照：真正的托盘菜单/图标
//! 操作必须回到主线程执行（见 `crate::tray` 的线程边界说明），所以
//! 这里仅保存一个轻量刷新回调，由主线程按需读取最新状态。

use std::sync::Arc;

use wm_core::tray::{TrayLaunchMode, TrayRuntimeInputs};

use super::demo_actions::WindowBackend;
use super::{AppRuntime, LaunchMode, StorePort};

/// 托盘刷新快照：M1 输入之外带 M3a 开关维度——Some(checked) 表示已授权
/// 且自动适配开关的勾选态，None 表示未授权（不显示自动适配项）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayRefreshSnapshot {
    pub inputs: TrayRuntimeInputs,
    pub auto_fit_checked: Option<bool>,
    pub first_placement_checked: Option<bool>,
    pub retry_disable: bool,
}

/// 托盘刷新回调：收到刷新快照后负责回到主线程更新托盘呈现。
pub type TrayRefreshCallback = Arc<dyn Fn(TrayRefreshSnapshot) + Send + Sync>;
pub(crate) type TrayRefreshReader = Arc<dyn Fn() -> Option<TrayRefreshSnapshot> + Send + Sync>;

/// 托盘桥状态：暂停标志与刷新回调同锁一处，避免快照出现半旧半新。
#[derive(Default)]
pub struct TrayState {
    paused: bool,
    demo_has_hotkeys: bool,
    resume_after_ms: Option<u64>,
    group_epoch: u64,
    refresh: Option<Arc<dyn Fn() + Send + Sync>>,
    pending_toggles: usize,
    pending_first_placement_toggles: usize,
    // 当前会话已停，落盘尚未成功。下一次点击只能重试关闭。
    retry_disable: bool,
    menu_ready: bool,
    open_on_ready: bool,
    /// 主线程已登记、后台尚未生效的暂停/恢复点击数；非零即封住新窗准入。
    pending_pause_toggles: usize,
    toggle_worker: Option<std::thread::JoinHandle<()>>,
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// 无 UI 调度的装配可立即读取；生产菜单使用下方的延后取样版本。
    pub fn set_tray_refresh_callback(&self, callback: TrayRefreshCallback)
    where
        B: 'static,
        S: 'static,
    {
        self.set_deferred_tray_refresh(move |read| {
            if let Some(snapshot) = read() {
                callback(snapshot);
            }
        });
    }

    /// UI 任务最终执行时才取快照；既不把过时的暂停/勾选状态排入队列，也不强持运行时。
    pub(crate) fn set_deferred_tray_refresh(
        &self,
        schedule: impl Fn(TrayRefreshReader) + Send + Sync + 'static,
    ) where
        B: 'static,
        S: 'static,
    {
        let weak = Arc::downgrade(&self.inner);
        let read: TrayRefreshReader = Arc::new(move || {
            let runtime = Self {
                inner: weak.upgrade()?,
            };
            (!runtime.shutting_down()).then(|| runtime.tray_refresh_snapshot())
        });
        self.lock_tray_state().refresh = Some(Arc::new(move || schedule(read.clone())));
    }

    /// 组服务本身可暂停，不依赖也不授予自动适配权限。
    pub fn has_pauseable_feature(&self) -> bool {
        if self.inner.mode == LaunchMode::Normal {
            return self.auto_fit_authorized() || self.inner.groups.can_pause();
        }
        match self.inner.hotkeys.active_registered() {
            Ok(active) => !active.is_empty(),
            Err(_) => false,
        }
    }

    /// 托盘自动适配勾选态：授权才有值（开关原始态），未授权恒 None 不露面。
    pub fn auto_fit_tray_checked(&self) -> Option<bool> {
        self.auto_fit_authorized()
            .then(|| self.is_auto_fit_dev_enabled())
    }

    /// 托盘首次摆放体验勾选态：授权才有值（会话态原始值），未授权恒 None。
    pub fn first_placement_tray_checked(&self) -> Option<bool> {
        self.auto_fit_authorized()
            .then(|| self.is_first_placement_enabled())
    }

    /// 组装一次托盘刷新快照（输入面 + 自动适配维度同源同刻）。
    pub fn tray_refresh_snapshot(&self) -> TrayRefreshSnapshot {
        TrayRefreshSnapshot {
            inputs: self.tray_inputs(),
            auto_fit_checked: self.auto_fit_tray_checked(),
            first_placement_checked: self.first_placement_tray_checked(),
            retry_disable: self.lock_tray_state().retry_disable,
        }
    }

    /// 核实注册前先记下打开请求，避免抢建无介绍的主窗。
    pub(crate) fn can_open_main_now(&self) -> bool {
        let mut state = self.lock_tray_state();
        state.open_on_ready = !state.menu_ready;
        state.menu_ready
    }

    pub(crate) fn finish_menu_setup(&self) -> bool {
        let mut state = self.lock_tray_state();
        state.menu_ready = true;
        std::mem::take(&mut state.open_on_ready)
    }

    /// 自动适配有效开关判定用（#168）：暂停只叠加关闭，绝不绕过开发开关。
    pub(crate) fn auto_fit_paused(&self) -> bool {
        self.paused_state()
    }

    /// 当前内存中的暂停标志；无可暂停功能时呈现层仍会纠正为活跃态。
    fn paused_state(&self) -> bool {
        match self.inner.tray_state.lock() {
            Ok(guard) => guard.paused,
            Err(poisoned) => poisoned.into_inner().paused,
        }
    }

    /// 只在热键注册/重绑串行锁内发布最终实际注册态，避免迟到通知回写旧值。
    /// 此位只服务托盘呈现；真正暂停仍由后端实时复核。
    pub(super) fn refresh_after_hotkeys(&self, has_hotkeys: bool) {
        if self.inner.mode == LaunchMode::AcceptanceDemo {
            self.lock_tray_state().demo_has_hotkeys = has_hotkeys;
        }
        self.refresh_tray();
    }

    /// 托盘呈现所需的运行期输入快照（菜单显隐的唯一依据）。
    pub fn tray_inputs(&self) -> TrayRuntimeInputs {
        // 主线程不向热键消息泵同步查询，也不持托盘锁等撤销锁。
        let (paused, demo_has_hotkeys) = {
            let state = self.lock_tray_state();
            (state.paused, state.demo_has_hotkeys)
        };
        TrayRuntimeInputs {
            mode: match self.inner.mode {
                LaunchMode::Normal => TrayLaunchMode::Normal,
                LaunchMode::AcceptanceDemo => TrayLaunchMode::AcceptanceDemo,
            },
            has_pauseable_feature: match self.inner.mode {
                LaunchMode::Normal => self.has_pauseable_feature(),
                LaunchMode::AcceptanceDemo => demo_has_hotkeys,
            },
            paused,
            can_undo: self.lock_undo().undo_state().can_undo,
        }
    }

    /// 不以自动适配授权、开关或读设置时的热键锁干扰选窗。
    #[cfg(windows)]
    pub(super) fn group_permission(&self) -> Option<u64> {
        let state = self.lock_tray_state();
        (!state.paused && state.pending_pause_toggles == 0 && !self.shutting_down())
            .then_some(state.group_epoch)
    }

    /// CREATE 和恢复共用单调时钟。边界同毫秒无法证明先后，保守跳过。
    pub(super) fn eligible_since_resume(&self, appeared_at_ms: u64) -> bool {
        let state = self
            .inner
            .tray_state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // 点击关或暂停后立刻封住尚未准入的写入，不让队列等待变成旧代偷跑窗口。
        state.pending_toggles == 0
            && state.pending_first_placement_toggles == 0
            && state.pending_pause_toggles == 0
            && !state.paused
            && state.resume_after_ms.is_none_or(|end| appeared_at_ms > end)
            && !self.shutting_down()
    }

    /// 在迁移/水位串行锁内复核新窗资格并执行 `commit`（#232）。暂停标志与
    /// 恢复水位只在持有同一把锁时推进，所以「资格检查 + 持久化副作用」与
    /// 暂停/恢复串行，检查通过后不可能跨越暂停恢复再落库。
    ///
    /// `commit` 可做存储与日志 I/O，故只持串行锁、不持 tray_state：主线程的
    /// 托盘登记与快照只取 tray_state，永不被数据库忙等拖住。
    /// 锁序：lifecycle → resume_admission → tray_state（检查时短持即放）；
    /// `commit` 内不得再取 lifecycle、pause_transition、策略或撤销锁，也不得
    /// 等待窗口后端。
    pub(super) fn with_eligible_since_resume<R>(
        &self,
        appeared_at_ms: u64,
        commit: impl FnOnce() -> R,
    ) -> Option<R> {
        let admission = self
            .inner
            .auto_fit
            .resume_admission
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let result = self.eligible_since_resume(appeared_at_ms).then(commit);
        drop(admission);
        result
    }

    /// 请求撤销上一步：仅验收模式且可撤销时投递到演示工作线程。
    ///
    /// 只走分发器通道，绝不在调用线程（可能是主线程）执行恢复；
    /// 工作线程未启动或已停止时投递失败并返回 `false`。
    pub fn request_tray_undo(&self) -> bool {
        if self.inner.mode != LaunchMode::AcceptanceDemo {
            return false;
        }
        if !self.lock_undo().undo_state().can_undo {
            return false;
        }
        self.inner.dispatcher.request("undo")
    }

    /// 触发已注入的托盘刷新回调（无回调时无操作）。
    ///
    /// 先取出回调再释放锁、最后调用：回调会投递主线程任务，若持锁
    /// 调用可能与主线程回到运行时的路径互相等待。
    pub(crate) fn refresh_tray(&self) {
        let callback = {
            let state = match self.inner.tray_state.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            state.refresh.clone()
        };
        if let Some(callback) = callback {
            callback();
        }
    }
}

/// UI 回调只登记意图。相同的开关动作只需计数，不能按奇偶合并：一次重装可能失败。
/// 每批由同一后台线程按顺序提交，最后一项刷新完才让下批接手。
/// 主线程在这里只取 tray_state（不做 I/O 的叶子锁），等 lifecycle 与
/// 迁移/水位串行锁的工作全部交给后台线程（#250、#232）。
impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 切换暂停/恢复：先让热键后端真正切换，成功才更新内存标志。
    ///
    /// 后端先行是为了避免状态撕裂——若先改内存再调后端失败，托盘
    /// 会显示已暂停但热键仍在分发。无可暂停功能时安全无操作并返回
    /// `false`，不记切换日志、不触发刷新。
    ///
    /// 会等待迁移/水位串行锁（可能跨存储 I/O），仅限非 UI 调用者；
    /// 主线程必须走 `request_pause_toggle`。
    pub fn toggle_pause(&self) -> bool {
        self.apply_pause_toggle(false)
    }

    /// `queued` 为真时，本次登记计数在标志更新的同一临界区内归还（失败也恰好一次），
    /// 不留下「计数已清零而标志未变」的准入空窗。
    fn apply_pause_toggle(&self, queued: bool) -> bool {
        let Some(next) = self.switch_pause_flag(queued) else {
            if queued {
                self.lock_tray_state().pending_pause_toggles -= 1;
            }
            return false;
        };
        if next {
            self.invalidate_first_placement_cache();
        } else if self.is_first_placement_enabled() {
            self.refresh_first_placement_cache();
        }
        self.inner
            .logger
            .log(&format!("tray pause toggled paused={next}"));
        // 暂停只影响未来适配资格：同步快照维度但不改开关、不动已发提示。
        if !self.sync_auto_fit_switch_state() {
            self.refresh_tray();
        }
        true
    }

    /// 成功返回新的暂停值。锁序：pause_transition →（热键后端）→
    /// resume_admission → tray_state；与观察线程 lifecycle → resume_admission
    /// 不成环，因为持串行锁者都不再回头取 lifecycle 或 pause_transition。
    fn switch_pause_flag(&self, queued: bool) -> Option<bool> {
        if !self.has_pauseable_feature() {
            return None;
        }
        let transition = self
            .inner
            .auto_fit
            .pause_transition
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.shutting_down() {
            return None;
        }
        let next = !self.paused_state();
        if self.inner.hotkeys.set_paused(next).is_err() {
            self.inner.logger.log("tray pause toggle failed");
            return None;
        }
        // 等已准入的旧键迁移落库完成，水位才可推进（#232）。
        let admission = self.lock_resume_admission_for_pause();
        {
            let mut guard = self.lock_tray_state();
            // 暂停仍接收手调和销毁事件；恢复只接受此刻之后的 CREATE。
            if !next {
                guard.resume_after_ms = Some(self.inner.windows.tick_ms());
                guard.group_epoch = guard.group_epoch.wrapping_add(1);
            }
            guard.paused = next;
            if queued {
                guard.pending_pause_toggles -= 1;
            }
        }
        drop(admission);
        drop(transition);
        Some(next)
    }

    fn lock_resume_admission_for_pause(&self) -> std::sync::MutexGuard<'_, ()> {
        let admission = &self.inner.auto_fit.resume_admission;
        #[cfg(test)]
        {
            let probe = self
                .inner
                .auto_fit
                .admission_probe
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(probe) = probe {
                match admission.try_lock() {
                    Ok(guard) => {
                        let _ = probe.send(false);
                        return guard;
                    }
                    Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                        let _ = probe.send(false);
                        return poisoned.into_inner();
                    }
                    Err(std::sync::TryLockError::WouldBlock) => {
                        let _ = probe.send(true);
                    }
                }
            }
        }
        admission.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn request_auto_fit_toggle(&self) {
        if !self.auto_fit_authorized() || self.shutting_down() {
            return;
        }
        self.enqueue_tray_toggle(|state| {
            if !state.retry_disable {
                state.pending_toggles += 1;
            }
        });
    }

    /// 托盘切换首次摆放体验（本次）：主线程只登记，后台线程预计算桌面缓存。
    pub(crate) fn request_first_placement_toggle(&self) {
        if !self.auto_fit_authorized() || !self.is_auto_fit_dev_enabled() || self.shutting_down() {
            return;
        }
        self.enqueue_tray_toggle(|state| {
            if !state.retry_disable {
                state.pending_first_placement_toggles += 1;
            }
        });
    }

    pub(crate) fn request_disable_retry(&self) {
        // 重试只消费尚未保存的关闭意图。连续点击或旧菜单迟到不能变成开启。
        self.enqueue_tray_toggle(|state| {
            if state.retry_disable && state.pending_toggles == 0 {
                state.pending_toggles = 1;
            }
        });
    }

    /// 托盘暂停/恢复：恢复要推进水位，须等已准入的迁移落库（可能遇数据库忙等），
    /// 所以主线程只登记；登记即封住新窗准入，暂停对新窗的效果不因排队而延后。
    pub(crate) fn request_pause_toggle(&self) {
        if self.shutting_down() {
            return;
        }
        self.enqueue_tray_toggle(|state| state.pending_pause_toggles += 1);
    }

    fn enqueue_tray_toggle(&self, register: impl FnOnce(&mut TrayState)) {
        let mut state = self.lock_tray_state();
        if self.shutting_down() {
            return;
        }
        if state.toggle_worker.is_none() {
            let runtime = self.clone();
            let worker = std::thread::Builder::new()
                .name("auto-fit-toggle".into())
                .spawn(move || runtime.drain_tray_toggles());
            let Ok(worker) = worker else {
                drop(state);
                self.inner
                    .logger
                    .log("auto_fit tray toggle worker unavailable");
                self.refresh_tray();
                return;
            };
            state.toggle_worker = Some(worker);
        }
        register(&mut state);
    }

    /// 暂停与开关维度可交换，先处理暂停以便尽快生效；退出后丢弃未提交的点击。
    fn drain_tray_toggles(&self) {
        enum NextAction {
            Pause,
            AutoFit,
            FirstPlacement,
        }
        loop {
            let next = {
                let mut state = self.lock_tray_state();
                let idle = state.pending_toggles == 0
                    && state.pending_first_placement_toggles == 0
                    && state.pending_pause_toggles == 0;
                if self.shutting_down() {
                    // 交给退出线程辨认待关闭的开关，不在此清空。
                    return;
                }
                if idle {
                    state.toggle_worker.take();
                    return;
                }
                if state.pending_pause_toggles > 0 {
                    NextAction::Pause
                } else if state.pending_toggles > 0 {
                    NextAction::AutoFit
                } else {
                    NextAction::FirstPlacement
                }
            };
            // 不能持托盘锁等 lifecycle 或串行锁；写入收尾和主线程菜单仍可取得托盘快照。
            match next {
                NextAction::Pause => {
                    self.apply_pause_toggle(true);
                }
                NextAction::AutoFit => {
                    self.commit_auto_fit_toggle(true);
                }
                NextAction::FirstPlacement => {
                    self.commit_first_placement_toggle(true);
                }
            }
        }
    }

    fn commit_first_placement_toggle(&self, queued: bool) -> bool {
        let guard = self
            .inner
            .auto_fit
            .lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let exiting = self.shutting_down();
        let next = !self.is_first_placement_enabled();
        let committed = !exiting && self.change_first_placement_locked(next);
        if queued && !exiting {
            self.lock_tray_state().pending_first_placement_toggles -= 1;
        }
        drop(guard);
        if !self.shutting_down() {
            self.refresh_tray();
        }
        committed
    }
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    fn lock_tray_state(&self) -> std::sync::MutexGuard<'_, TrayState> {
        self.inner
            .tray_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// 开关切换与写前末次复核、写入、撤销及提示提交保持原有的原子边界。
    pub(super) fn commit_auto_fit_toggle(&self, queued: bool) -> bool {
        let guard = self
            .inner
            .auto_fit
            .lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let exiting = self.shutting_down();
        let retry = self.lock_tray_state().retry_disable;
        let committed =
            !exiting && self.auto_fit_authorized() && self.toggle_with_preference_locked();
        if queued && !exiting {
            // 在释放生命周期锁前重开新代准入，避免首个观察事件跑在计数清零之前。
            self.lock_tray_state().pending_toggles -= 1;
        }
        drop(guard);
        if !self.shutting_down() {
            let refreshed = self.sync_auto_fit_switch_state();
            // 安装失败仍为关时无快照变化，也须复原原生勾选。退订失败已转关时不重刷。
            if queued && (!committed || retry) && !refreshed {
                self.refresh_tray();
            }
        }
        committed
    }

    fn toggle_with_preference_locked(&self) -> bool {
        use crate::ipc::types::AutoFitOnboarding;
        let enable = !self.is_auto_fit_dev_enabled();
        if self.inner.auto_fit.user_session.get().is_none() {
            return self.change_auto_fit_locked(enable);
        }
        if !enable || self.lock_tray_state().retry_disable {
            self.change_auto_fit_locked(false);
            return self.persist_user_disable();
        }
        let Ok(mut saved) = self.get_settings_ipc() else {
            return false;
        };
        saved.settings.auto_fit_onboarding = AutoFitOnboarding::Enabled;
        self.save_user_switch_locked(saved.settings).is_ok()
    }

    fn persist_user_disable(&self) -> bool {
        let result = self.get_settings_ipc().and_then(|mut response| {
            response.settings.auto_fit_onboarding = crate::ipc::types::AutoFitOnboarding::KeptOff;
            self.save_settings(response.settings)
        });
        self.lock_tray_state().retry_disable = result.is_err();
        result.is_ok()
    }

    /// 退出不重放开关点击。停掉控制线程后，仅补存明确的关闭意图。
    pub(super) fn stop_tray_toggles(&self) {
        let worker = self.lock_tray_state().toggle_worker.take();
        if let Some(worker) = worker {
            let _ = worker.join();
        }
        if self.shutting_down() && self.inner.auto_fit.user_session.get().is_some() {
            let enabled = self.is_auto_fit_dev_enabled();
            let mut state = self.lock_tray_state();
            let save_off = state.retry_disable || (enabled && state.pending_toggles > 0);
            state.pending_toggles = 0;
            state.pending_first_placement_toggles = 0;
            state.pending_pause_toggles = 0;
            drop(state);
            if save_off && !self.persist_user_disable() {
                self.inner
                    .logger
                    .log("auto_fit disable preference not saved on exit");
            }
        }
    }
}
