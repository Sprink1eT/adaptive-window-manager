//! 显式排布预览与确认。调用方须在工作线程串行执行动窗操作。

mod native;
pub use native::interaction_idle;

pub(crate) fn eligible(entry: Selection, apps: &[String]) -> bool {
    native::Windows::read_only(apps).snapshot(entry).is_ok()
}
#[cfg(test)]
mod tests;

use crate::monitor::{MonitorError, MonitorInfo};
use crate::window_restore::{RestoreOutcome, WindowRestoreLogger};
use crate::window_snapshot::{SnapshotError, WindowIdentity, WindowSnapshot};
use crate::window_write::{WindowWriteLogger, WriteOutcome};
use wm_core::auto_fit_policy::{WindowId, WindowInstance};
use wm_core::frame_geometry::Rect;
use wm_core::layout::{
    solve_layout_candidates, CandidateSet, LayoutCandidate, LayoutError, LayoutInput,
    SelectedWindow, Size,
};

type Selection = (WindowInstance, WindowIdentity);

#[derive(Debug)]
pub struct ArrangePreview {
    selected: Vec<Selection>,
    snapshots: Vec<WindowSnapshot>,
    minima: Vec<Option<Size>>,
    monitor: MonitorInfo,
    stacks: Vec<Vec<WindowId>>,
    candidates: CandidateSet,
}

impl ArrangePreview {
    pub fn candidates(&self) -> &[LayoutCandidate] {
        self.candidates.candidates()
    }

