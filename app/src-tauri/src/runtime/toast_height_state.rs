//! 提示面高度的串行判定。与提示业务状态共用其锁，不持此锁等待主线程。

use crate::ipc::error::IpcError;
use crate::ipc::toast_height::{ReportToastSurfaceHeightRequest, SurfaceEpoch, ToastHeightResult};
use wm_core::frame_geometry::Rect;

use super::auto_fit_toast_surface::ToastWatermark;
use super::toast_window::{TOAST_MARGIN_LOGICAL, TOAST_WINDOW_WIDTH_LOGICAL};

const MAX_HEIGHT_LOGICAL: i32 = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct HostResources {
    pub(super) webview: u32,
    pub(super) window: u32,
}

#[derive(Default)]
pub(super) struct ToastHeightState {
    pub(super) host: Option<(u64, Option<HostResources>)>,
    pub(super) geometry: ToastGeometry,
    pub(super) watching_geometry: bool,
    document: Option<(SurfaceEpoch, u64)>,
    display_generation: u64,
    visible: bool,
    hiding: Option<ToastWatermark>,
    pub(super) content_height: Option<i32>,
}

#[derive(Clone, Copy)]
pub(super) struct HeightWrite {
    display_generation: u64,
}

impl ToastHeightState {
    pub(super) fn start_document(&mut self, epoch: SurfaceEpoch) {
        self.invalidate_document();
        self.document = Some((epoch, 0));
    }

    pub(super) fn invalidate_document(&mut self) {
        self.document = None;
        self.content_height = None;
        self.geometry = ToastGeometry::default();
    }

    #[cfg(test)]
    pub(super) fn max_layout_seq(&self) -> Option<u64> {
        self.document.as_ref().map(|(_, sequence)| *sequence)
    }

    pub(super) fn epoch(&self) -> Option<SurfaceEpoch> {
        self.document.as_ref().map(|(epoch, _)| epoch.clone())
    }

    pub(super) fn shown(&mut self) {
        if !self.active() {
            self.display_generation += 1;
            self.visible = true;
            self.hiding = None;
        }
    }

    pub(super) fn begin_hide(&mut self, watermark: ToastWatermark) {
        self.hiding = Some(watermark);
    }

    pub(super) fn cancel_hide(&mut self, watermark: ToastWatermark) {
        if self.hiding == Some(watermark) {
            self.hiding = None;
        }
    }

    pub(super) fn hidden(&mut self) {
        self.visible = false;
        self.hiding = None;
        self.content_height = None;
        self.geometry = ToastGeometry::default();
    }

    pub(super) fn active(&self) -> bool {
        self.visible && self.hiding.is_none()
    }

    pub(super) fn current_display(&self, generation: u64) -> bool {
        self.active() && generation == self.display_generation
    }

    pub(super) fn refresh_target(&self, expected_host: Option<u64>) -> Option<HeightRefresh> {
        let (host, resources) = self.host?;
        if !self.active() || resources.is_none() || expected_host.is_some_and(|id| id != host) {
            return None;
        }
        Some(HeightRefresh {
            host,
            document: self.epoch()?,
            display_generation: self.display_generation,
            content_height: self.content_height?,
        })
    }

    fn sequence(&mut self, request: &ReportToastSurfaceHeightRequest) -> Option<&mut u64> {
        let (epoch, sequence) = self.document.as_mut()?;
        (*epoch == request.surface_epoch).then_some(sequence)
    }

    pub(super) fn accept(
        &mut self,
        request: &ReportToastSurfaceHeightRequest,
    ) -> Result<HeightWrite, ToastHeightResult> {
        let sequence = self
            .sequence(request)
            .ok_or(ToastHeightResult::StaleState)?;
        if request.layout_seq <= *sequence {
            return Err(ToastHeightResult::StaleState);
        }
        *sequence = request.layout_seq;
        if !self.active() {
            return Err(ToastHeightResult::Inactive);
        }
        Ok(HeightWrite {
            display_generation: self.display_generation,
        })
    }

    pub(super) fn recheck(
        &mut self,
        request: &ReportToastSurfaceHeightRequest,
        write: HeightWrite,
    ) -> Result<(), ToastHeightResult> {
        if self
            .sequence(request)
            .is_none_or(|sequence| request.layout_seq != *sequence)
        {
            return Err(ToastHeightResult::StaleState);
        }
        if !self.active() {
            return Err(ToastHeightResult::Inactive);
        }
        if !self.current_display(write.display_generation) {
            return Err(ToastHeightResult::StaleState);
        }
        Ok(())
    }
}

