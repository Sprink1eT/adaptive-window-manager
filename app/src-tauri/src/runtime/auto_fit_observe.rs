//! 生产观察生命周期（#168）：启用时建事件工作线程 + 观察运行时，
//! 事件在工作线程串行分发到自动适配两阶段逻辑；停用只退订观察。
//! 本模块仅 Windows 编译（`mod.rs` 门控），类型均为生产具体类型。

mod placement;

use wm_core::auto_fit_policy::WaitInteractionState;

use super::auto_fit::{AutoFitObservationHandle, ObservationTap, OutcomeTap};
use super::production::AcceptanceGuard;
use super::AppRuntime;
use std::sync::{Arc, Weak};
use wm_core::manual_preference::PreferenceTolerance;
use wm_win::window_observation::{
    ManualPreferenceSession, ObservationConfig, ObservationSink, ObservedWindow,
    PendingManualSample,
};
type ObserverFactory = dyn Fn(
        ObservationConfig,
        Arc<dyn ObservationSink>,
    ) -> Result<Box<dyn super::auto_fit::AutoFitObservationHandle>, String>
    + Send
    + Sync;

/// 通道汇：观察线程只入队并旁路审计、立即返回，绝不阻塞消息泵。
#[cfg(windows)]
pub(super) struct SourcedObservation {
    generation: u64,
    event: wm_win::window_observation::ObservationEvent,
    sample: Option<PendingManualSample>,
}

#[cfg(windows)]
struct ObservationChannelSink {
    tx: Weak<std::sync::mpsc::Sender<SourcedObservation>>,
    generation: u64,
    tap: Option<ObservationTap>,
    acceptance_guard: Option<Arc<dyn AcceptanceGuard>>,
}

#[cfg(windows)]
impl wm_win::window_observation::ObservationSink for ObservationChannelSink {
    fn on_observation(&self, event: &wm_win::window_observation::ObservationEvent) {
        self.enqueue(event, None);
    }

    fn on_manual_sample(
        &self,
        event: &wm_win::window_observation::ObservationEvent,
        sample: PendingManualSample,
    ) {
        self.enqueue(event, Some(sample));
    }
}

impl ObservationChannelSink {
    fn enqueue(
        &self,
        event: &wm_win::window_observation::ObservationEvent,
        sample: Option<PendingManualSample>,
    ) {
        let admitted = self
            .acceptance_guard
            .as_ref()
            .is_none_or(|guard| guard.admit(event));
        if let Some(tap) = &self.tap {
            tap(event);
        }
        if !admitted {
            return;
        }
        let Some(tx) = self.tx.upgrade() else {
            return;
        };
        let _ = tx.send(SourcedObservation {
            generation: self.generation,
            event: event.clone(),
            sample,
        });
    }
}

/// 生产观察生命周期：启用时建工作线程+观察运行时，事件串行处理。
#[cfg(windows)]
impl AppRuntime<super::ProductionWindowBackend, super::RealStore> {
    /// 显式启用开发开关并启动观察（默认关闭；验收演示模式拒绝）。
    pub fn enable_auto_fit_dev(&self) -> bool {
        self.set_auto_fit_dev_enabled(true)
    }

    /// 仅供已有观察器的本地调用方，不能启动观察。与其它同步命令一样禁止在钩子回调内调用。
    pub fn start_manual_preferences(
        &self,
        window: ObservedWindow,
        tolerance: PreferenceTolerance,
    ) -> Option<ManualPreferenceSession> {
        let _dispatch = self.begin_observation(self.auto_fit_switch().1)?;
        self.inner
            .auto_fit
            .observation
            .lock()
            .ok()?
            .as_ref()?
            .start_preferences(window, tolerance)
    }

    /// 只捕获弱引用，避免运行时与安装回调形成循环。
    pub(super) fn bind_observer(
        &self,
        factory: Box<ObserverFactory>,
        acceptance_guard: Option<Arc<dyn AcceptanceGuard>>,
    ) {
        let weak = std::sync::Arc::downgrade(&self.inner);
        assert!(self
            .inner
            .auto_fit
            .install
            .set(Box::new(move |generation| {
                weak.upgrade().is_some_and(|inner| {
                    Self { inner }.install_observer(generation, &*factory, acceptance_guard.clone())
                })
            }))
            .is_ok());
    }

