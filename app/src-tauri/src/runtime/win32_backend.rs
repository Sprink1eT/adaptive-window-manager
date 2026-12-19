//! 生产后端（仅 Windows）：83a 热键运行时与 83c 窗口门面的适配。
//!
//! 本文件是 `app/src-tauri` 里唯一接触真实 Win32 运行时类型的地方：
//! 上层只见 `WindowBackend`/`HotkeyControl` 抽象与快照类型，裸句柄
//! 永远留在 `wm-win::window_actions` 门面内部。

use std::sync::{Arc, Mutex};

use wm_core::frame_geometry::Rect;
use wm_win::elevation::ElevationCheck;
use wm_win::hotkey::{
    HotkeyEventCallback, HotkeyLogEntry, HotkeyLogger, HotkeyRuntimeError, RebindOutcome,
    StartupSkipReason, Win32HotkeyRuntime, ERROR_HOTKEY_ALREADY_REGISTERED,
};
use wm_win::process_privacy::PrivacyCheckVerdict;
use wm_win::window_actions::{
    check_snapshot_elevation, check_snapshot_privacy, enumerate_monitors as win_enumerate_monitors,
    first_show_position_safe, is_current_thread_pm_v2, monotonic_ms as win_monotonic_ms,
    probe_first_show_identity_gate, probe_identity_gate, restore_snapshot as restore_window,
    restore_snapshot_no_restore as win_restore_no_restore, snapshot_error_code,
    snapshot_for_identity, snapshot_foreground_window, snapshot_monitor_info, snapshot_work_area,
    write_snapshot_rect, write_snapshot_rect_no_restore, ForegroundSnapshotResult,
};
use wm_win::window_restore::{RestoreOutcome, WindowRestoreLogEntry, WindowRestoreLogger};
use wm_win::window_snapshot::{WindowFrame, WindowIdentity, WindowSnapshot};
use wm_win::window_write::{WindowWriteLogEntry, WindowWriteLogger, WriteRejectReason};

use super::demo_actions::{
    AutoFitProbeError, AutoFitProbeRt, ElevationRt, FirstShowClaimError, FirstShowWrite,
    ForegroundRt, MonitorRt, PrivacyRt, RestoreSummary, SnapshotInfo, WindowBackend, WriteSummary,
};
use super::hotkeys::{
    HotkeyControl, HotkeyControlError, RebindOutcomeRt, SkippedHotkeyRt, StartupReportRt,
};
use super::logging::{format_rect, RuntimeLogger};
use super::production::{AcceptanceGuard, AcceptanceWrite};
use wm_core::hotkey::BindingTable;

/// 生产窗口后端：全部经门面函数，日志器把逐窗条目转成匿名行。
/// 观察槽与自动适配状态共享：自写保护标记经此槽转发到观察运行时。
pub struct Win32WindowBackend {
    logger: Arc<dyn RuntimeLogger>,
    observation: super::auto_fit::ObservationSlot,
    acceptance_guard: Option<Arc<dyn AcceptanceGuard>>,
}

impl Win32WindowBackend {
    pub(crate) fn new(
        logger: Arc<dyn RuntimeLogger>,
        observation: super::auto_fit::ObservationSlot,
        acceptance_guard: Option<Arc<dyn AcceptanceGuard>>,
    ) -> Self {
        Self {
            logger,
            observation,
            acceptance_guard,
        }
    }
}

struct WriteLogAdapter<'a>(
    Arc<dyn RuntimeLogger>,
    Option<(&'a dyn AcceptanceGuard, AcceptanceWrite)>,
    Option<(FirstShowWrite<'a>, &'a WindowSnapshot)>,
);

impl WindowWriteLogger for WriteLogAdapter<'_> {
    fn before_position_attempt(&self, identity: &WindowIdentity) -> bool {
        self.1
            .is_none_or(|(guard, operation)| guard.before_position_attempt(operation, identity))
    }

    fn before_auto_fit_position(
        &self,
        _identity: &WindowIdentity,
    ) -> Result<(), WriteRejectReason> {
        let Some((first_show, expected)) = &self.2 else {
            return Ok(());
        };
        if !first_show_position_safe(expected) {
            return Err(WriteRejectReason::FirstShowInteraction);
        }
        if !(first_show.eligible)() {
            return Err(WriteRejectReason::StaleObservationSource);
        }
        if !wm_core::auto_fit_policy::within_first_show_deadline(
            first_show.visible_at,
            win_monotonic_ms(),
        ) {
            return Err(WriteRejectReason::FirstShowDeadline);
        }
        Ok(())
    }

    fn claim_auto_fit_position(&self, now_ms: u64) -> Result<(), WriteRejectReason> {
        let Some((show, _)) = &self.2 else {
            return Ok(());
        };
        show.claim_at(now_ms).map_err(|reason| match reason {
            FirstShowClaimError::Deadline => WriteRejectReason::FirstShowDeadline,
            FirstShowClaimError::Interaction => WriteRejectReason::FirstShowInteraction,
        })
    }

    fn record_window_write(&self, entry: &WindowWriteLogEntry) {
        self.0.log(&format!(
            "window write id={} target={} actual={} outcome={} reason={}",
            entry.window_log_id,
            format_rect(Some(entry.target)),
            format_rect(entry.actual),
            entry.outcome.outcome_kind(),
            entry.outcome.reason_code()
        ));
    }
}

