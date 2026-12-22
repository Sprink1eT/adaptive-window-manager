//! #294 显式手调样本。默认观察入口不启动采样，不保留完成样本。
use std::sync::Arc;
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::DisplayState;
use wm_core::frame_geometry::Rect;
use wm_core::manual_preference::{
    infer_weak_preference, Adjustment, AdjustmentKind, GeometrySample, LogicalRect,
    PreferenceTolerance, WeakPreference, WorkContext,
};
use wm_core::monitor_geometry::{absolute_to_stored, rect_fully_inside, scale_by_dpi};

use super::core::{raw_hwnd, TrackedWindow};
use super::gate::{is_dwm, rect_visible};
use super::{AppKey, ObservationApi, ObservationCore, ObservationEvent, WinEventKind};
use crate::monitor::{monitor_key_for_device, MonitorInfo};
use crate::window_snapshot::{WindowSnapshot, WindowState};

/// 只能从完整周期获得。不导出身份、原始几何或可拼装的操作号。
pub struct ManualSample {
    instance: Arc<()>,
    pub(super) app: AppKey,
    pub(super) monitor: MonitorInfo,
    pub(super) adjustment: Adjustment,
}

impl ManualSample {
    /// 同一观察会话、同一实例的两次手调。方向固定，禁止重复或逆序比较。
    pub fn infer_with(
        &self,
        later: &Self,
        tolerance: PreferenceTolerance,
    ) -> Option<WeakPreference> {
        if !Arc::ptr_eq(&self.instance, &later.instance)
            || self.app != later.app
            || self.monitor != later.monitor
            || self.adjustment.operation_id >= later.adjustment.operation_id
        {
            return None;
        }
        infer_weak_preference(self.adjustment, later.adjustment, tolerance)
    }
}

/// 仅显式采样的实例分配。窗口退役即换令牌，避免跨观察会话重用序号。
#[derive(Default)]
pub(super) struct SampleCycle {
    pub(super) owner: Option<Arc<()>>,
    instance: Arc<()>,
    pub(super) session: Option<Arc<super::preference_session::SessionState>>,
    pub(super) enabled_at_ms: Option<u64>,
    pub(super) serial: u64,
    pub(super) pending: Option<(Start, Motion)>,
}

