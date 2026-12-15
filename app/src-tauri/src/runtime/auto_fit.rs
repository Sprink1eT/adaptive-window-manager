//! 新窗自动适配协调器（#168 / ADR 0007/0008）：开发开关默认关闭、
//! 发现期登记、写前复核、显示器换算、不还原写入与真实撤销的接线层。
//!
//! 不变量：开关关闭时绝不写窗/不入撤销栈/不报成功；显式启用只处理
//! 其后新窗，启用时种子基线登记的已有窗永不追溯；暂停只叠加关闭、
//! 绝不绕过开发开关。平台细节全经 `WindowBackend` 扩展面，Fake 可测。

use std::sync::Mutex;

use wm_core::auto_fit_policy::{
    AdjustPermission, AppId, AutoFitPolicy, Candidate, DiscoveryObservation, DisplayState,
    ElevationState, GateSnapshot, IdentityState, InteractionState, ManualGeometryObservation,
    NewWindowOrigin, PreWriteObservation, PrivacyState, RecordOutcome, WaitInteractionState,
    WindowId, WindowInstance, WindowValidity,
};
use wm_core::frame_geometry::Rect;
use wm_core::monitor_geometry::{
    absolute_to_stored, convert_stored_geometry, CurrentMonitor, PlacementSkip, StoredGeometry,
};
use wm_store::ManualGeometry;

use crate::ipc::error::IpcError;
use crate::ipc::types::UndoState;

use super::demo_actions::{MonitorRt, WindowBackend};
use super::logging::{format_rect, sanitize_code};
use super::{store_error_kind, AppRuntime, LaunchMode, StorePort};

/// 候选宽限（毫秒）：发现与写前复核须在此时窗内完成，正常路径为毫秒级。
const GRACE_PERIOD_MS: u64 = 30_000;
/// `SW_SHOWNORMAL`：写前快照必须普通态，否则直接跳过（禁 `SW_RESTORE`）。
const SHOW_CMD_NORMAL: u32 = 1;

/// 开发开关状态：与托盘暂停、正式用户偏好严格分离，重启回默认关闭。
#[derive(Clone, Copy)]
pub(super) struct DevSwitch {
    enabled: bool,
    generation: u64,
}