struct RestoreLogAdapter(Arc<dyn RuntimeLogger>);

impl WindowRestoreLogger for RestoreLogAdapter {
    fn record_window_restore(&self, entry: &WindowRestoreLogEntry) {
        self.0.log(&format!(
            "window restore id={} target_state={:?} target_visible={} outcome={} reason={}",
            entry.window_log_id,
            entry.target_state,
            format_rect(entry.target_visible),
            if entry.outcome.is_succeeded() {
                "succeeded"
            } else {
                "failed"
            },
            entry.outcome.reason_code()
        ));
    }
}

impl WindowBackend for Win32WindowBackend {
    type Identity = WindowIdentity;
    type Snapshot = WindowSnapshot;

    fn is_pm_v2(&self) -> bool {
        is_current_thread_pm_v2()
    }

    fn snapshot_foreground(&self) -> ForegroundRt<Self::Snapshot> {
        match snapshot_foreground_window() {
            ForegroundSnapshotResult::Captured(snapshot) => ForegroundRt::Captured(snapshot),
            ForegroundSnapshotResult::NoForeground => ForegroundRt::NoForeground,
            ForegroundSnapshotResult::SelfProcess => ForegroundRt::SelfProcess,
            ForegroundSnapshotResult::Error(error) => {
                ForegroundRt::Error(snapshot_error_code(&error).to_owned())
            }
        }
    }

    fn identity_of(&self, snapshot: &Self::Snapshot) -> Self::Identity {
        snapshot.identity
    }

    fn snapshot_info(&self, snapshot: &Self::Snapshot) -> SnapshotInfo {
        let pre_visible = match snapshot.frame {
            WindowFrame::Current(frame) => Some(frame.visible),
            WindowFrame::Minimized { .. } => None,
        };
        SnapshotInfo {
            pre_visible,
            show_cmd: snapshot.placement.show_cmd,
        }
    }

    fn check_privacy(&self, snapshot: &Self::Snapshot, local_only: &[String]) -> PrivacyRt {
        match check_snapshot_privacy(snapshot, local_only) {
            PrivacyCheckVerdict::Allowed => PrivacyRt::Allowed,
            PrivacyCheckVerdict::SkippedPrivacyApp => PrivacyRt::SkippedPrivacyApp,
            PrivacyCheckVerdict::RefusedUnverifiable { reason_code } => {
                PrivacyRt::RefusedUnverifiable {
                    reason_code: reason_code.to_owned(),
                }
            }
        }
    }

    fn check_elevation(&self, snapshot: &Self::Snapshot) -> ElevationRt {
        match check_snapshot_elevation(snapshot) {
            ElevationCheck::Writable => ElevationRt::Writable,
            ElevationCheck::BlockedByUipi { .. } => ElevationRt::Blocked {
                reason_code: "blocked_by_uipi".to_owned(),
            },
            ElevationCheck::AccessDenied { .. } => ElevationRt::Blocked {
                reason_code: "access_denied".to_owned(),
            },
            ElevationCheck::ProcessGone => ElevationRt::Blocked {
                reason_code: "process_gone".to_owned(),
            },
            ElevationCheck::QueryFailed { .. } => ElevationRt::Blocked {
                reason_code: "query_failed".to_owned(),
            },
        }
    }

    fn work_area(&self, snapshot: &Self::Snapshot) -> Result<Rect, String> {
        snapshot_work_area(snapshot).map_err(|error| error.reason_code().to_owned())
    }

    fn write_snapshot(&self, snapshot: &Self::Snapshot, target: Rect) -> WriteSummary {
        if self.acceptance_guard.is_some() {
            return WriteSummary {
                counts_as_affected: false,
                outcome_kind: "rejected".to_owned(),
                reason_code: "acceptance_guard".to_owned(),
                actual: None,
            };
        }
        let adapter = WriteLogAdapter(self.logger.clone(), None, None);
        let outcome = write_snapshot_rect(snapshot, target, &adapter);
        WriteSummary {
            counts_as_affected: outcome.counts_as_affected(),
            outcome_kind: outcome.outcome_kind().to_owned(),
            reason_code: outcome.reason_code().to_owned(),
            actual: outcome.actual(),
        }
    }