impl Clone for SampleCycle {
    fn clone(&self) -> Self {
        // 只有 active 内的正本维持会话存活，快照不能让已退役实例续命。
        Self {
            owner: None,
            instance: self.instance.clone(),
            session: self.session.clone(),
            enabled_at_ms: self.enabled_at_ms,
            serial: self.serial,
            pending: self.pending.clone(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Start {
    app: AppKey,
    monitor: MonitorInfo,
}

impl SampleCycle {
    pub(super) fn start(&mut self, start: Start) {
        if let Some(id) = self.serial.checked_add(1) {
            self.serial = id;
            self.pending = Some((start, Motion::new()));
        } else {
            self.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        self.pending = None;
    }
}

impl<A: ObservationApi> ObservationCore<A> {
    /// 替代一次 handle_win_event，不能就同一通知分别调用两次。
    /// 同一周期须从本入口按序送入所有相关通知。默认后台观察器不调用此入口。
    pub fn handle_win_event_with_sample(
        &mut self,
        kind: WinEventKind,
        hwnd: HWND,
    ) -> (Vec<ObservationEvent>, Option<ManualSample>) {
        let mut sample = None;
        let events = self.dispatch(kind, hwnd, None, Some(&mut sample), &mut None);
        (events, sample)
    }

    pub(super) fn sample_start(
        &self,
        hwnd: HWND,
        tracked: &TrackedWindow,
        snapshot: WindowSnapshot,
    ) -> Option<Start> {
        let expected = tracked.identity?;
        if tracked.hidden || !is_dwm(&snapshot) || snapshot.state != WindowState::Normal {
            return None;
        }
        // 复用原始起点快照，不能在 START 后重读，误拿拖动中途的几何。
        let (_, app, _) = self.check_snapshot(hwnd, Some(&expected), snapshot).ok()?;
        if tracked.app_key.as_ref().is_some_and(|known| known != &app)
            || !self.api.is_manual_drag_target(hwnd)
        {
            return None;
        }
        let monitor = self.api.manual_monitor(hwnd, &expected)?;
        logical(rect_visible(&snapshot)?, &monitor)?;
        Some(Start { app, monitor })
    }

    pub(super) fn reset_sampling(&mut self, hwnd: HWND) {
        if let Some(t) = self.active.get_mut(&raw_hwnd(hwnd)) {
            t.manual = None;
        }
    }

    pub(super) fn cancel_sample(&mut self, hwnd: HWND) {
        if let Some(cycle) = self
            .active
            .get_mut(&raw_hwnd(hwnd))
            .and_then(|t| t.manual.as_mut())
        {
            cycle.clear();
        }
    }

    pub(super) fn check_sample_progress(
        &mut self,
        hwnd: HWND,
        tracked: &TrackedWindow,
        snapshot: Option<WindowSnapshot>,
    ) {
        let Some((start, _)) = tracked.manual.as_ref().and_then(|c| c.pending.as_ref()) else {
            return;
        };
        let current = snapshot.and_then(|s| self.sample_start(hwnd, tracked, s));
        let rect = snapshot.and_then(|s| rect_visible(&s));
        if let (Some(begin), Some(end), Some((_, motion))) = (
            tracked.move_start_rect,
            rect,
            self.active
                .get_mut(&raw_hwnd(hwnd))
                .and_then(|t| t.manual.as_mut())
                .and_then(|c| c.pending.as_mut()),
        ) {
            if current.as_ref() == Some(start) {
                motion.observe(begin, end);
                return;
            }
        }
        self.cancel_sample(hwnd);
    }

    pub(super) fn sample_end(
        &self,
        tracked: &TrackedWindow,
        event: &ObservationEvent,
    ) -> Option<ManualSample> {
        let cycle = tracked.manual.as_ref()?;
        let (start, motion) = cycle.pending.as_ref()?;
        let ObservationEvent::ManualMoveSizeEnded {
            app_key: Some(app),
            identity,
            gate,
            rect: Some(end),
            work_area: Some(area),
            source,
            display_state: DisplayState::Normal,
            ..
        } = event
        else {
            return None;
        };
        if app != &start.app
            || *area != start.monitor.work_area
            || self.api.manual_monitor(identity.hwnd(), identity)? != start.monitor
        {
            return None;
        }
        let begin = tracked.move_start_rect?;
        let kind = motion.classify(begin, *end)?;
        let before = logical(begin, &start.monitor)?;
        let after = logical(*end, &start.monitor)?;
        if before.rect == after.rect
            || (kind == AdjustmentKind::Resize
                && (before.rect.width, before.rect.height) == (after.rect.width, after.rect.height))
        {
            return None;
        }
        Some(ManualSample {
            instance: cycle.instance.clone(),
            app: app.clone(),
            monitor: start.monitor.clone(),
            adjustment: Adjustment {
                operation_id: cycle.serial,
                gate: *gate,
                source: *source,
                kind,
                before,
                after,
            },
        })
    }
}

// 左/上边缩放也会移动原点。只保留各边是否始终固定和尺寸是否始终不变，
// 不保留轨迹。中途移动再缩放，即使最终看似单纯操作也不能学习。
#[derive(Clone, Copy)]
pub(super) struct Motion {
    same_size: bool,
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

impl Motion {
    fn new() -> Self {
        Self {
            same_size: true,
            left: true,
            right: true,
            top: true,
            bottom: true,
        }
    }

    fn observe(&mut self, a: Rect, b: Rect) {
        self.same_size &= (a.width, a.height) == (b.width, b.height);
        self.left &= a.x == b.x;
        self.top &= a.y == b.y;
        self.right &= i64::from(a.x) + i64::from(a.width) == i64::from(b.x) + i64::from(b.width);
        self.bottom &= i64::from(a.y) + i64::from(a.height) == i64::from(b.y) + i64::from(b.height);
    }

    fn classify(mut self, a: Rect, b: Rect) -> Option<AdjustmentKind> {
        self.observe(a, b);
        if self.same_size {
            return Some(AdjustmentKind::Move);
        }
        ((self.left || self.right)
            && (self.top || self.bottom)
            && (a.width, a.height) != (b.width, b.height))
            .then_some(AdjustmentKind::Resize)
    }
}

fn logical(rect: Rect, monitor: &MonitorInfo) -> Option<GeometrySample> {
    let area = monitor.work_area;
    let dpi = monitor.dpi?;
    let key = monitor.monitor_key.strip_prefix("mon_")?;
    if key.len() != 16
        || !key
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || monitor.monitor_key == monitor_key_for_device("")
        || !rect_fully_inside(rect, area)
    {
        return None;
    }
    let work_area_id = u64::from_str_radix(key, 16).ok()?;
    if work_area_id == 0 {
        return None;
    }
    area.x.checked_add(area.width)?;
    area.y.checked_add(area.height)?;
    let relative = absolute_to_stored(rect, area, dpi)?;
    let scale = |value| scale_by_dpi(value, dpi, 96);
    let logical_width = scale(area.width)?;
    let logical_height = scale(area.height)?;
    let width = scale(relative.width)?;
    let height = scale(relative.height)?;
    if width <= 0 || height <= 0 || width > logical_width || height > logical_height {
        return None;
    }
    // 物理框已核实在工作区内。尺寸须与位置无关，避免移动被视为缩放。
    // 偏移和尺寸分别四舍五入后可能多出一个逻辑单位，只将偏移收回到边界。
    Some(GeometrySample {
        display_state: DisplayState::Normal,
        context: WorkContext {
            work_area_id,
            dpi,
            logical_width,
            logical_height,
        },
        rect: LogicalRect {
            x: scale(relative.offset_x)?.min(logical_width - width),
            y: scale(relative.offset_y)?.min(logical_height - height),
            width,
            height,
        },
    })
}
