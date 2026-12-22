use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

use wm_core::auto_fit_policy::{AppId, DisplayState, GateSnapshot, NewWindowOrigin, SkipReason};
use wm_core::frame_geometry::Rect;
use wm_core::layout::new_window::{intersection, FreeSpace};
use wm_core::layout::Size;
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
    history: VecDeque<(u64, Arc<PreparedDesktop>)>,
}

struct PreparedDesktop {
    geometry: DesktopGeometry,
    free: FreeSpace,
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
            runtime.expire_layout_tracking();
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
        // CREATE 可能在启动输入静默期之后才送达；短期保留此前已完成的候选。
        let now = runtime.inner.windows.tick_ms();
        let retention =
            u64::from(wm_win::window_observation::ObservationConfig::default().typing_idle_ms)
                + MAX_CACHE_AGE_MS
                + BUDGET_MS
                + REFRESH_MS;
        self.history
            .retain(|(ready, _)| now.saturating_sub(*ready) <= retention);
        let Some(geometry) = DesktopGeometry::capture_idle() else {
            self.previous_sample = None;
            return;
        };
        if self.previous_sample.as_ref() == Some(&geometry) {
            let cached = self
                .history
                .back()
                .filter(|(_, cache)| cache.geometry == geometry)
                .map(|(_, cache)| Arc::clone(cache))
                .or_else(|| {
                    let free =
                        FreeSpace::prepare(geometry.monitor.work_area, geometry.obstacles())?;
                    Some(Arc::new(PreparedDesktop {
                        geometry: geometry.clone(),
                        free,
                    }))
                });
            if let Some(cache) = cached {
                self.history
                    .push_back((runtime.inner.windows.tick_ms(), cache));
            }
        }
        self.previous_sample = Some(geometry);
    }
}

impl AppRuntime<ProductionWindowBackend, RealStore> {
    pub(in crate::runtime) fn uses_desktop_placement(&self) -> bool {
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

    pub(crate) fn preferred_layout_size(&self, app: AppId, monitor: &MonitorInfo) -> Option<Size> {
        let WeakPreference::Size { width, height } =
            self.manual_placement_preference(app, monitor)?
        else {
            return None;
        };
        let dpi = monitor.dpi?;
        Some(Size {
            width: scale_by_dpi(width, 96, dpi)?,
            height: scale_by_dpi(height, 96, dpi)?,
        })
    }

    pub(super) fn discover_desktop_placement<'a>(
        &self,
        desktop: &'a DesktopPlacement,
        event: &NewWindow<'_>,
    ) -> Option<(PendingAutoFit<ProductionWindowBackend>, PlacementPlan<'a>)> {
        let started_ms = self.inner.windows.tick_ms();
        let selected = (|| {
            let cache = before_launch(&desktop.history, event.appeared_at_ms)?;
            let deadline_ms = event.observed_at_ms.checked_add(BUDGET_MS)?;
            if desktop.generation != event.source_generation
                || event.observed_at_ms.checked_sub(event.appeared_at_ms)?
                    > u64::from(
                        wm_win::window_observation::ObservationConfig::default().typing_idle_ms,
                    ) + BUDGET_MS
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
            let target = cache.free.select(native, preferred).or_else(|| {
                let size = self.preferred_layout_size(event.gate.app_id, monitor)?;
                cache.free.select_with_size(native, size)
            })?;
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
        let target = pending.candidate.target_rect();
        let app = pending.gate.app_id;
        let verify = |snapshot: &WindowSnapshot| {
            if (target.width, target.height) != (plan.native.width, plan.native.height) {
                let Some(apps) = self.auto_fit_local_only() else {
                    return false;
                };
                let Some(min) =
                    wm_win::arrange::verified_minimum(snapshot, &plan.desktop.monitor, &apps)
                else {
                    return false;
                };
                if target.width < min.width
                    || target.height < min.height
                    || self.preferred_layout_size(app, &plan.desktop.monitor)
                        != Some(Size {
                            width: target.width,
                            height: target.height,
                        })
                {
                    return false;
                }
            }
            matches!(snapshot.frame, WindowFrame::Current(frame)
                if frame.source == FrameSource::Dwm && frame.visible == plan.native)
                && snapshot_monitor_info(snapshot)
                    .is_ok_and(|monitor| monitor == plan.desktop.monitor)
                && plan.desktop.matches(&snapshot.identity)
                && self
                    .inner
                    .windows
                    .snapshot_by_identity(&snapshot.identity)
                    .as_ref()
                    == Some(snapshot)
                && self.auto_fit_wait_state(window)
                    == wm_core::auto_fit_policy::WaitInteractionState::NoInteraction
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

/// 新鲜度相对建窗时刻判断。写入前还要重新比较除新窗外的完整桌面几何。
fn before_launch<T>(history: &VecDeque<(u64, T)>, appeared: u64) -> Option<&T> {
    let (ready, cache) = history.iter().rev().find(|(ready, _)| *ready < appeared)?;
    (appeared - ready <= MAX_CACHE_AGE_MS).then_some(cache)
}

#[test]
fn delayed_launch_keeps_only_fresh_pre_create_candidates() {
    let history = VecDeque::from([(900, 1), (1000, 2), (1250, 3), (1900, 4)]);
    assert_eq!(before_launch(&history, 1000), Some(&1));
    assert_eq!(before_launch(&history, 1001), Some(&2));
    assert_eq!(before_launch(&history, 900), None);
    assert_eq!(before_launch(&history, 1601), None);
}
