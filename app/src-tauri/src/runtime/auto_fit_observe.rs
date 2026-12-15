//! 生产观察生命周期（#168）：启用时建事件工作线程 + 观察运行时，
//! 事件在工作线程串行分发到自动适配两阶段逻辑；停用只退订观察。
//! 本模块仅 Windows 编译（`mod.rs` 门控），类型均为生产具体类型。

use wm_core::auto_fit_policy::WaitInteractionState;

use super::{AppRuntime, StorePort};

/// 通道汇：观察线程只入队、立即返回，绝不阻塞消息泵。
#[cfg(windows)]
struct ObservationChannelSink {
    tx: std::sync::mpsc::Sender<wm_win::window_observation::ObservationEvent>,
}

#[cfg(windows)]
impl wm_win::window_observation::ObservationSink for ObservationChannelSink {
    fn on_observation(&self, event: &wm_win::window_observation::ObservationEvent) {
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
        let local_only = self.inner.store.get_local_only_apps().unwrap_or_default();
        let config = wm_win::window_observation::ObservationConfig {
            watched_process_id: 0,
            local_only_apps: local_only,
            ..wm_win::window_observation::ObservationConfig::default()
        };
        let sink: std::sync::Arc<dyn wm_win::window_observation::ObservationSink> =
            std::sync::Arc::new(ObservationChannelSink { tx });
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

    /// 关闭开发开关并停观察（工作线程保留待重开，停机时统一收敛）。
    /// 开关界面接线属后续单（#170），本单由环境入口与单测覆盖。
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

    /// 自写保护登记（观察线程命令通道）；无运行时返回 false。
    fn auto_fit_mark_programmatic(
        &self,
        window: &wm_win::window_observation::ObservedWindow,
    ) -> bool {
        let slot = match self.inner.auto_fit.observation.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        match slot.as_ref() {
            Some(handle) => handle.mark_programmatic(window),
            None => false,
        }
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
                    // 写入前先登记自写保护：观察层把本次几何变化归程序性，
                    // 与等待期交互查询走同一命令通道，串行无竞态。
                    let _ = self.auto_fit_mark_programmatic(window);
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
