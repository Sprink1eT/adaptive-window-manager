//! 手动几何记录（#168）：来源门先于写库，校验通过才写 #166 快照并更新策略。

use wm_core::auto_fit_policy::{DisplayState, GateSnapshot, GeometrySource, RecordOutcome};
use wm_core::frame_geometry::Rect;
use wm_core::monitor_geometry::{absolute_to_stored, PlacementSkip};
use wm_store::ManualGeometry;

use super::super::demo_actions::{MonitorRt, WindowBackend};
use super::super::{store_error_kind, AppRuntime, StorePort};

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 与手调分发共用 lifecycle，排队的结束事件只能在这里发布截止值之后写库。
    pub(in crate::runtime) fn finish_write_protection(
        &self,
        identity: &B::Identity,
        before_mark: u64,
        marked: bool,
    ) {
        if !self.is_auto_fit_dev_enabled() {
            return;
        }
        #[cfg(windows)]
        let protection_ms =
            wm_win::window_observation::ObservationConfig::default().programmatic_suppress_ms;
        #[cfg(not(windows))]
        let protection_ms = 1_200;
        let end = self.inner.windows.tick_ms();
        if !marked || end.saturating_sub(before_mark) >= protection_ms {
            self.inner
                .write_cutoffs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record(identity.clone(), end.saturating_add(protection_ms));
        }
    }

    /// 返回通过来源和现场校验的显示器。保存失败不改变手调证据。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn auto_fit_on_manual_ended(
        &self,
        gate: GateSnapshot,
        identity: &B::Identity,
        app_key_text: Option<String>,
        rect: Option<Rect>,
        display_state: DisplayState,
        source: GeometrySource,
        started_at_ms: u64,
    ) -> Option<MonitorRt> {
        let serial = gate.window_id.raw();
        let skip = |reason: &str| {
            self.inner.logger.log(&format!(
                "auto_fit manual_record skipped window={serial} reason={reason}"
            ));
            None
        };
        // 来源门先于写库：自动适配/撤销/程序性几何绝不入缓存（#168 红线）。
        match source {
            GeometrySource::ManualCompleted => {}
            GeometrySource::ManualInProgress => {
                return skip("manual_interaction_in_progress");
            }
            GeometrySource::AutoFit => return skip("geometry_from_auto_fit"),
            GeometrySource::UndoRestore => return skip("geometry_from_undo"),
            GeometrySource::Programmatic => return skip("geometry_from_programmatic"),
            GeometrySource::Unknown => return skip("geometry_source_unknown"),
        }
        if self
            .inner
            .write_cutoffs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .overlaps(identity, started_at_ms)
        {
            return None;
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
        let saved = self.inner.store.put_manual_geometry(&record);
        let verified = Some(MonitorRt {
            monitor_key: record.monitor_key,
            ..monitor
        });
        if let Err(error) = saved {
            self.inner.logger.log(&format!(
                "auto_fit manual_record skipped window={serial} reason=store_failed error={}",
                store_error_kind(&error)
            ));
            return verified;
        }
        let outcome = {
            let mut policy = match self.inner.auto_fit.policy.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            policy.record_manual_geometry(wm_core::auto_fit_policy::ManualGeometryObservation {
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
        verified
    }
}

/// 只保留本代异常写入的最近截止值。容量溢出时丢弃最旧身份，保守拒绝此前已开始的周期。
pub(in crate::runtime) struct WriteCutoffs<I> {
    entries: std::collections::VecDeque<(I, u64)>,
    evicted_until: Option<u64>,
}

impl<I: Eq> WriteCutoffs<I> {
    pub(in crate::runtime) fn new() -> Self {
        Self {
            entries: Default::default(),
            evicted_until: None,
        }
    }

    fn record(&mut self, identity: I, until: u64) {
        self.entries.retain(|(other, _)| other != &identity);
        if self.entries.len() == 64 {
            self.evicted_until = self.entries.pop_front().map(|(_, time)| time);
        }
        self.entries.push_back((identity, until));
    }

    fn overlaps(&mut self, identity: &I, start: u64) -> bool {
        if self.evicted_until.is_some_and(|time| start <= time) {
            return true;
        }
        let Some(index) = self.entries.iter().position(|(other, _)| other == identity) else {
            return false;
        };
        if start <= self.entries[index].1 {
            return true;
        }
        // 同一观察线程按顺序派发，每个实例同一时刻只有一个移动周期。
        self.entries.remove(index);
        false
    }
}

#[test]
fn bounded_cutoffs_cover_eviction_and_allow_later_cycles() {
    let mut cutoffs = WriteCutoffs::new();
    for id in 1..=65 {
        cutoffs.record(id, id + 10);
    }
    assert_eq!(cutoffs.entries.len(), 64);
    assert!(cutoffs.overlaps(&1, 11));
    assert!(!cutoffs.overlaps(&1, 12));
    assert!(cutoffs.overlaps(&65, 75));
    assert!(!cutoffs.overlaps(&65, 76));
    assert_eq!(cutoffs.entries.len(), 63);
}
