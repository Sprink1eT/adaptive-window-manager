//! 隔离验收脚手架：临时库 + 策略 + 真实撤销历史 + 观察运行时（镜像生产逻辑）。

use std::path::Path;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use wm_core::auto_fit_policy::{
    AdjustPermission, AppId, AutoFitPolicy, DisplayState, ElevationState, GateSnapshot,
    GeometrySource, IdentityState, InteractionState, ManualGeometryObservation, NewWindowOrigin,
    PreWriteObservation, PrivacyState, RecordOutcome, WaitInteractionState, WindowId,
    WindowValidity,
};
use wm_core::frame_geometry::Rect;
use wm_core::monitor_geometry::{
    absolute_to_stored, convert_stored_geometry, CurrentMonitor, StoredGeometry,
};
use wm_core::undo_history::{Error as UndoError, UndoHistory};
use wm_core::window_write::{classify_readback, ReadbackVerdict};
use wm_store::{ManualGeometry, SettingsStore};
use wm_win::monitor::MonitorInfo;
use wm_win::window_actions::{
    enumerate_monitors, monotonic_ms, probe_identity_gate, restore_snapshot_no_restore,
    snapshot_for_identity, snapshot_monitor_info, write_snapshot_rect_no_restore,
};
use wm_win::window_observation::{
    ObservationConfig, ObservationEvent, ObservationSink, ObservedWindow, WindowObservationRuntime,
};
use wm_win::window_restore::{WindowRestoreLogEntry, WindowRestoreLogger};
use wm_win::window_snapshot::{WindowFrame, WindowIdentity, WindowSnapshot};
use wm_win::window_write::{WindowWriteLogEntry, WindowWriteLogger};

/// 逐窗写入日志（只含混淆标识与矩形，无敏感文本）。
struct PrintWriteLogger;
impl WindowWriteLogger for PrintWriteLogger {
    fn record_window_write(&self, entry: &WindowWriteLogEntry) {
        println!(
            "  write id={} target={:?} outcome={} reason={}",
            entry.window_log_id,
            entry.target,
            entry.outcome.outcome_kind(),
            entry.outcome.reason_code()
        );
    }
}

/// 逐窗恢复日志。
struct PrintRestoreLogger;
impl WindowRestoreLogger for PrintRestoreLogger {
    fn record_window_restore(&self, entry: &WindowRestoreLogEntry) {
        println!(
            "  restore id={} outcome={} reason={}",
            entry.window_log_id,
            if entry.outcome.is_succeeded() {
                "succeeded"
            } else {
                "failed"
            },
            entry.outcome.reason_code()
        );
    }
}

/// 事件转发到主检查线程（观察线程只入队）。
struct ChannelSink {
    tx: Sender<ObservationEvent>,
}
impl ObservationSink for ChannelSink {
    fn on_observation(&self, event: &ObservationEvent) {
        let _ = self.tx.send(event.clone());
    }
}

/// 一次事件处理后的判定结果，供各阶段等待与断言。
/// 字段经 Debug 输出供主管核对，部分不直接读取，故显式允许。
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(super) enum Outcome {
    Adapted {
        target: Rect,
        actual: Option<Rect>,
        elapsed_ms: u64,
    },
    Skipped(String),
    ObservedSkip(String),
    ManualRecorded,
    Ignored,
}

/// 最近一次新窗的脱敏上下文（窗口引用 + 已核实身份）。
#[derive(Clone)]
pub(super) struct LastNew {
    pub(super) window: ObservedWindow,
    pub(super) identity: WindowIdentity,
    pub(super) app_key: Option<String>,
    pub(super) rect: Option<Rect>,
}

/// 隔离验收脚手架：临时库 + 策略 + 真实撤销历史 + 观察运行时。
pub(super) struct Harness {
    pub(super) store: SettingsStore,
    policy: AutoFitPolicy,
    pub(super) undo: UndoHistory<WindowIdentity, WindowSnapshot>,
    dev_enabled: bool,
    generation: u64,
    pub(super) runtime: Option<WindowObservationRuntime>,
    rx: Option<Receiver<ObservationEvent>>,
    tx: Option<Sender<ObservationEvent>>,
    pub(super) prewrite_delay_ms: u64,
    pub(super) writes: usize,
    pub(super) adapt_elapsed: Vec<u64>,
    pub(super) last_new: Option<LastNew>,
    pub(super) last_monitor: Option<MonitorInfo>,
    last_outcome: Option<Outcome>,
}

