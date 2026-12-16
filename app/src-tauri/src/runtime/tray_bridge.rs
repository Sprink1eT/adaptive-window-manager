//! 托盘运行时联动（任务 84c）：暂停状态、托盘输入快照与撤销投递。
//!
//! 本模块只维护运行时侧状态并发出输入快照：真正的托盘菜单/图标
//! 操作必须回到主线程执行（见 `crate::tray` 的线程边界说明），所以
//! 这里仅保存一个轻量刷新回调，由回调把快照投递到主线程刷新。

use std::sync::Arc;

use wm_core::tray::{TrayLaunchMode, TrayRuntimeInputs};

use super::demo_actions::WindowBackend;
use super::{AppRuntime, LaunchMode, StorePort};

/// 托盘刷新回调：收到输入快照后负责回到主线程更新托盘呈现。
pub type TrayRefreshCallback = Arc<dyn Fn(TrayRuntimeInputs) + Send + Sync>;

/// 托盘桥状态：暂停标志与刷新回调同锁一处，避免快照出现半旧半新。
#[derive(Default)]
pub struct TrayState {
    paused: bool,
    refresh: Option<TrayRefreshCallback>,
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// 注入托盘刷新回调（Tauri 句柄与图标就绪后调用一次）。
    pub fn set_tray_refresh_callback(&self, callback: TrayRefreshCallback) {
        let mut state = match self.inner.tray_state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.refresh = Some(callback);
    }

    /// 当前是否存在可暂停功能：仅验收模式且有活跃注册热键时才为真。
    ///
    /// 普通启动恒为假（不注册任何热键，暂停菜单没有作用对象）；活跃
    /// 热键被全部解绑或启动全部被占用跳过时同样为假，避免出现一个
    /// 点了没有任何效果的「暂停」按钮。
    pub fn has_pauseable_feature(&self) -> bool {
        if self.inner.mode != LaunchMode::AcceptanceDemo {
            return false;
        }
        match self.inner.hotkeys.active_registered() {
            Ok(active) => !active.is_empty(),
            Err(_) => false,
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

    /// 托盘呈现所需的运行期输入快照（菜单显隐的唯一依据）。
    pub fn tray_inputs(&self) -> TrayRuntimeInputs {
        TrayRuntimeInputs {
            mode: match self.inner.mode {
                LaunchMode::Normal => TrayLaunchMode::Normal,
                LaunchMode::AcceptanceDemo => TrayLaunchMode::AcceptanceDemo,
            },
            has_pauseable_feature: self.has_pauseable_feature(),
            paused: self.paused_state(),
            can_undo: self.lock_undo().undo_state().can_undo,
        }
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
            .lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if *self
            .inner
            .shutdown_done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
        {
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
            guard.paused = next;
        }
        let success = !self.is_auto_fit_dev_enabled() || self.change_auto_fit_locked(true, true);
        if !success {
            self.inner
                .logger
                .log("auto_fit pause transition failed switch=off");
        }
        drop(transition);
        self.inner
            .logger
            .log(&format!("tray pause toggled paused={next}"));
        self.refresh_tray();
        success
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
            callback(self.tray_inputs());
        }
    }
}
