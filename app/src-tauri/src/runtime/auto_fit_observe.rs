//! 生产观察生命周期（#168）：启用时建事件工作线程 + 观察运行时，
//! 事件在工作线程串行分发到自动适配两阶段逻辑；停用只退订观察。
//! 本模块仅 Windows 编译（`mod.rs` 门控），类型均为生产具体类型。

use wm_core::auto_fit_policy::WaitInteractionState;

use super::auto_fit::{AutoFitObservationHandle, ObservationTap, OutcomeTap};
use super::AppRuntime;

/// 通道汇：观察线程只入队并旁路审计、立即返回，绝不阻塞消息泵。
#[cfg(windows)]
struct ObservationChannelSink {
    tx: std::sync::mpsc::Sender<wm_win::window_observation::ObservationEvent>,
    tap: Option<ObservationTap>,
}

#[cfg(windows)]
impl wm_win::window_observation::ObservationSink for ObservationChannelSink {
    fn on_observation(&self, event: &wm_win::window_observation::ObservationEvent) {
        if let Some(tap) = &self.tap {
            tap(event);
        }
        let _ = self.tx.send(event.clone());
    }
}

/// 生产观察生命周期：启用时建工作线程+观察运行时，事件串行处理。
#[cfg(windows)]
impl AppRuntime<super::ProductionWindowBackend, super::RealStore> {
    /// 显式启用开发开关并启动观察（默认关闭；验收演示模式拒绝）。
    pub fn enable_auto_fit_dev(&self) -> bool {
        {
            let slot = match self.inner.auto_fit.observation.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if slot.is_some() && self.is_auto_fit_dev_enabled() {
                return true;
            }
        }
        if !self.set_auto_fit_dev_enabled(true) {
            return false;
        }
        self.ensure_auto_fit_worker();
        let tx = match self.inner.auto_fit.worker_tx.lock() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let Some(tx) = tx else {
            self.inner
                .logger
                .log("auto_fit observation skipped reason=worker_unavailable");
            self.set_auto_fit_dev_enabled(false);
            return false;
        };
        // 隐私名单 Fail-Closed（P1-1）：读取失败则回退开关为关闭、拒绝启动观察。
        let Some(local_only) = self.auto_fit_local_only() else {
            self.set_auto_fit_dev_enabled(false);
            return false;
        };
        let tap = match self.inner.auto_fit.observation_tap.lock() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let config = wm_win::window_observation::ObservationConfig {
            watched_process_id: self.auto_fit_watched_pid().unwrap_or(0),
            local_only_apps: local_only,
            ..wm_win::window_observation::ObservationConfig::default()
        };
        let sink: std::sync::Arc<dyn wm_win::window_observation::ObservationSink> =
            std::sync::Arc::new(ObservationChannelSink { tx, tap });
        match wm_win::window_observation::WindowObservationRuntime::new(config, sink) {
            Ok(runtime) => {
                let mut slot = match self.inner.auto_fit.observation.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                *slot = Some(Box::new(runtime));
                true
            }
            Err(error) => {
                self.inner
                    .logger
                    .log(&format!("auto_fit observation start failed reason={error}"));
                self.set_auto_fit_dev_enabled(false);
                false
            }
        }
    }

    /// 托盘「自动适配新窗口」勾选项切换（#170）：未授权恒拒（菜单本就不露面，
    /// 直调同样不绕过）；开启走完整启用链（种子 + 观察），关闭停观察。
    /// 切换只影响未来新窗资格：关后在途候选由写前复核的开关代次自然跳过，
    /// 重开不追溯既有窗口，不动撤销栈与已发提示的撤销权。
    #[allow(dead_code)]
    pub fn toggle_auto_fit_from_tray(&self) -> bool {
        if !self.auto_fit_authorized() {
            self.inner
                .logger
                .log("auto_fit tray toggle refused reason=unauthorized");
            return false;
        }
        if self.is_auto_fit_dev_enabled() {
            self.disable_auto_fit_dev();
            true
        } else {
            self.enable_auto_fit_dev()
        }
    }