    fn install_observer(
        &self,
        generation: u64,
        factory: &ObserverFactory,
        acceptance_guard: Option<Arc<dyn AcceptanceGuard>>,
    ) -> bool {
        // 隐私名单 Fail-Closed（P1-1）：读取失败则回退开关为关闭、拒绝启动观察。
        let Some(local_only) = self.auto_fit_local_only() else {
            return false;
        };
        // 安装失败时丢弃临时队列，不启动空转线程。已有工作线程跨开关复用。
        let existing = self
            .inner
            .auto_fit
            .worker_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (tx, rx) = match existing {
            Some(tx) => (tx, None),
            None => {
                let (tx, rx) = std::sync::mpsc::channel();
                (Arc::new(tx), Some(rx))
            }
        };
        let tap = match self.inner.auto_fit.observation_tap.lock() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let config = wm_win::window_observation::ObservationConfig {
            watched_process_id: self.auto_fit_watched_pid().unwrap_or(0),
            learn_manual_preferences: self.uses_desktop_placement(),
            local_only_apps: local_only,
            ..wm_win::window_observation::ObservationConfig::default()
        };
        let sink: std::sync::Arc<dyn wm_win::window_observation::ObservationSink> =
            std::sync::Arc::new(ObservationChannelSink {
                tx: Arc::downgrade(&tx),
                tap,
                generation,
                acceptance_guard,
            });
        match factory(config, sink) {
            Ok(mut runtime) => {
                if let Some(rx) = rx {
                    if !self.start_auto_fit_worker(tx, rx) {
                        let _ = runtime.shutdown();
                        return false;
                    }
                }
                let mut slot = match self.inner.auto_fit.observation.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                *slot = Some(runtime);
                drop(slot);
                // 新观察器从序号 1 重新分配，旧实例登记不能污染新来源。
                *self
                    .inner
                    .auto_fit
                    .policy
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) =
                    wm_core::auto_fit_policy::AutoFitPolicy::new(super::auto_fit::GRACE_PERIOD_MS)
                        .expect("宽限非零");
                true
            }
            Err(error) => {
                self.inner
                    .logger
                    .log(&format!("auto_fit observation start failed reason={error}"));
                false
            }
        }
    }

    /// 仅限非 UI 调用者同步取得切换结果；主线程必须走 request_auto_fit_toggle。
    /// 托盘「自动适配新窗口」勾选项切换（#170）：未授权恒拒（菜单本就不露面，
    /// 直调同样不绕过）；开启走完整启用链（种子 + 观察），关闭停观察。
    /// 切换只影响未来新窗资格：关后在途候选由写前复核的开关代次自然跳过，
    /// 重开不追溯既有窗口，不动撤销栈与已发提示的撤销权。
    #[allow(dead_code)]
    pub fn toggle_auto_fit_from_tray(&self) -> bool {
        self.commit_auto_fit_toggle(false)
    }

    /// 关闭开发开关并停观察（工作线程保留待重开，停机时统一收敛）。
    #[allow(dead_code)]
    pub fn disable_auto_fit_dev(&self) {
        self.set_auto_fit_dev_enabled(false);
    }

    fn start_auto_fit_worker(
        &self,
        tx: Arc<std::sync::mpsc::Sender<SourcedObservation>>,
        rx: std::sync::mpsc::Receiver<SourcedObservation>,
    ) -> bool {
        let runtime = self.clone();
        let Ok(worker) = std::thread::Builder::new().spawn(move || {
            let mut desktop = placement::DesktopPlacement::default();
            while let Some(event) = desktop.next_observation(&runtime, &rx) {
                runtime.handle_observation_event(
                    event.generation,
                    &event.event,
                    event.sample,
                    &desktop,
                );
            }
        }) else {
            self.inner
                .logger
                .log("auto_fit observation skipped reason=worker_unavailable");
            return false;
        };
        *self
            .inner
            .auto_fit
            .worker
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(worker);
        *self
            .inner
            .auto_fit
            .worker_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(tx);
        true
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
    fn handle_observation_event(
        &self,
        source_generation: u64,
        event: &wm_win::window_observation::ObservationEvent,
        sample: Option<PendingManualSample>,
        desktop: &placement::DesktopPlacement,
    ) {
        use wm_win::window_observation::ObservationEvent;
        let Some(dispatch) = self.begin_observation(source_generation) else {
            return;
        };
        match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key,
                gate,
                origin,
                appeared_at_ms,
                observed_at_ms,
                rect,
                work_area,
                display_state,
                ..
            } => {
                if self.uses_desktop_placement() {
                    if self
                        .migrate_observed_key(
                            source_generation,
                            gate.window_id.raw(),
                            *appeared_at_ms,
                            app_key.as_ref().map(|key| key.as_str()),
                            app_key.as_ref().and_then(|key| key.legacy_path_key()),
                        )
                        .is_none()
                    {
                        return;
                    }
                    let input = placement::NewWindow {
                        identity,
                        gate: *gate,
                        origin: *origin,
                        source_generation,
                        appeared_at_ms: *appeared_at_ms,
                        observed_at_ms: *observed_at_ms,
                        native: *rect,
                        work_area: *work_area,
                        display: *display_state,
                    };
                    let pending = self.discover_desktop_placement(desktop, &input);
                    drop(dispatch);
                    if let Some((pending, plan)) = pending {
                        self.write_desktop_placement(pending, &plan, window);
                    }
                    return;
                }
                // #232：包应用首次以新键出现时先迁同一进程当下路径键的旧记录。
                let pending = self.auto_fit_discover_observed(
                    source_generation,
                    *gate,
                    *origin,
                    (*appeared_at_ms, *observed_at_ms),
                    *identity,
                    app_key.as_ref().map(|key| key.as_str().to_owned()),
                    app_key.as_ref().and_then(|key| key.legacy_path_key()),
                );
                if let Some(pending) = pending {
                    // 不在此标记自写保护（P1-2）：标记移至写前全部复核通过之后，
                    // 跳过窗口不得污染随后真实手拖的来源归类。
                    drop(dispatch);
                    self.prewrite_observed(pending, window);
                }
            }
            ObservationEvent::ManualMoveSizeEnded {
                identity,
                app_key,
                gate,
                rect,
                display_state,
                source,
                started_at_ms,
                ..
            } => {
                let monitor = self.auto_fit_on_manual_ended(
                    *gate,
                    identity,
                    app_key.as_ref().map(|key| key.as_str().to_owned()),
                    *rect,
                    *display_state,
                    *source,
                    *started_at_ms,
                );
                if let (Some(_), Some(actual)) = (&monitor, rect) {
                    self.observe_layout_adjustment(*identity, *started_at_ms, *actual);
                }
                if let Some(sample) = sample {
                    let preference = sample.finish_verified(
                        monitor
                            .as_ref()
                            .and_then(|m| Some((m.monitor_key.as_str(), m.work_area, m.dpi?))),
                    );
                    if self.uses_desktop_placement() {
                        *self
                            .inner
                            .auto_fit
                            .placement_preference
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = preference;
                    }
                }
            }
            ObservationEvent::WindowDestroyed { window } => {
                // 观察器和选窗器有独立代次空间，不能只凭 HWND 将修正归给重建的窗口。
                self.inner.groups.end_tracking();
                self.auto_fit_on_destroyed(window.instance_key());
            }
            ObservationEvent::Skipped { window, reason } => {
                let serial = window.map(|w| w.window_id.raw()).unwrap_or(0);
                self.inner.logger.log(&format!(
                    "auto_fit observed_skipped window={serial} reason={}",
                    reason.reason_code()
                ));
            }
            ObservationEvent::GeometryChanged {
                observed_at_ms,
                identity,
                rect,
                source,
                ..
            } => {
                if let Some(identity) = identity {
                    self.inner.groups.observe_layout_change(
                        *identity,
                        *rect,
                        *source,
                        *observed_at_ms,
                    );
                }
            }
        }
    }

    /// 发现期通过后紧随写前复核；自写保护仅在全部复核通过后由观察线程标记。
    fn prewrite_observed(
        &self,
        pending: super::auto_fit::discover::PendingAutoFit<super::ProductionWindowBackend>,
        window: &wm_win::window_observation::ObservedWindow,
    ) {
        self.auto_fit_prewrite_checked(
            pending,
            || self.auto_fit_wait_state(window),
            |_| self.mark_observed_idle(window),
        );
    }

    fn mark_observed_idle(&self, window: &ObservedWindow) -> Option<impl FnOnce(bool) + use<>> {
        let slot = self.inner.auto_fit.observation.lock().ok()?;
        let mark = slot.as_ref()?.mark_if_idle(window)?;
        Some(move |will_write| {
            if will_write {
                mark.keep();
            }
        })
    }
}

#[cfg(windows)]
impl AutoFitObservationHandle for wm_win::window_observation::WindowObservationRuntime {
    fn start_preferences(
        &self,
        window: ObservedWindow,
        tolerance: PreferenceTolerance,
    ) -> Option<ManualPreferenceSession> {
        self.start_preferences(window, tolerance).ok().flatten()
    }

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
    fn mark_if_idle(
        &self,
        window: &wm_win::window_observation::ObservedWindow,
    ) -> Option<wm_win::window_observation::PendingFitWriteMark> {
        self.mark_if_idle(window).ok().flatten()
    }
    fn mark_programmatic_identity(
        &self,
        identity: &wm_win::window_snapshot::WindowIdentity,
    ) -> bool {
        self.mark_programmatic_by_identity(identity)
            .unwrap_or(false)
    }
}
