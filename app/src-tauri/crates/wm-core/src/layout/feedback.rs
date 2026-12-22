//! #292：同一次排布比较的内存证据。只接收调用者已核实属于本轮的输入。
//! 主动确认和手动修正独立计量，不进入布局排序或手调偏好。

use std::collections::BTreeMap;

use crate::auto_fit_policy::{GeometrySource, WindowId};
use crate::frame_geometry::{self, Rect};

use super::{CandidateSet, LayoutStructure, Placement};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionFeedback {
    pub candidate_index: usize,
    pub structure: LayoutStructure,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CorrectionMetrics {
    pub adjusted_windows: usize,
    pub moves: u64,
    pub resizes: u64,
    /// 相邻已核实结果的坐标差绝对值之和，单位为物理像素。
    pub movement_px: u64,
    /// 相邻已核实结果的宽高差绝对值之和，单位为物理像素。
    pub resize_px: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedbackReport {
    pub selection: Option<SelectionFeedback>,
    pub corrections: CorrectionMetrics,
}

struct TrackedWindow {
    last: Rect,
    adjusted: bool,
}

enum Observation {
    AwaitingApplication,
    Applied(BTreeMap<WindowId, TrackedWindow>),
    Ended,
}

pub struct LayoutFeedback<'a> {
    candidates: Option<&'a CandidateSet>,
    observation: Observation,
    report: FeedbackReport,
}

impl<'a> LayoutFeedback<'a> {
    pub fn new(candidates: &'a CandidateSet) -> Self {
        Self {
            candidates: Some(candidates),
            observation: Observation::AwaitingApplication,
            report: FeedbackReport::default(),
        }
    }

    /// 只用于用户明确确认。切换预览不调用此入口。
    pub fn record_selection(&mut self, candidate_index: usize) -> bool {
        if self.report.selection.is_some()
            || !matches!(self.observation, Observation::AwaitingApplication)
        {
            return false;
        }
        let Some(candidate) = self
            .candidates
            .and_then(|c| c.candidates().get(candidate_index))
        else {
            return false;
        };
        self.report.selection = Some(SelectionFeedback {
            candidate_index,
            structure: candidate.structure,
        });
        true
    }

    /// 仅在本轮确认的所有窗口都与回读一致后，开始归因后续修正。
    pub fn confirm_applied(&mut self, readback: &[Placement]) -> bool {
        let Some(selection) = self.report.selection else {
            return false;
        };
        let Some(candidates) = self.candidates else {
            return false;
        };
        let candidate = &candidates.candidates()[selection.candidate_index];
        if !matches!(self.observation, Observation::AwaitingApplication)
            || readback.len() != candidate.placements.len()
        {
            return false;
        }
        let actual: BTreeMap<_, _> = readback
            .iter()
            .map(|p| {
                (
                    p.window,
                    TrackedWindow {
                        last: p.target,
                        adjusted: false,
                    },
                )
            })
            .collect();
        if !candidate.placements.iter().all(|p| {
            actual
                .get(&p.window)
                .is_some_and(|window| window.last == p.target)
        }) {
            return false;
        }
        self.observation = Observation::Applied(actual);
        true
    }

    /// 交给现场观察器时丢弃所有未选择方案，禁止再确认或更改选择。
    pub fn into_tracking(self) -> Option<LayoutFeedback<'static>> {
        matches!(self.observation, Observation::Applied(_)).then_some(LayoutFeedback {
            candidates: None,
            observation: self.observation,
            report: self.report,
        })
    }

    /// 忽略排布回读前采集的中间位置。回读后失去几何证据则停止归因。
    pub fn observe_external_change(
        &mut self,
        window: WindowId,
        rect: Option<Rect>,
        source: GeometrySource,
        since: u64,
        observed_at_ms: u64,
    ) {
        if observed_at_ms <= since
            || !matches!(
                source,
                GeometrySource::Programmatic | GeometrySource::Unknown
            )
        {
            return;
        }
        if let Some(rect) = rect {
            self.observe_geometry(window, rect, source);
        } else if matches!(&self.observation, Observation::Applied(windows) if windows.contains_key(&window))
        {
            self.finish();
        }
    }

    /// 只累计明确完成的手动变化。撤销或其他来源改动会结束本轮归因。
    pub fn observe_geometry(
        &mut self,
        window: WindowId,
        target: Rect,
        source: GeometrySource,
    ) -> bool {
        let Observation::Applied(windows) = &mut self.observation else {
            return false;
        };
        let Some(tracked) = windows.get_mut(&window) else {
            return false;
        };
        if source == GeometrySource::UndoRestore {
            self.finish();
            return false;
        }
        if target == tracked.last || source == GeometrySource::ManualInProgress {
            return false;
        }
        if source != GeometrySource::ManualCompleted || frame_geometry::validate(target).is_err() {
            self.finish();
            return false;
        }

        let previous = tracked.last;
        let movement =
            u64::from(previous.x.abs_diff(target.x)) + u64::from(previous.y.abs_diff(target.y));
        let resize = u64::from(previous.width.abs_diff(target.width))
            + u64::from(previous.height.abs_diff(target.height));
        let metrics = &mut self.report.corrections;
        metrics.adjusted_windows += usize::from(!tracked.adjusted);
        metrics.moves = metrics.moves.saturating_add(u64::from(movement > 0));
        metrics.resizes = metrics.resizes.saturating_add(u64::from(resize > 0));
        metrics.movement_px = metrics.movement_px.saturating_add(movement);
        metrics.resize_px = metrics.resize_px.saturating_add(resize);
        tracked.last = target;
        tracked.adjusted = true;
        true
    }

    /// 取消、失效或比较结束后丢弃窗口几何，只保留两路汇总。
    pub fn finish(&mut self) {
        self.observation = Observation::Ended;
    }

    pub fn report(&self) -> FeedbackReport {
        self.report
    }
}

#[cfg(test)]
mod tests;