    /// 关闭开发开关并停观察（工作线程保留待重开，停机时统一收敛）。
    #[allow(dead_code)]
    pub fn disable_auto_fit_dev(&self) {
        self.set_auto_fit_dev_enabled(false);
        let mut handle = match self.inner.auto_fit.observation.lock() {
            Ok(mut g) => g.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(mut handle) = handle.take() {
            if let Err(error) = handle.shutdown() {
                self.inner.logger.log(&format!(
                    "auto_fit observation shutdown failed reason={error}"
                ));
            }
        }
    }

    /// 拉起事件工作线程（幂等）：串行处理观察事件，锁外做平台调用。
    fn ensure_auto_fit_worker(&self) {
        let mut slot = match self.inner.auto_fit.worker.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if slot.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let runtime = self.clone();
        *slot = Some(std::thread::spawn(move || {
            while let Ok(event) = rx.recv() {
                runtime.handle_observation_event(&event);
            }
        }));
        let mut tx_slot = match self.inner.auto_fit.worker_tx.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *tx_slot = Some(tx);
    }

    /// 验收装配：注入只读审计旁路（观察事件 + 判定结果），绝不参与判定。
    pub fn set_auto_fit_audit_taps(
        &self,
        observation_tap: Option<ObservationTap>,
        outcome_tap: Option<OutcomeTap>,
    ) {
        let mut slot = match self.inner.auto_fit.observation_tap.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *slot = observation_tap;
        drop(slot);
        let mut slot = match self.inner.auto_fit.outcome_tap.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *slot = outcome_tap;
    }

    /// 验收装配：写前复核前固定延迟（毫秒；仅人工等待期冲突验证用，默认 0）。
    pub fn set_auto_fit_prewrite_delay_ms(&self, delay_ms: u64) {
        let mut guard = match self.inner.auto_fit.prewrite_delay_ms.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = delay_ms;
    }

    /// 等待期交互现查（观察线程命令通道）；无运行时按未知失败关闭。
    fn auto_fit_wait_state(
        &self,
        window: &wm_win::window_observation::ObservedWindow,
    ) -> WaitInteractionState {
        let slot = match self.inner.auto_fit.observation.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        match slot.as_ref() {
            Some(handle) => handle.wait_state(window),
            None => WaitInteractionState::Unknown,
        }
    }

    /// 一条观察事件的分发：新窗两阶段、手调记录、销毁清理、跳过记账。
    fn handle_observation_event(&self, event: &wm_win::window_observation::ObservationEvent) {
        use wm_win::window_observation::ObservationEvent;
        match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key,
                gate,
                origin,
                appeared_at_ms,
                observed_at_ms,
                ..
            } => {
                let pending = self.auto_fit_discover(
                    *gate,
                    *origin,
                    *appeared_at_ms,
                    *observed_at_ms,
                    *identity,
                    app_key.as_ref().map(|key| key.as_str().to_owned()),
                );
                if let Some(pending) = pending {
                    // 不在此标记自写保护（P1-2）：标记移至写前全部复核通过之后，
                    // 跳过窗口不得污染随后真实手拖的来源归类。
                    let wait = self.auto_fit_wait_state(window);
                    self.auto_fit_prewrite(pending, wait);
                }
            }
            ObservationEvent::ManualMoveSizeEnded {
                identity,
                app_key,
                gate,
                rect,
                display_state,
                source,
                ..
            } => {
                self.auto_fit_on_manual_ended(
                    *gate,
                    identity,
                    app_key.as_ref().map(|key| key.as_str().to_owned()),
                    *rect,
                    *display_state,
                    *source,
                );
            }
            ObservationEvent::WindowDestroyed { window } => {
                self.auto_fit_on_destroyed(window.instance_key());
            }
            ObservationEvent::Skipped { window, reason } => {
                let serial = window.map(|w| w.window_id.raw()).unwrap_or(0);
                self.inner.logger.log(&format!(
                    "auto_fit observed_skipped window={serial} reason={}",
                    reason.reason_code()
                ));
            }
            ObservationEvent::GeometryChanged { .. } => {}
        }
    }
}

#[cfg(windows)]
impl AutoFitObservationHandle for wm_win::window_observation::WindowObservationRuntime {
    fn shutdown(&mut self) -> Result<(), String> {
        self.shutdown().map_err(|e| e.to_string())
    }
    fn wait_state(
        &self,
        window: &wm_win::window_observation::ObservedWindow,
    ) -> wm_core::auto_fit_policy::WaitInteractionState {
        self.wait_interaction_state(window)
            .unwrap_or(wm_core::auto_fit_policy::WaitInteractionState::Unknown)
    }
    fn mark_programmatic_identity(
        &self,
        identity: &wm_win::window_snapshot::WindowIdentity,
    ) -> bool {
        self.mark_programmatic_by_identity(identity)
            .unwrap_or(false)
    }
}