pub(super) fn toast_height_rect(
    area: Rect,
    scale: f64,
    content_height: i32,
) -> Result<(Rect, ToastHeightResult), IpcError> {
    use ToastHeightResult::{Applied, Limited};
    if !scale.is_finite() || scale <= 0.0 || content_height <= 0 {
        return Err(IpcError::internal());
    }
    let pixels = |physical: f64| {
        (physical <= f64::from(i32::MAX))
            .then_some(physical as i32)
            .ok_or_else(IpcError::internal)
    };
    let margin = pixels((TOAST_MARGIN_LOGICAL * scale).round())?;
    let requested_width = pixels((TOAST_WINDOW_WIDTH_LOGICAL * scale).round())?;
    let requested_height =
        pixels((f64::from(content_height.min(MAX_HEIGHT_LOGICAL)) * scale).ceil())?;
    let width = requested_width.min(
        area.width
            .checked_sub(margin)
            .ok_or_else(IpcError::internal)?,
    );
    let height = requested_height.min(
        area.height
            .checked_sub(margin)
            .ok_or_else(IpcError::internal)?,
    );
    if width < 1 || height < 1 {
        return Err(IpcError::internal());
    }
    let edge = |origin: i32, length: i32, size: i32| {
        let far = origin.checked_add(length).ok_or_else(IpcError::internal)?;
        Ok::<_, IpcError>(far - margin - size)
    };
    let rect = Rect {
        x: edge(area.x, area.width, width)?,
        y: edge(area.y, area.height, height)?,
        width,
        height,
    };
    let result = if content_height > MAX_HEIGHT_LOGICAL
        || width < requested_width
        || height < requested_height
    {
        Limited
    } else {
        Applied
    };
    Ok((rect, result))
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct HeightRefresh {
    pub(super) host: u64,
    document: SurfaceEpoch,
    display_generation: u64,
    pub(super) content_height: i32,
}

type GeometryKey = (Rect, u64, i32);
const MAX_GEOMETRY_ATTEMPTS: u8 = 3;

#[derive(Default)]
pub(super) struct ToastGeometry {
    verified: Option<GeometryKey>,
    failed: Option<(Option<GeometryKey>, u8)>,
}

impl ToastGeometry {
    pub(super) fn key(layout: Option<(Rect, f64)>, height: i32) -> Option<GeometryKey> {
        // 比较位表示也能稳定识别相同的无效浮点值，避免不停重试。
        layout.map(|(work, scale)| (work, scale.to_bits(), height))
    }

    pub(super) fn record_verified(&mut self, key: Option<GeometryKey>) {
        self.verified = key;
        self.failed = None;
    }

    pub(super) fn refresh(
        &mut self,
        key: Option<GeometryKey>,
        position: impl FnOnce() -> Result<ToastHeightResult, IpcError>,
    ) {
        if self.verified == key && self.failed.is_none() {
            return;
        }
        let prior_attempts = self
            .failed
            .filter(|(failed_key, _)| *failed_key == key)
            .map_or(0, |(_, attempts)| attempts);
        if prior_attempts >= MAX_GEOMETRY_ATTEMPTS {
            return;
        }
        if matches!(
            position(),
            Ok(ToastHeightResult::Applied | ToastHeightResult::Limited)
        ) {
            self.record_verified(key);
        } else {
            // 失败可能已经改过窗口，不能假定回到上次工作区时窗口仍保持旧矩形。
            self.failed = Some((key, prior_attempts + 1));
        }
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::*;

    #[test]
    fn toast_height_work_area_failure_keeps_last_verified_layout_and_retries() {
        let old = Rect {
            x: 0,
            y: 0,
            width: 1600,
            height: 900,
        };
        let new = Rect { width: 1500, ..old };
        let before = ToastGeometry::key(Some((old, 1.0)), 68);
        let target = ToastGeometry::key(Some((new, 1.25)), 68);
        let mut geometry = ToastGeometry::default();
        geometry.record_verified(before);

        geometry.refresh(target, || Err(IpcError::internal()));
        assert_eq!(geometry.verified, before);
        let mut writes = 0;
        geometry.refresh(target, || {
            writes += 1;
            Ok(ToastHeightResult::Applied)
        });
        assert_eq!(writes, 1);
        assert_eq!(geometry.verified, target);
        geometry.refresh(target, || panic!("同一已核实布局不重写"));
    }

    #[test]
    fn toast_height_work_area_retries_are_bounded_and_reset_on_layout_change() {
        let old = Rect {
            x: 0,
            y: 0,
            width: 1600,
            height: 900,
        };
        let moved = Rect { x: 100, ..old };
        let before = ToastGeometry::key(Some((old, 1.0)), 68);
        let invalid = ToastGeometry::key(Some((moved, f64::NAN)), 68);
        let mut geometry = ToastGeometry::default();
        geometry.record_verified(before);

        let mut attempts = 0;
        for _ in 0..5 {
            geometry.refresh(invalid, || {
                attempts += 1;
                Err(IpcError::internal())
            });
        }
        assert_eq!(attempts, MAX_GEOMETRY_ATTEMPTS);
        assert_eq!(geometry.verified, before);

        geometry.refresh(before, || {
            attempts += 1;
            Ok(ToastHeightResult::Limited)
        });
        assert_eq!(attempts, MAX_GEOMETRY_ATTEMPTS + 1);
        assert_eq!(geometry.verified, before);
    }

    #[test]
    fn toast_height_work_area_target_expires_on_host_document_display_or_height_change() {
        let mut state = ToastHeightState::default();
        let epoch = |symbol: &str| SurfaceEpoch::try_from(symbol.repeat(32)).unwrap();
        state.host = Some((
            5,
            Some(HostResources {
                webview: 1,
                window: 2,
            }),
        ));
        state.start_document(epoch("1"));
        state.shown();
        state.content_height = Some(140);
        let queued = state.refresh_target(Some(5)).unwrap();

        state.begin_hide((1, 2));
        assert!(state.refresh_target(Some(5)).is_none());
        state.hidden();
        state.shown();
        state.content_height = Some(140);
        assert!(state.refresh_target(Some(5)).as_ref() != Some(&queued));

        let queued = state.refresh_target(Some(5)).unwrap();
        state.start_document(epoch("2"));
        assert!(state.refresh_target(Some(5)).is_none());
        state.content_height = Some(140);
        assert!(state.refresh_target(Some(5)).as_ref() != Some(&queued));

        let queued = state.refresh_target(Some(5)).unwrap();
        state.content_height = Some(68);
        assert!(state.refresh_target(Some(5)).as_ref() != Some(&queued));
        state.host = Some((
            6,
            Some(HostResources {
                webview: 1,
                window: 2,
            }),
        ));
        assert!(state.refresh_target(Some(5)).is_none());
    }
}
