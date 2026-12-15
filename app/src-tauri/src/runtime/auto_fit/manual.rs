//! 手动几何记录（#168）：来源门先于写库，校验通过才写 #166 快照并更新策略。

use wm_core::auto_fit_policy::{DisplayState, GateSnapshot, GeometrySource, RecordOutcome};
use wm_core::frame_geometry::Rect;
use wm_core::monitor_geometry::{absolute_to_stored, PlacementSkip};
use wm_store::ManualGeometry;

use super::super::demo_actions::WindowBackend;
use super::super::{store_error_kind, AppRuntime, StorePort};

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 手动调整结束：校验通过才写库并更新策略缓存；自动/撤销几何绝不入缓存。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn auto_fit_on_manual_ended(
        &self,
        gate: GateSnapshot,
        identity: &B::Identity,
        app_key_text: Option<String>,
        rect: Option<Rect>,
        display_state: DisplayState,
        source: GeometrySource,
    ) {
        let serial = gate.window_id.raw();
        let skip = |reason: &str| {
            self.inner.logger.log(&format!(
                "auto_fit manual_record skipped window={serial} reason={reason}"
            ));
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
    }
}
