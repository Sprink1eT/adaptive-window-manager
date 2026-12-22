use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use wm_core::auto_fit_policy::{AppId, DisplayState, GateSnapshot, NewWindowOrigin, SkipReason};
use wm_core::frame_geometry::Rect;
use wm_core::layout::new_window::{intersection, FreeSpace};
use wm_core::manual_preference::WeakPreference;
use wm_core::monitor_geometry::{rect_fully_inside, scale_by_dpi};
use wm_win::monitor::MonitorInfo;
use wm_win::window_actions::snapshot_monitor_info;
use wm_win::window_observation::{desktop_placement::DesktopGeometry, ObservedWindow};
use wm_win::window_snapshot::{FrameSource, WindowFrame, WindowIdentity, WindowSnapshot};

use super::super::auto_fit::{discover::PendingAutoFit, prewrite::PlacementCheck};
use super::super::demo_actions::WindowBackend;
use super::super::{AppRuntime, ProductionRuntime, ProductionWindowBackend, RealStore};
use super::SourcedObservation;

const REFRESH_MS: u64 = 100;
const MAX_CACHE_AGE_MS: u64 = 350;
const BUDGET_MS: u64 = 100;

#[derive(Default)]
pub(super) struct DesktopPlacement {
    generation: u64,
    previous_sample: Option<DesktopGeometry>,
    cached: Option<PreparedDesktop>,
}

struct PreparedDesktop {
    geometry: DesktopGeometry,
    free: FreeSpace,
    ready_ms: u64,
}

pub(super) struct NewWindow<'a> {
    pub identity: &'a WindowIdentity,
    pub gate: GateSnapshot,
    pub origin: NewWindowOrigin,
    pub source_generation: u64,
    pub appeared_at_ms: u64,
    pub observed_at_ms: u64,
    pub native: Option<Rect>,
    pub work_area: Option<Rect>,
    pub display: DisplayState,
}

pub(super) struct PlacementPlan<'a> {
    desktop: &'a DesktopGeometry,
    native: Rect,
    started_ms: u64,
    deadline_ms: u64,
}

impl DesktopPlacement {
    pub(super) fn next_observation(
        &mut self,
        runtime: &ProductionRuntime,
        rx: &Receiver<SourcedObservation>,
    ) -> Option<SourcedObservation> {
        if !runtime.uses_desktop_placement() {
            return rx.recv().ok();
        }
        loop {
            match rx.recv_timeout(Duration::from_millis(REFRESH_MS)) {
                Ok(event) => return Some(event),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => self.refresh(runtime),
            }
        }
    }

    fn refresh(&mut self, runtime: &ProductionRuntime) {
        let (enabled, generation) = runtime.auto_fit_switch();
        if !enabled || self.generation != generation {
            *self = Self {
                generation,
                ..Self::default()
            };
        }
        if !enabled {
            return;
        }
        let Some(geometry) = DesktopGeometry::capture_idle() else {
            self.previous_sample = None;
            return;
        };
        if self.previous_sample.as_ref() == Some(&geometry) {
            if let Some(cached) = self
                .cached
                .as_mut()
                .filter(|cache| cache.geometry == geometry)
            {
                cached.ready_ms = runtime.inner.windows.tick_ms();
            } else {
                self.cached = FreeSpace::prepare(geometry.monitor.work_area, geometry.obstacles())
                    .map(|free| PreparedDesktop {
                        geometry: geometry.clone(),
                        free,
                        ready_ms: runtime.inner.windows.tick_ms(),
                    });
            }
        } else {
            self.cached = None;
        }
        self.previous_sample = Some(geometry);
    }
}

impl AppRuntime<ProductionWindowBackend, RealStore> {
    pub(super) fn uses_desktop_placement(&self) -> bool {
        self.auto_fit_watched_pid().is_none()
    }

    /// 本次观察会话内的弱偏好。调用方先独立核实应用、显示器及隐私门禁。
    pub fn manual_placement_preference(
        &self,
        app: AppId,
        monitor: &MonitorInfo,
    ) -> Option<WeakPreference> {
        if !self.auto_fit_switch().0 {
            return None;
        }
        self.inner
            .auto_fit
            .placement_preference
            .lock()
            .ok()?
            .as_ref()?
            .for_context(app, monitor)
    }

    pub(super) fn discover_desktop_placement<'a>(
        &self,
        desktop: &'a DesktopPlacement,
        event: &NewWindow<'_>,
    ) -> Option<(PendingAutoFit<ProductionWindowBackend>, PlacementPlan<'a>)> {
        let started_ms = self.inner.windows.tick_ms();
        let selected = (|| {
            let cache = desktop.cached.as_ref()?;
            let deadline_ms = event.observed_at_ms.checked_add(BUDGET_MS)?;
            if desktop.generation != event.source_generation
                || cache.ready_ms >= event.appeared_at_ms
                || started_ms.saturating_sub(cache.ready_ms) > MAX_CACHE_AGE_MS
                || started_ms >= deadline_ms
                || event.display != DisplayState::Normal
                || event.work_area != Some(cache.geometry.monitor.work_area)
            {
                return None;
            }
            let native = event.native?;
            let monitor = &cache.geometry.monitor;
            let preferred = match self.manual_placement_preference(event.gate.app_id, monitor) {
                Some(WeakPreference::Position { x, y }) => monitor.dpi.and_then(|dpi| {
                    Some((
                        monitor.work_area.x.checked_add(scale_by_dpi(x, 96, dpi)?)?,
                        monitor.work_area.y.checked_add(scale_by_dpi(y, 96, dpi)?)?,
                    ))
                }),
                _ => None,
            };
            let target = cache.free.select(native, preferred)?;
            Some((
                target,
                PlacementPlan {
                    desktop: &cache.geometry,
                    native,
                    started_ms,
                    deadline_ms,
                },
            ))
        })();
        let pending = self.auto_fit_discover_inner(
            event.source_generation,
            event.gate,
            event.origin,
            (event.appeared_at_ms, event.observed_at_ms),
            *event.identity,
            None,
            Some(
                selected
                    .as_ref()
                    .map(|(rect, _)| *rect)
                    .ok_or(SkipReason::NoDesktopPlacement),
            ),
        )?;
        selected.map(|(_, plan)| (pending, plan))
    }

    pub(super) fn write_desktop_placement(
        &self,
        pending: PendingAutoFit<ProductionWindowBackend>,
        plan: &PlacementPlan<'_>,
        window: &ObservedWindow,
    ) {
        let verify = |snapshot: &WindowSnapshot| {
            matches!(snapshot.frame, WindowFrame::Current(frame)
                if frame.source == FrameSource::Dwm && frame.visible == plan.native)
                && snapshot_monitor_info(snapshot)
                    .is_ok_and(|monitor| monitor == plan.desktop.monitor)
                && plan.desktop.matches(&snapshot.identity)
        };
        let readback_clear = |rect: Rect| {
            rect_fully_inside(rect, plan.desktop.monitor.work_area)
                && !plan
                    .desktop
                    .obstacles()
                    .any(|obstacle| intersection(rect, obstacle).is_some())
        };
        self.auto_fit_prewrite_inner(
            pending,
            || self.auto_fit_wait_state(window),
            |_| self.mark_observed_idle(window),
            Some(PlacementCheck {
                started_ms: plan.started_ms,
                deadline_ms: plan.deadline_ms,
                verify: &verify,
                readback_clear: &readback_clear,
            }),
        );
    }
}