    fn restore_snapshot(&self, snapshot: &Self::Snapshot) -> RestoreSummary {
        if self.acceptance_guard.is_some() {
            return RestoreSummary {
                succeeded: false,
                reason_code: "acceptance_guard".to_owned(),
            };
        }
        let write_adapter = WriteLogAdapter(self.logger.clone(), None, None);
        let restore_adapter = RestoreLogAdapter(self.logger.clone());
        let outcome: RestoreOutcome = restore_window(snapshot, &write_adapter, &restore_adapter);
        RestoreSummary {
            succeeded: outcome.is_succeeded(),
            reason_code: outcome.reason_code().to_owned(),
        }
    }

    fn snapshot_by_identity(&self, identity: &Self::Identity) -> Option<Self::Snapshot> {
        snapshot_for_identity(identity).ok()
    }

    fn probe_auto_fit(
        &self,
        identity: &Self::Identity,
        local_only: &[String],
        first_show: bool,
    ) -> Result<AutoFitProbeRt, AutoFitProbeError> {
        let probe = if first_show {
            probe_first_show_identity_gate(identity, local_only)
        } else {
            probe_identity_gate(identity, local_only)
        };
        probe
            .map(|probe| AutoFitProbeRt {
                app_id: probe.app_id,
                app_key_text: probe.app_key.map(|key| key.as_str().to_owned()),
                rect: probe.rect,
                display_state: probe.display_state,
            })
            .map_err(AutoFitProbeError::from)
    }

    fn monitor_of_snapshot(&self, snapshot: &Self::Snapshot) -> Option<MonitorRt> {
        snapshot_monitor_info(snapshot).ok().map(|info| MonitorRt {
            monitor_key: info.monitor_key,
            work_area: info.work_area,
            dpi: info.dpi,
        })
    }

    fn enumerate_monitors(&self) -> Vec<MonitorRt> {
        win_enumerate_monitors()
            .into_iter()
            .map(|info| MonitorRt {
                monitor_key: info.monitor_key,
                work_area: info.work_area,
                dpi: info.dpi,
            })
            .collect()
    }

    fn write_snapshot_no_restore(
        &self,
        snapshot: &Self::Snapshot,
        target: Rect,
        first_show: Option<FirstShowWrite<'_>>,
    ) -> WriteSummary {
        let guard = self
            .acceptance_guard
            .as_deref()
            .map(|g| (g, AcceptanceWrite::Fit));
        let adapter = WriteLogAdapter(
            self.logger.clone(),
            guard,
            first_show.map(|show| (show, snapshot)),
        );
        let outcome = write_snapshot_rect_no_restore(snapshot, target, &adapter);
        WriteSummary {
            counts_as_affected: outcome.counts_as_affected(),
            outcome_kind: outcome.outcome_kind().to_owned(),
            reason_code: outcome.reason_code().to_owned(),
            actual: outcome.actual(),
        }
    }

    fn restore_snapshot_no_restore(&self, snapshot: &Self::Snapshot) -> RestoreSummary {
        let guard = self
            .acceptance_guard
            .as_deref()
            .map(|g| (g, AcceptanceWrite::Undo));
        let write_adapter = WriteLogAdapter(self.logger.clone(), guard, None);
        let restore_adapter = RestoreLogAdapter(self.logger.clone());
        let outcome: RestoreOutcome =
            win_restore_no_restore(snapshot, &write_adapter, &restore_adapter);
        RestoreSummary {
            succeeded: outcome.is_succeeded(),
            reason_code: outcome.reason_code().to_owned(),
        }
    }

    fn tick_ms(&self) -> u64 {
        win_monotonic_ms()
    }

    fn mark_programmatic_identity(&self, identity: &Self::Identity) -> bool {
        let slot = match self.observation.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        match slot.as_ref() {
            Some(handle) => handle.mark_programmatic_identity(identity),
            None => false,
        }
    }
}

/// 83a 热键日志 → 运行时匿名日志（只含动作、规范弦、阶段、结果码）。
struct HotkeyLogAdapter(Arc<dyn RuntimeLogger>);

impl HotkeyLogger for HotkeyLogAdapter {
    fn record_hotkey_event(&self, entry: &HotkeyLogEntry) {
        self.0.log(&format!(
            "hotkey action={} chord={} stage={:?} succeeded={} last_error={:?}",
            entry.action, entry.combo, entry.stage, entry.succeeded, entry.last_error
        ));
    }
}

/// 生产热键控制面：包 83a 单线程消息泵运行时，同步命令通道调用。
pub struct Win32HotkeyControl {
    inner: Mutex<Option<Win32HotkeyRuntime>>,
}

