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
    refresh: Option<Arc<dyn Fn() + Send + Sync>>,
    pending_toggles: usize,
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

    /// 当前是否存在可暂停功能：验收模式活跃热键，或已授权的自动适配（#170）。
    ///
    /// 普通启动未授权时恒为假，暂停菜单没有作用对象（M1 行为不变）；
    /// 授权后自动适配本身就是可暂停功能，即使开关关闭，暂停维度仍需
    /// 可切换可辨识（组合态 false/true），故授权即计入、不看开关值。
    pub fn has_pauseable_feature(&self) -> bool {
        if self.auto_fit_authorized() && self.inner.mode == LaunchMode::Normal {
            return true;
        }
        if self.inner.mode != LaunchMode::AcceptanceDemo {
            return false;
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

    /// 组装一次托盘刷新快照（输入面 + 自动适配维度同源同刻）。
    pub fn tray_refresh_snapshot(&self) -> TrayRefreshSnapshot {
        TrayRefreshSnapshot {
            inputs: self.tray_inputs(),
            auto_fit_checked: self.auto_fit_tray_checked(),
        }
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
                LaunchMode::Normal => self.auto_fit_authorized(),
                LaunchMode::AcceptanceDemo => demo_has_hotkeys,
            },
            paused,
            can_undo: self.lock_undo().undo_state().can_undo,
        }
    }

    /// CREATE 和恢复共用单调时钟。边界同毫秒无法证明先后，保守跳过。
    pub(super) fn eligible_since_resume(&self, appeared_at_ms: u64) -> bool {
        let state = self
            .inner
            .tray_state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // 点击关后立刻封住尚未准入的写入，不让队列等待变成旧代偷跑窗口。
        state.pending_toggles == 0
            && !state.paused
            && state.resume_after_ms.is_none_or(|end| appeared_at_ms > end)
            && !self.shutting_down()
    }

    /// 在托盘状态锁内复核新窗资格并执行 `commit`：恢复水位只在同一把锁下推进，
    /// 因此“资格检查 + 持久化副作用”与暂停/恢复串行，不会跨越水位。
    /// 锁序：lifecycle → tray_state（叶子）；`commit` 内只允许短时存储读写，
    /// 不得再取 lifecycle、policy 或撤销锁，也不得等待窗口后端。
    pub(super) fn with_eligible_since_resume<R>(
        &self,
        appeared_at_ms: u64,
        commit: impl FnOnce() -> R,
    ) -> Option<R> {
        let state = self
            .inner
            .tray_state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let eligible = state.pending_toggles == 0
            && !state.paused
            && state.resume_after_ms.is_none_or(|end| appeared_at_ms > end)
            && !self.shutting_down();
        let result = eligible.then(commit);
        drop(state);
        result
    }

    /// 切换暂停/恢复：先让热键后端真正切换，成功才更新内存标志。
    ///
    /// 后端先行是为了避免状态撕裂——若先改内存再调后端失败，托盘
    /// 会显示已暂停但热键仍在分发。无可暂停功能时安全无操作并返回
    /// `false`，不记切换日志、不触发刷新。
    pub fn toggle_pause(&self) -> bool {
        if !self.has_pauseable_feature() {
            return false;
        }
        let transition = self
            .inner
            .auto_fit
            .pause_transition
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.shutting_down() {
            return false;
        }
        let next = !self.paused_state();
        if self.inner.hotkeys.set_paused(next).is_err() {
            self.inner.logger.log("tray pause toggle failed");
            return false;
        }
        {
            let mut guard = match self.inner.tray_state.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            // 暂停仍接收手调和销毁事件；恢复只接受此刻之后的 CREATE。
            if !next {
                guard.resume_after_ms = Some(self.inner.windows.tick_ms());
            }
            guard.paused = next;
        }
        drop(transition);
        self.inner
            .logger
            .log(&format!("tray pause toggled paused={next}"));
        // 暂停只影响未来适配资格：同步快照维度但不改开关、不动已发提示。
        if !self.sync_auto_fit_switch_state() {
            self.refresh_tray();
        }
        true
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
impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    pub(crate) fn request_auto_fit_toggle(&self) {
        if !self.auto_fit_authorized() || self.shutting_down() {
            return;
        }
        let mut state = self.lock_tray_state();
        if self.shutting_down() {
            return;
        }
        if state.toggle_worker.is_none() {
            let runtime = self.clone();
            let worker = std::thread::Builder::new()
                .name("auto-fit-toggle".into())
                .spawn(move || runtime.drain_auto_fit_toggles());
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
        state.pending_toggles += 1;
    }

    fn drain_auto_fit_toggles(&self) {
        loop {
            {
                let mut state = self.lock_tray_state();
                if state.pending_toggles == 0 || self.shutting_down() {
                    state.pending_toggles = 0;
                    state.toggle_worker.take();
                    return;
                }
            }
            // 不能持托盘锁等 lifecycle；写入收尾和主线程菜单仍可取得托盘快照。
            self.commit_auto_fit_toggle(true);
        }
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
        let committed = !self.shutting_down()
            && self.auto_fit_authorized()
            && self.change_auto_fit_locked(!self.is_auto_fit_dev_enabled());
        if queued {
            // 在释放生命周期锁前重开新代准入，避免首个观察事件跑在计数清零之前。
            self.lock_tray_state().pending_toggles -= 1;
        }
        drop(guard);
        if !self.shutting_down() {
            let refreshed = self.sync_auto_fit_switch_state();
            // 安装失败仍为关时无快照变化，也须复原原生勾选。退订失败已转关时不重刷。
            if queued && !committed && !refreshed {
                self.refresh_tray();
            }
        }
        committed
    }

    /// 退出标记已经拦住新请求。不得持任何锁 join，也不重放未提交的点击。
    pub(super) fn stop_tray_toggles(&self) {
        let worker = self.lock_tray_state().toggle_worker.take();
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}