/// 自动适配共享状态：开关、策略与（Windows）观察/工作线程槽位。
pub struct AutoFitState {
    pub(super) switch: Mutex<DevSwitch>,
    pub(super) policy: Mutex<AutoFitPolicy>,
    #[cfg(windows)]
    pub(super) observation: Mutex<Option<Box<dyn AutoFitObservationHandle>>>,
    #[cfg(windows)]
    pub(super) worker_tx:
        Mutex<Option<std::sync::mpsc::Sender<wm_win::window_observation::ObservationEvent>>>,
    #[cfg(windows)]
    pub(super) worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Default for AutoFitState {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoFitState {
    pub fn new() -> Self {
        Self {
            switch: Mutex::new(DevSwitch {
                enabled: false,
                generation: 0,
            }),
            policy: Mutex::new(AutoFitPolicy::new(GRACE_PERIOD_MS).expect("宽限非零必可构造")),
            #[cfg(windows)]
            observation: Mutex::new(None),
            #[cfg(windows)]
            worker_tx: Mutex::new(None),
            #[cfg(windows)]
            worker: Mutex::new(None),
        }
    }
}

/// 观察运行时句柄抽象（生产实现包 `WindowObservationRuntime`）。
#[cfg(windows)]
pub(crate) trait AutoFitObservationHandle: Send {
    fn shutdown(&mut self) -> Result<(), String>;
    fn wait_state(
        &self,
        window: &wm_win::window_observation::ObservedWindow,
    ) -> WaitInteractionState;
    /// 本进程即将程序性写入前登记保护窗（观察层据此归类来源）。
    fn mark_programmatic(&self, window: &wm_win::window_observation::ObservedWindow) -> bool;
}

#[cfg(windows)]
impl AutoFitObservationHandle for wm_win::window_observation::WindowObservationRuntime {
    fn shutdown(&mut self) -> Result<(), String> {
        self.shutdown().map_err(|e| e.to_string())
    }
    fn wait_state(
        &self,
        window: &wm_win::window_observation::ObservedWindow,
    ) -> WaitInteractionState {
        self.wait_interaction_state(window)
            .unwrap_or(WaitInteractionState::Unknown)
    }
    fn mark_programmatic(&self, window: &wm_win::window_observation::ObservedWindow) -> bool {
        self.mark_programmatic_write(window).unwrap_or(false)
    }
}

/// 记录指纹：发现期与写前各读一次存储记录比对，变化即放弃旧候选。
type ManualFingerprint = (i32, i32, i32, i32, i32, String);

fn fingerprint(record: &ManualGeometry) -> ManualFingerprint {
    (
        record.offset_x,
        record.offset_y,
        record.width,
        record.height,
        record.dpi,
        record.monitor_key.clone(),
    )
}

/// 发现期通过后待写上下文（候选只能经写前复核消费一次）。
pub(crate) struct PendingAutoFit<B: WindowBackend> {
    candidate: Candidate,
    gate: GateSnapshot,
    identity: B::Identity,
    app_key_text: Option<String>,
    appeared_at_ms: u64,
    record_fingerprint: Option<ManualFingerprint>,
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 当前开关快照：返回 (有效启用, 代次)；有效 = 开发开且未暂停。
    fn auto_fit_switch(&self) -> (bool, u64) {
        let (enabled, generation) = {
            let guard = match self.inner.auto_fit.switch.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            (guard.enabled, guard.generation)
        };
        (enabled && !self.auto_fit_paused(), generation)
    }

    /// 开发开关原始态（不含暂停叠加），供诊断与测试。
    pub fn is_auto_fit_dev_enabled(&self) -> bool {
        match self.inner.auto_fit.switch.lock() {
            Ok(guard) => guard.enabled,
            Err(poisoned) => poisoned.into_inner().enabled,
        }
    }

    /// 显式切换开发开关（默认关闭；验收演示模式拒绝启用）。
    /// 每次真实切换递增代次；启用时以存储快照种子策略缓存。
    pub fn set_auto_fit_dev_enabled(&self, enabled: bool) -> bool {
        if enabled && self.inner.mode == LaunchMode::AcceptanceDemo {
            self.inner
                .logger
                .log("auto_fit dev switch refused reason=acceptance_demo_mode");
            return false;
        }
        let generation = {
            let mut guard = match self.inner.auto_fit.switch.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if guard.enabled == enabled {
                return true;
            }
            guard.enabled = enabled;
            guard.generation = guard.generation.saturating_add(1);
            guard.generation
        };
        if enabled {
            self.seed_auto_fit_policy();
        }
        self.inner.logger.log(&format!(
            "auto_fit dev switch enabled={enabled} generation={generation}"
        ));
        true
    }

    /// 启动种子：以存储内存快照预热策略缓存（目标rect仅供策略命中，
    /// 真正写入几何在写前由显示器换算重算，见 `auto_fit_prewrite`）。
    fn seed_auto_fit_policy(&self) {
        let records = self.inner.store.list_manual_geometry();
        if records.is_empty() {
            return;
        }
        let monitors = self.inner.windows.enumerate_monitors();
        let mut policy = match self.inner.auto_fit.policy.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        for record in &records {
            let Some(app_id) = app_id_from_key_text(&record.app_key) else {
                continue;
            };
            let origin = monitors
                .iter()
                .find(|m| m.monitor_key == record.monitor_key)
                .map(|m| (m.work_area.x, m.work_area.y))
                .unwrap_or((0, 0));
            let (Ok(x), Ok(y)) = (
                i32::try_from(i64::from(origin.0) + i64::from(record.offset_x)),
                i32::try_from(i64::from(origin.1) + i64::from(record.offset_y)),
            ) else {
                continue;
            };
            let gate = GateSnapshot {
                app_id,
                window_id: WindowId::new(1).expect("1 必为有效 WindowId"),
                window_generation: 0,
                identity: IdentityState::Verified,
                validity: WindowValidity::Valid,
                privacy: PrivacyState::NotPrivate,
                elevation: ElevationState::NotElevated,
                permission: AdjustPermission::Allowed,
                interaction: InteractionState::Idle,
            };
            let _ = policy.record_manual_geometry(ManualGeometryObservation {
                gate,
                rect: Rect {
                    x,
                    y,
                    width: record.width,
                    height: record.height,
                },
                display_state: DisplayState::Normal,
                source: wm_core::auto_fit_policy::GeometrySource::ManualCompleted,
            });
        }
    }

    /// 发现期：登记窗口实例并判定；通过返回待写上下文（须紧随写前复核）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn auto_fit_discover(
        &self,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        appeared_at_ms: u64,
        observed_at_ms: u64,
        identity: B::Identity,
        app_key_text: Option<String>,
    ) -> Option<PendingAutoFit<B>> {
        let serial = gate.window_id.raw();
        let (effective, generation) = self.auto_fit_switch();
        let observation = DiscoveryObservation {
            gate,
            origin,
            switch_enabled: effective,
            switch_generation: generation,
            appeared_at_ms,
            observed_at_ms,
        };
        let decision = {
            let mut policy = match self.inner.auto_fit.policy.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            policy.discover_new_window(observation)
        };
        use wm_core::auto_fit_policy::DiscoveryDecision;
        match decision {
            DiscoveryDecision::Skip { reason } => {
                self.inner.logger.log(&format!(
                    "auto_fit skipped window={serial} reason={}",
                    reason.code()
                ));
                None
            }
            DiscoveryDecision::Propose { candidate, .. } => {
                let record_fingerprint = app_key_text
                    .as_deref()
                    .and_then(|key| self.inner.store.get_manual_geometry(key))
                    .map(|record| fingerprint(&record));
                Some(PendingAutoFit {
                    candidate,
                    gate,
                    identity,
                    app_key_text,
                    appeared_at_ms,
                    record_fingerprint,
                })
            }
        }
    }

    /// 写前入撤销待决组并登记原快照；失败记日志返回 `None`（绝不裸写）。
    fn auto_fit_begin_pending(
        &self,
        identity: &B::Identity,
        snapshot: &B::Snapshot,
        serial: u64,
    ) -> Option<(wm_core::undo_history::Token, String)> {
        let mut undo = self.lock_undo();
        let token = match undo.begin() {
            Ok(t) => t,
            Err(_) => {
                self.inner.logger.log(&format!(
                    "auto_fit skipped window={serial} reason=undo_busy"
                ));
                return None;
            }
        };
        match undo.record(&token, identity.clone(), snapshot.clone()) {
            Ok(id) => Some((token, id)),
            Err(_) => {
                let _ = undo.finish_fit(&token, identity, false);
                self.inner.logger.log(&format!(
                    "auto_fit skipped window={serial} reason=undo_record_failed"
                ));
                None
            }
        }
    }

    /// 写前复核并写入：探针+换算+策略批准三重通过才动窗，入撤销栈，
    /// 全程脱敏日志（序列号、毫秒、矩形、稳定码；零标题/路径/句柄）。
    pub(crate) fn auto_fit_prewrite(
        &self,
        pending: PendingAutoFit<B>,
        wait_interaction: WaitInteractionState,
    ) {
        let serial = pending.gate.window_id.raw();
        let local_only = self.inner.store.get_local_only_apps().unwrap_or_default();
        // 写前探针与几何换算在策略锁外完成（平台调用不持锁）。
        let probe = self
            .inner
            .windows
            .probe_auto_fit(&pending.identity, &local_only);
        let (fresh_gate, probe_display) = match &probe {
            Ok(p) => (
                GateSnapshot {
                    app_id: p.app_id,
                    window_id: pending.gate.window_id,
                    window_generation: pending.gate.window_generation,
                    identity: IdentityState::Verified,
                    validity: WindowValidity::Valid,
                    privacy: PrivacyState::NotPrivate,
                    elevation: ElevationState::NotElevated,
                    permission: AdjustPermission::Allowed,
                    interaction: InteractionState::Idle,
                },
                Some(p.display_state),
            ),
            Err(code) => {
                self.inner.logger.log(&format!(
                    "auto_fit probe skipped window={serial} reason={}",
                    sanitize_code(code)
                ));
                let mut gate = pending.gate;
                gate.identity = IdentityState::Unknown;
                (gate, None)
            }
        };
        let record_now = pending
            .app_key_text
            .as_deref()
            .and_then(|key| self.inner.store.get_manual_geometry(key));
        let converted = convert_record(
            record_now.as_ref(),
            &self.inner.windows.enumerate_monitors(),
        );
        let (effective, generation) = self.auto_fit_switch();
        let decision = {
            let mut policy = match self.inner.auto_fit.policy.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            policy.verify_before_write(
                pending.candidate,
                PreWriteObservation {
                    gate: fresh_gate,
                    wait_interaction,
                    switch_enabled: effective,
                    switch_generation: generation,
                    now_ms: self.inner.windows.tick_ms(),
                },
            )
        };
        use wm_core::auto_fit_policy::PreWriteDecision;
        let target = match decision {
            PreWriteDecision::Skip { reason } => {
                self.inner.logger.log(&format!(
                    "auto_fit skipped window={serial} reason={}",
                    reason.code()
                ));
                return;
            }
            PreWriteDecision::Approved { .. } => match converted {
                Ok(rect) => rect,
                Err(code) => {
                    self.inner
                        .logger
                        .log(&format!("auto_fit skipped window={serial} reason={code}"));
                    return;
                }
            },
        };
        // 存储记录在发现后被改写则放弃（与策略修订双重防线）。
        let now_fingerprint = record_now.as_ref().map(fingerprint);
        if now_fingerprint != pending.record_fingerprint {
            self.inner.logger.log(&format!(
                "auto_fit skipped window={serial} reason=cache_changed"
            ));
            return;
        }
        // 非普通态绝不走 SW_RESTORE：最大化/最小化在探针层已可判，直接跳过。
        if probe_display != Some(DisplayState::Normal) {
            self.inner.logger.log(&format!(
                "auto_fit skipped window={serial} reason=non_normal_state"
            ));
            return;
        }
        let Some(snapshot) = self.inner.windows.snapshot_by_identity(&pending.identity) else {
            self.inner.logger.log(&format!(
                "auto_fit skipped window={serial} reason=identity_unverifiable"
            ));
            return;
        };
        let info = self.inner.windows.snapshot_info(&snapshot);
        if info.pre_visible.is_none() || info.show_cmd != SHOW_CMD_NORMAL {
            self.inner.logger.log(&format!(
                "auto_fit skipped window={serial} reason=non_normal_state"
            ));
            return;
        }
        // 写前入撤销待决组；忙时拒绝动窗（绝不裸写）。
        let identity = self.inner.windows.identity_of(&snapshot);
        let Some((token, window_id)) = self.auto_fit_begin_pending(&identity, &snapshot, serial)
        else {
            return;
        };
        let outcome = self
            .inner
            .windows
            .write_snapshot_no_restore(&snapshot, target);
        let state = {
            let mut undo = self.lock_undo();
            if let Err(error) = undo.finish_fit(&token, &identity, outcome.counts_as_affected) {
                self.inner.logger.log(&format!(
                    "auto_fit undo finish failed window={window_id} error={error:?}"
                ));
            }
            undo.undo_state()
        };
        self.emit_undo_state(&state);
        let elapsed_ms = self
            .inner
            .windows
            .tick_ms()
            .saturating_sub(pending.appeared_at_ms);
        self.inner.logger.log(&format!(
            "auto_fit window={serial} window_id={window_id} elapsed_ms={elapsed_ms} pre_visible={} show_cmd={} target={} actual={} outcome={} reason={}",
            format_rect(info.pre_visible),
            info.show_cmd,
            format_rect(Some(target)),
            format_rect(outcome.actual),
            sanitize_code(&outcome.outcome_kind),
            sanitize_code(&outcome.reason_code)
        ));
    }

    /// 手动调整结束：校验通过才写库并更新策略缓存；自动/撤销几何绝不入缓存。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn auto_fit_on_manual_ended(
        &self,
        gate: GateSnapshot,
        identity: &B::Identity,
        app_key_text: Option<String>,
        rect: Option<Rect>,
        display_state: DisplayState,
        source: wm_core::auto_fit_policy::GeometrySource,
    ) {
        let serial = gate.window_id.raw();
        let skip = |reason: &str| {
            self.inner.logger.log(&format!(
                "auto_fit manual_record skipped window={serial} reason={reason}"
            ));
        };
        // 来源门先于写库：自动适配/撤销/程序性几何绝不入缓存（#168 红线）。
        match source {
            wm_core::auto_fit_policy::GeometrySource::ManualCompleted => {}
            wm_core::auto_fit_policy::GeometrySource::ManualInProgress => {
                return skip("manual_interaction_in_progress");
            }
            wm_core::auto_fit_policy::GeometrySource::AutoFit => {
                return skip("geometry_from_auto_fit");
            }
            wm_core::auto_fit_policy::GeometrySource::UndoRestore => {
                return skip("geometry_from_undo");
            }
            wm_core::auto_fit_policy::GeometrySource::Programmatic => {
                return skip("geometry_from_programmatic");
            }
            wm_core::auto_fit_policy::GeometrySource::Unknown => {
                return skip("geometry_source_unknown");
            }
        }
        let Some(rect) = rect else {
            return skip("missing_geometry");
        };
        if display_state != DisplayState::Normal {
            return skip("non_normal_display_state");
        }
        let Some(snapshot) = self.inner.windows.snapshot_by_identity(identity) else {
            return skip("identity_unverifiable");
        };
        let Some(monitor) = self.inner.windows.monitor_of_snapshot(&snapshot) else {
            return skip("monitor_unverifiable");
        };
        let Some(dpi) = monitor.dpi else {
            return skip("dpi_unverifiable");
        };
        let Some(stored) = absolute_to_stored(rect, monitor.work_area, dpi) else {
            return skip(PlacementSkip::InvalidGeometry.code());
        };
        let Some(app_key) = app_key_text else {
            return skip("unverified_app_key");
        };
        let record = ManualGeometry {
            app_key,
            offset_x: stored.offset_x,
            offset_y: stored.offset_y,
            width: stored.width,
            height: stored.height,
            dpi: stored.record_dpi,
            monitor_key: monitor.monitor_key,
        };
        if let Err(error) = self.inner.store.put_manual_geometry(&record) {
            self.inner.logger.log(&format!(
                "auto_fit manual_record skipped window={serial} reason=store_failed error={}",
                store_error_kind(&error)
            ));
            return;
        }
        let outcome = {
            let mut policy = match self.inner.auto_fit.policy.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            policy.record_manual_geometry(ManualGeometryObservation {
                gate,
                rect,
                display_state,
                source,
            })
        };
        match outcome {
            RecordOutcome::Recorded { cache_revision } => {
                self.inner.logger.log(&format!(
                    "auto_fit manual_recorded window={serial} revision={cache_revision}"
                ));
            }
            RecordOutcome::Rejected { reason } => {
                self.inner.logger.log(&format!(
                    "auto_fit manual_record skipped window={serial} reason={}",
                    reason.code()
                ));
            }
        }
    }