impl Win32HotkeyControl {
    pub fn new(
        logger: Arc<dyn RuntimeLogger>,
        on_hotkey: HotkeyEventCallback,
    ) -> Result<Self, HotkeyControlError> {
        let runtime = Win32HotkeyRuntime::new(Arc::new(HotkeyLogAdapter(logger)), on_hotkey)
            .map_err(runtime_error_code)?;
        Ok(Self {
            inner: Mutex::new(Some(runtime)),
        })
    }

    fn with_runtime<R>(
        &self,
        call: impl FnOnce(&Win32HotkeyRuntime) -> R,
    ) -> Result<R, HotkeyControlError> {
        let guard = self.inner.lock().map_err(|_| lock_failed())?;
        let runtime = guard
            .as_ref()
            .ok_or(HotkeyControlError::Failed("hotkey_runtime_shutdown"))?;
        Ok(call(runtime))
    }
}

fn lock_failed() -> HotkeyControlError {
    HotkeyControlError::Failed("lock_poisoned")
}

fn runtime_error_code(error: HotkeyRuntimeError) -> HotkeyControlError {
    HotkeyControlError::Failed(match error {
        HotkeyRuntimeError::ChannelClosed => "channel_closed",
        HotkeyRuntimeError::StartFailed(_) => "start_failed",
        HotkeyRuntimeError::PostFailed(_) => "post_failed",
        HotkeyRuntimeError::Protocol => "protocol",
        HotkeyRuntimeError::Validation(_) => "validation",
    })
}

fn convert_outcome(outcome: RebindOutcome) -> RebindOutcomeRt {
    match outcome {
        RebindOutcome::Applied { active } => RebindOutcomeRt::Applied { active },
        RebindOutcome::RolledBack {
            failed_action,
            failed_combo,
            active,
            ..
        } => RebindOutcomeRt::RolledBack {
            failed_action,
            failed_combo,
            active,
        },
        RebindOutcome::RollbackFailed {
            failed_action,
            failed_combo,
            active,
            ..
        } => RebindOutcomeRt::RollbackFailed {
            failed_action,
            failed_combo,
            active,
        },
    }
}

fn convert_skipped(skipped: wm_win::hotkey::SkippedHotkey) -> SkippedHotkeyRt {
    let (reason, last_error) = match skipped.reason {
        StartupSkipReason::NotPersistent => ("not_persistent", None),
        StartupSkipReason::Reserved => ("reserved", None),
        StartupSkipReason::Duplicate => ("duplicate", None),
        StartupSkipReason::AlreadyRegistered => {
            ("already_registered", Some(ERROR_HOTKEY_ALREADY_REGISTERED))
        }
        StartupSkipReason::PlatformError(code) => ("platform_error", Some(code)),
        StartupSkipReason::NoAvailableId => ("no_available_id", None),
    };
    SkippedHotkeyRt {
        action: skipped.action,
        combo: skipped.combo.to_config_string(),
        reason,
        last_error,
    }
}

impl HotkeyControl for Win32HotkeyControl {
    fn register_startup(
        &self,
        entries: &BindingTable,
    ) -> Result<StartupReportRt, HotkeyControlError> {
        let entries = entries.clone();
        let report = self
            .with_runtime(|runtime| runtime.register_startup(&entries))?
            .map_err(runtime_error_code)?;
        Ok(StartupReportRt {
            registered: report.registered,
            skipped: report.skipped.into_iter().map(convert_skipped).collect(),
        })
    }

    fn active_registered(&self) -> Result<BindingTable, HotkeyControlError> {
        self.with_runtime(|runtime| runtime.active_registered())?
            .map_err(runtime_error_code)
    }

    fn rebind_atomic(&self, target: &BindingTable) -> Result<RebindOutcomeRt, HotkeyControlError> {
        let target = target.clone();
        self.with_runtime(|runtime| runtime.rebind_atomic(&target))?
            .map(convert_outcome)
            .map_err(runtime_error_code)
    }

    fn restore_snapshot(
        &self,
        snapshot: &BindingTable,
    ) -> Result<RebindOutcomeRt, HotkeyControlError> {
        let snapshot = snapshot.clone();
        self.with_runtime(|runtime| runtime.restore_snapshot(&snapshot))?
            .map(convert_outcome)
            .map_err(runtime_error_code)
    }

    fn set_paused(&self, paused: bool) -> Result<(), HotkeyControlError> {
        self.with_runtime(|runtime| runtime.set_paused(paused))?
            .map_err(runtime_error_code)
    }

    fn shutdown(&self) {
        let runtime = self.inner.lock().map(|mut slot| slot.take()).ok().flatten();
        if let Some(mut runtime) = runtime {
            let _ = runtime.shutdown();
        }
    }
}

impl Drop for Win32HotkeyControl {
    fn drop(&mut self) {
        self.shutdown();
    }
}