impl Harness {
    pub(super) fn new(db_path: &Path) -> Self {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).expect("创建隔离临时目录失败");
        }
        Self {
            store: SettingsStore::open(db_path).expect("隔离临时库应打开"),
            policy: AutoFitPolicy::new(30_000).expect("宽限非零必可构造"),
            undo: UndoHistory::default(),
            dev_enabled: false,
            generation: 0,
            runtime: None,
            rx: None,
            tx: None,
            prewrite_delay_ms: 0,
            writes: 0,
            adapt_elapsed: Vec::new(),
            last_new: None,
            last_monitor: None,
            last_outcome: None,
        }
    }

    pub(super) fn start_observation(&mut self) {
        assert!(self.runtime.is_none(), "观察运行时重复启动");
        let (tx, rx) = channel::<ObservationEvent>();
        let sink: Arc<dyn ObservationSink> = Arc::new(ChannelSink { tx: tx.clone() });
        let config = ObservationConfig::for_process(std::process::id());
        let runtime =
            WindowObservationRuntime::new(config, sink).expect("观察运行时应启动（钩子装载）");
        self.runtime = Some(runtime);
        self.rx = Some(rx);
        self.tx = Some(tx);
    }

    pub(super) fn stop_observation(&mut self) -> bool {
        let was_running = self.runtime.is_some();
        if let Some(mut runtime) = self.runtime.take() {
            runtime.shutdown().expect("观察运行时应干净关闭");
            assert!(runtime.is_shutdown());
        }
        self.rx = None;
        self.tx = None;
        was_running
    }

    /// 切换开发开关（镜像生产语义：每次真实切换递增代次，启用时种子策略）。
    pub(super) fn set_dev(&mut self, enabled: bool) {
        if self.dev_enabled == enabled {
            return;
        }
        self.dev_enabled = enabled;
        self.generation = self.generation.saturating_add(1);
        if enabled {
            self.seed_policy();
        }
        println!(
            "  dev_switch enabled={enabled} generation={}",
            self.generation
        );
    }

    /// 以存储快照种子策略缓存（镜像生产装配）。
    fn seed_policy(&mut self) {
        let records = self.store.list_manual_geometry();
        let monitors = enumerate_monitors();
        for record in &records {
            let Some(app_id) = app_id_from_key(&record.app_key) else {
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
            let gate = all_clear_gate(app_id, 1, 0);
            let _ = self
                .policy
                .record_manual_geometry(ManualGeometryObservation {
                    gate,
                    rect: Rect {
                        x,
                        y,
                        width: record.width,
                        height: record.height,
                    },
                    display_state: DisplayState::Normal,
                    source: GeometrySource::ManualCompleted,
                });
        }
    }

    pub(super) fn put_and_seed(&mut self, record: ManualGeometry) {
        self.store
            .put_manual_geometry(&record)
            .expect("种子记录应落库");
        self.seed_policy();
    }

    pub(super) fn can_undo(&self) -> bool {
        self.undo.summary().can_undo
    }

    pub(super) fn undo_last(&mut self) -> bool {
        if self.undo.undo().is_err() {
            return false;
        }
        let mut ok = true;
        loop {
            match self.undo.next_item() {
                Ok((token, _key, snapshot)) => {
                    let snapshot = *snapshot;
                    let outcome = restore_snapshot_no_restore(
                        &snapshot,
                        &PrintWriteLogger,
                        &PrintRestoreLogger,
                    );
                    let succeeded = outcome.is_succeeded();
                    if !succeeded {
                        ok = false;
                    }
                    if self.undo.confirm(&token, succeeded).is_err() {
                        return false;
                    }
                }
                Err(UndoError::RetryRequired) | Err(UndoError::Empty) => break,
                Err(_) => return false,
            }
        }
        ok
    }

    /// 处理一条观察事件并返回判定（镜像生产协调器的两阶段逻辑）。
    fn process(&mut self, event: ObservationEvent) -> Outcome {
        let outcome = match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key,
                gate,
                origin,
                rect,
                appeared_at_ms,
                observed_at_ms,
                ..
            } => {
                let app_key_text = app_key.as_ref().map(|k| k.as_str().to_owned());
                self.last_new = Some(LastNew {
                    window,
                    identity,
                    app_key: app_key_text.clone(),
                    rect,
                });
                if let Ok(snapshot) = snapshot_for_identity(&identity) {
                    if let Ok(info) = snapshot_monitor_info(&snapshot) {
                        self.last_monitor = Some(info);
                    }
                }
                self.process_new_window(
                    window,
                    gate,
                    origin,
                    appeared_at_ms,
                    observed_at_ms,
                    &identity,
                    app_key_text,
                )
            }
            ObservationEvent::ManualMoveSizeEnded {
                identity,
                app_key,
                gate,
                rect,
                display_state,
                source,
                ..
            } => self.process_manual_ended(
                gate,
                &identity,
                app_key.as_ref().map(|k| k.as_str().to_owned()),
                rect,
                display_state,
                source,
            ),
            ObservationEvent::WindowDestroyed { window } => {
                self.policy.forget_window(window.instance_key());
                Outcome::Ignored
            }
            ObservationEvent::Skipped { reason, .. } => {
                Outcome::ObservedSkip(reason.reason_code().to_owned())
            }
            ObservationEvent::GeometryChanged { .. } => Outcome::Ignored,
        };
        self.last_outcome = Some(outcome.clone());
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    fn process_new_window(
        &mut self,
        window: ObservedWindow,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        appeared_at_ms: u64,
        observed_at_ms: u64,
        identity: &WindowIdentity,
        app_key_text: Option<String>,
    ) -> Outcome {
        let observation = wm_core::auto_fit_policy::DiscoveryObservation {
            gate,
            origin,
            switch_enabled: self.dev_enabled,
            switch_generation: self.generation,
            appeared_at_ms,
            observed_at_ms,
        };
        let (candidate, _discovery_target) = match self.policy.discover_new_window(observation) {
            wm_core::auto_fit_policy::DiscoveryDecision::Skip { reason } => {
                return Outcome::Skipped(reason.code().to_owned());
            }
            wm_core::auto_fit_policy::DiscoveryDecision::Propose {
                candidate,
                target_rect,
            } => (candidate, target_rect),
        };
        // 人工冲突模式可选延迟（仅 --manual-drag 等待期验证用），其余零延迟。
        if self.prewrite_delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(self.prewrite_delay_ms));
        }
        // 写前探针现查全套门禁（与发现期独立判定）。
        let probe = probe_identity_gate(identity, &[]);
        let (fresh_gate, probe_display) = match &probe {
            Ok(p) => (
                GateSnapshot {
                    app_id: p.app_id,
                    window_id: gate.window_id,
                    window_generation: gate.window_generation,
                    identity: IdentityState::Verified,
                    validity: WindowValidity::Valid,
                    privacy: PrivacyState::NotPrivate,
                    elevation: ElevationState::NotElevated,
                    permission: AdjustPermission::Allowed,
                    interaction: InteractionState::Idle,
                },
                Some(p.display_state),
            ),
            Err(reason) => {
                let mut g = gate;
                g.identity = IdentityState::Unknown;
                println!("  probe skipped reason={}", reason.reason_code());
                (g, None)
            }
        };
        let wait_state = self
            .runtime
            .as_ref()
            .and_then(|rt| rt.wait_interaction_state(&window).ok())
            .unwrap_or(WaitInteractionState::Unknown);
        let decision = self.policy.verify_before_write(
            candidate,
            PreWriteObservation {
                gate: fresh_gate,
                wait_interaction: wait_state,
                switch_enabled: self.dev_enabled,
                switch_generation: self.generation,
                now_ms: monotonic_ms(),
            },
        );
        if let wm_core::auto_fit_policy::PreWriteDecision::Skip { reason } = decision {
            return Outcome::Skipped(reason.code().to_owned());
        }
        // 显示器换算（现查存储 + 在线枚举）。
        let record = app_key_text
            .as_deref()
            .and_then(|key| self.store.get_manual_geometry(key));
        let target = match self.convert(&record) {
            Ok(rect) => rect,
            Err(code) => return Outcome::Skipped(code.to_owned()),
        };
        if probe_display != Some(DisplayState::Normal) {
            return Outcome::Skipped("non_normal_state".to_owned());
        }
        let snapshot = match snapshot_for_identity(identity) {
            Ok(s) => s,
            Err(_) => return Outcome::Skipped("identity_unverifiable".to_owned()),
        };
        if snapshot.state != wm_win::window_snapshot::WindowState::Normal {
            return Outcome::Skipped("non_normal_state".to_owned());
        }
        // 自写保护先行：本次几何变化归程序性，绝不冒充手动。
        if let Some(runtime) = self.runtime.as_ref() {
            let _ = runtime.mark_programmatic_write(&window);
        }
        let token = match self.undo.begin() {
            Ok(t) => t,
            Err(_) => return Outcome::Skipped("undo_busy".to_owned()),
        };
        if self
            .undo
            .record(&token, snapshot.identity, snapshot)
            .is_err()
        {
            let _ = self.undo.cancel(&token);
            return Outcome::Skipped("undo_record_failed".to_owned());
        }
        let outcome = write_snapshot_rect_no_restore(&snapshot, target, &PrintWriteLogger);
        let affected = outcome.counts_as_affected();
        if affected {
            self.writes += 1;
            let _ = self.undo.commit(&token, &[snapshot.identity]);
        } else {
            let _ = self.undo.cancel(&token);
        }
        let elapsed_ms = monotonic_ms().saturating_sub(appeared_at_ms);
        self.adapt_elapsed.push(elapsed_ms);
        println!(
            "  adapted target={target:?} actual={:?} elapsed_ms={elapsed_ms} (100ms target {} )",
            outcome.actual(),
            if elapsed_ms < 100 { "met" } else { "MISSED" }
        );
        Outcome::Adapted {
            target,
            actual: outcome.actual(),
            elapsed_ms,
        }
    }

    fn convert(&self, record: &Option<ManualGeometry>) -> Result<Rect, &'static str> {
        let Some(record) = record else {
            return Err("no_cached_geometry");
        };
        let current: Vec<CurrentMonitor> = enumerate_monitors()
            .into_iter()
            .map(|m| CurrentMonitor {
                monitor_key: m.monitor_key,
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

    #[allow(clippy::too_many_arguments)]
    fn process_manual_ended(
        &mut self,
        gate: GateSnapshot,
        identity: &WindowIdentity,
        app_key_text: Option<String>,
        rect: Option<Rect>,
        display_state: DisplayState,
        source: GeometrySource,
    ) -> Outcome {
        let skip = |code: &str| Outcome::Skipped(code.to_owned());
        match source {
            GeometrySource::ManualCompleted => {}
            GeometrySource::AutoFit => return skip("geometry_from_auto_fit"),
            GeometrySource::UndoRestore => return skip("geometry_from_undo"),
            GeometrySource::Programmatic => return skip("geometry_from_programmatic"),
            GeometrySource::ManualInProgress => return skip("manual_interaction_in_progress"),
            GeometrySource::Unknown => return skip("geometry_source_unknown"),
        }
        let Some(rect) = rect else {
            return skip("missing_geometry");
        };
        if display_state != DisplayState::Normal {
            return skip("non_normal_display_state");
        }
        let Ok(snapshot) = snapshot_for_identity(identity) else {
            return skip("identity_unverifiable");
        };
        let Ok(monitor) = snapshot_monitor_info(&snapshot) else {
            return skip("monitor_unverifiable");
        };
        let Some(dpi) = monitor.dpi else {
            return skip("dpi_unverifiable");
        };
        let Some(stored) = absolute_to_stored(rect, monitor.work_area, dpi) else {
            return skip("invalid_geometry");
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
        if self.store.put_manual_geometry(&record).is_err() {
            return skip("store_failed");
        }
        match self
            .policy
            .record_manual_geometry(ManualGeometryObservation {
                gate,
                rect,
                display_state,
                source,
            }) {
            RecordOutcome::Recorded { .. } => Outcome::ManualRecorded,
            RecordOutcome::Rejected { reason } => Outcome::Skipped(reason.code().to_owned()),
        }
    }

    /// 等待符合谓词的处理结果；期间事件全部经同一处理链。
    pub(super) fn wait_outcome(
        &mut self,
        timeout: Duration,
        what: &str,
        pred: impl Fn(&Outcome) -> bool,
    ) -> Outcome {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "等待「{what}」超时");
            let event = self
                .rx
                .as_ref()
                .expect("观察通道未启动")
                .recv_timeout(remaining)
                .unwrap_or_else(|e| panic!("等待「{what}」通道异常: {e:?}"));
            let outcome = self.process(event);
            if pred(&outcome) {
                return outcome;
            }
        }
    }

    pub(super) fn drain_quiet(&mut self, quiet: Duration) {
        loop {
            let rx = match self.rx.as_ref() {
                Some(rx) => rx,
                None => return,
            };
            match rx.recv_timeout(quiet) {
                Ok(event) => {
                    let _ = self.process(event);
                }
                Err(_) => return,
            }
        }
    }
}