    /// 窗口销毁：撤下策略登记（观察层种子仍保证重开不追溯）。
    pub(crate) fn auto_fit_on_destroyed(&self, window: WindowInstance) {
        let mut policy = match self.inner.auto_fit.policy.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        policy.forget_window(window);
    }

    /// 自动适配撤销：走不还原恢复循环，逐次还原原位置/尺寸。
    /// 提示界面接线属后续单（#170），本单仅提供运行时入口并由单测覆盖。
    #[allow(dead_code)]
    pub fn execute_auto_fit_undo_last(&self) -> Result<UndoState, IpcError> {
        let state = {
            let mut undo = self.lock_undo();
            undo.begin_undo()?
        };
        self.emit_undo_state(&state);
        self.run_restore_loop(state, true)
    }
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// 退出收敛：关开关、停观察、停工作线程（幂等，由 `shutdown` 调用）。
    pub(crate) fn stop_auto_fit_local(&self) {
        {
            let mut guard = match self.inner.auto_fit.switch.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.enabled = false;
            guard.generation = guard.generation.saturating_add(1);
        }
        #[cfg(windows)]
        {
            let mut slot = match self.inner.auto_fit.observation.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if let Some(mut handle) = slot.take() {
                let _ = handle.shutdown();
            }
            drop(slot);
            let tx = match self.inner.auto_fit.worker_tx.lock() {
                Ok(mut g) => g.take(),
                Err(poisoned) => poisoned.into_inner().take(),
            };
            drop(tx);
            let worker = match self.inner.auto_fit.worker.lock() {
                Ok(mut g) => g.take(),
                Err(poisoned) => poisoned.into_inner().take(),
            };
            if let Some(handle) = worker {
                let _ = handle.join();
            }
        }
    }
}

/// 把存储记录换算到当前显示器；无记录返回无缓存码。
fn convert_record(
    record: Option<&ManualGeometry>,
    monitors: &[MonitorRt],
) -> Result<Rect, &'static str> {
    let Some(record) = record else {
        return Err("no_cached_geometry");
    };
    let current: Vec<CurrentMonitor> = monitors
        .iter()
        .map(|m| CurrentMonitor {
            monitor_key: m.monitor_key.clone(),
            work_area: m.work_area,
            dpi: m.dpi,
        })
        .collect();
    convert_stored_geometry(
        StoredGeometry {
            offset_x: record.offset_x,
            offset_y: record.offset_y,
            width: record.width,
            height: record.height,
            record_dpi: record.dpi,
        },
        &record.monitor_key,
        &current,
    )
    .map_err(|skip| skip.code())
}

/// 由不透明应用键文本取数值 `AppId`（与 `wm-win` 的 `AppKey::app_id` 同口径）。
fn app_id_from_key_text(key: &str) -> Option<AppId> {
    let raw = u64::from_str_radix(key.get(4..20)?, 16).ok()?;
    Some(AppId::new(raw).unwrap_or_else(|| AppId::new(1).expect("1 必为有效 AppId")))
}