    pub fn work(&self) -> Rect {
        self.monitor.work_area
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrangeError {
    Snapshot(SnapshotError),
    Monitor(MonitorError),
    Layout(LayoutError),
    Ineligible(WindowId),
    InvalidCandidate,
    StalePreview,
    SaveFailed,
    Write {
        window: WindowId,
        outcome: WriteOutcome,
    },
}

impl ArrangeError {
    pub fn reason_code(&self) -> &'static str {
        match self {
            Self::Snapshot(error) => crate::window_actions::snapshot_error_code(error),
            Self::Monitor(error) => error.reason_code(),
            Self::Layout(LayoutError::PartialStack { .. }) => "partial_stack",
            Self::Layout(LayoutError::UnknownMinimumSize { .. }) => "unknown_minimum_size",
            Self::Layout(LayoutError::SearchLimit) => "search_limit",
            Self::Layout(LayoutError::EmptySelection) => "empty_selection",
            Self::Layout(_) => "layout_unavailable",
            Self::Ineligible(_) => "window_ineligible",
            Self::InvalidCandidate => "invalid_candidate",
            Self::StalePreview => "stale_preview",
            Self::SaveFailed => "undo_save_failed",
            Self::Write { outcome, .. } => outcome.reason_code(),
        }
    }
}

#[derive(Debug)]
#[must_use]
pub struct ArrangeOutcome {
    /// 失败后已尝试逐项恢复。保留未能恢复的原快照供撤销重试。
    pub failed: Option<ArrangeError>,
    pub affected: Vec<WindowIdentity>,
}

trait Desktop {
    fn snapshot(&self, selection: Selection) -> Result<(WindowSnapshot, Rect), ArrangeError>;
    fn monitor(&self, snapshot: &WindowSnapshot) -> Result<MonitorInfo, ArrangeError>;
    fn minimum(&self, snapshot: &WindowSnapshot, monitor: &MonitorInfo) -> Option<Size>;
    fn write(&self, snapshot: &WindowSnapshot, target: Rect) -> WriteOutcome;
    fn restore(&self, snapshot: &WindowSnapshot, actual: Rect) -> RestoreOutcome;
}

/// 选择项由选择源绑定实例身份，首项所在屏为目标。组名单必须完整。
pub fn preview(
    selected: &[Selection],
    stacks: &[&[WindowId]],
    local_only_apps: &[String],
) -> Result<ArrangePreview, ArrangeError> {
    preview_with_preferences(selected, stacks, local_only_apps, |_| None)
}

pub fn preview_with_preferences(
    selected: &[Selection],
    stacks: &[&[WindowId]],
    local_only_apps: &[String],
    prefer: impl FnMut(&WindowSnapshot) -> Option<Size>,
) -> Result<ArrangePreview, ArrangeError> {
    collect(
        &native::Windows::read_only(local_only_apps),
        selected,
        stacks,
        prefer,
    )
}

fn collect(
    desktop: &impl Desktop,
    selected: &[Selection],
    stacks: &[&[WindowId]],
    mut prefer: impl FnMut(&WindowSnapshot) -> Option<Size>,
) -> Result<ArrangePreview, ArrangeError> {
    let mut snapshots = Vec::with_capacity(selected.len());
    let mut windows = Vec::with_capacity(selected.len());
    let mut monitor = None;
    for (index, &entry) in selected.iter().enumerate() {
        let (instance, identity) = entry;
        if selected[..index].iter().any(|&(other, known)| {
            other.window_id == instance.window_id || known.hwnd() == identity.hwnd()
        }) {
            return Err(ArrangeError::Layout(LayoutError::DuplicateWindow {
                window: instance.window_id,
            }));
        }
        let (snapshot, current) = desktop.snapshot(entry)?;
        let current_monitor = desktop.monitor(&snapshot)?;
        if monitor
            .as_ref()
            .is_some_and(|first| *first != current_monitor)
        {
            return Err(ArrangeError::StalePreview);
        }
        monitor = Some(current_monitor);

        snapshots.push(snapshot);
        windows.push(SelectedWindow {
            id: instance.window_id,
            current,
            minimum: monitor
                .as_ref()
                .and_then(|area| desktop.minimum(&snapshot, area)),
            preferred_size: prefer(&snapshot),
        });
    }
    let monitor = monitor.ok_or(ArrangeError::Layout(LayoutError::EmptySelection))?;
    let candidates = solve_layout_candidates(LayoutInput {
        work_area: monitor.work_area,
        selected: &windows,
        stacks,
    })
    .map_err(ArrangeError::Layout)?;
    Ok(ArrangePreview {
        selected: selected.to_vec(),
        snapshots,
        minima: windows.iter().map(|window| window.minimum).collect(),
        monitor,
        stacks: stacks.iter().map(|members| members.to_vec()).collect(),
        candidates,
    })
}

/// 重验当前选择和预览依据。save 须在撤销待决组中记录全部原快照，
/// 失败时须撤回待决组并返回 false。返回成功时调用方提交 affected 子集。
#[allow(clippy::too_many_arguments)]
pub fn apply(
    preview: &ArrangePreview,
    candidate: usize,
    selected: &[Selection],
    stacks: &[&[WindowId]],
    local_only_apps: &[String],
    save: impl FnOnce(&[WindowSnapshot]) -> bool,
    write_logger: &dyn WindowWriteLogger,
    restore_logger: &dyn WindowRestoreLogger,
) -> Result<ArrangeOutcome, ArrangeError> {
    if selected != preview.selected
        || stacks
            .iter()
            .copied()
            .ne(preview.stacks.iter().map(Vec::as_slice))
    {
        return Err(ArrangeError::StalePreview);
    }
    execute(
        &native::Windows::with_loggers(local_only_apps, write_logger, restore_logger),
        preview,
        candidate,
        save,
    )
}

fn execute(
    desktop: &impl Desktop,
    preview: &ArrangePreview,
    candidate: usize,
    save: impl FnOnce(&[WindowSnapshot]) -> bool,
) -> Result<ArrangeOutcome, ArrangeError> {
    let plan = preview
        .candidates()
        .get(candidate)
        .ok_or(ArrangeError::InvalidCandidate)?;
    for ((&entry, expected), minimum) in preview
        .selected
        .iter()
        .zip(&preview.snapshots)
        .zip(&preview.minima)
    {
        if desktop.snapshot(entry)?.0 != *expected
            || desktop.monitor(expected)? != preview.monitor
            || desktop.minimum(expected, &preview.monitor) != *minimum
        {
            return Err(ArrangeError::StalePreview);
        }
    }
    if !save(&preview.snapshots) {
        return Err(ArrangeError::SaveFailed);
    }
    let mut touched = Vec::new();
    let failed = move_windows(desktop, preview, plan, &mut touched).err();
    if failed.is_some() {
        // 先恢复最后一次尝试的窗口。其余恢复失败也须保留给正式撤销。
        let mut remaining = Vec::new();
        for (snapshot, actual) in touched.into_iter().rev() {
            // 无可信回读或窗口已再次变化时，保留撤销项，避免覆盖新的手调。
            if !actual.is_some_and(|rect| {
                matches!(
                    desktop.restore(snapshot, rect),
                    RestoreOutcome::Succeeded { .. }
                )
            }) {
                remaining.push((snapshot, actual));
            }
        }
        remaining.reverse();
        touched = remaining;
    }
    Ok(ArrangeOutcome {
        failed,
        affected: touched
            .into_iter()
            .map(|(snapshot, _)| snapshot.identity)
            .collect(),
    })
}

fn move_windows<'a>(
    desktop: &impl Desktop,
    preview: &'a ArrangePreview,
    plan: &LayoutCandidate,
    touched: &mut Vec<(&'a WindowSnapshot, Option<Rect>)>,
) -> Result<(), ArrangeError> {
    for (&entry, snapshot) in preview.selected.iter().zip(&preview.snapshots) {
        let window = entry.0.window_id;
        let placement = plan
            .placements
            .iter()
            .find(|placement| placement.window == window)
            .ok_or(ArrangeError::InvalidCandidate)?;
        if desktop.snapshot(entry)?.0 != *snapshot {
            return Err(ArrangeError::StalePreview);
        }
        let outcome = desktop.write(snapshot, placement.target);
        if outcome.counts_as_affected() {
            touched.push((snapshot, outcome.actual()));
        }
        if !matches!(outcome, WriteOutcome::Succeeded { .. }) {
            return Err(ArrangeError::Write { window, outcome });
        }
    }
    Ok(())
}