fn all_clear_gate(app_id: AppId, window_raw: u64, generation: u64) -> GateSnapshot {
    GateSnapshot {
        app_id,
        window_id: WindowId::new(window_raw).expect("示例 WindowId"),
        window_generation: generation,
        identity: IdentityState::Verified,
        validity: WindowValidity::Valid,
        privacy: PrivacyState::NotPrivate,
        elevation: ElevationState::NotElevated,
        permission: AdjustPermission::Allowed,
        interaction: InteractionState::Idle,
    }
}

fn app_id_from_key(key: &str) -> Option<AppId> {
    let raw = u64::from_str_radix(key.get(4..20)?, 16).ok()?;
    Some(AppId::new(raw).unwrap_or_else(|| AppId::new(1).expect("1 必为有效 AppId")))
}

/// 可见矩形现查（供断言回读与预期一致）。
pub(super) fn visible_of(identity: &WindowIdentity) -> Option<Rect> {
    snapshot_for_identity(identity)
        .ok()
        .and_then(|snap| match snap.frame {
            WindowFrame::Current(frame) => Some(frame.visible),
            WindowFrame::Minimized { .. } => None,
        })
}

pub(super) fn within(actual: Option<Rect>, expected: Rect) -> bool {
    actual.is_some_and(|a| classify_readback(expected, a) == ReadbackVerdict::WithinTolerance)
}
