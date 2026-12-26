//! 一次明确的用户动作对应至多一次不激活写入。只持有这一次试用的撤销快照。
use super::comparison::Comparison;
use super::desktop::Target;
use std::{
    cell::Cell,
    thread::sleep,
    time::{Duration, Instant},
};
pub const WAIT_LIMIT: Duration = Duration::from_secs(5);
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use wm_core::frame_geometry::Rect;
use wm_win::{
    window_actions::write_snapshot_rect_no_restore,
    window_snapshot::WindowIdentity,
    window_write::{WindowWriteLogEntry, WindowWriteLogger, WriteOutcome},
};

#[derive(Clone)]
pub struct Trial {
    // 含原始可见框、外框、placement 和 show_cmd。写入前已有完整的单项撤销记录。
    pub original: Target,
    pub applied: Option<Target>,
}

pub enum ResultKind {
    Applied { exact: bool },
    Restored,
    Negligible,
    Unchanged,
    Refused,
    Uncertain,
}

struct Guard<'a> {
    expected: &'a Target,
    foreground: usize,
    sent: Cell<bool>,
    started: Instant,
}

impl WindowWriteLogger for Guard<'_> {
    fn record_window_write(&self, _: &WindowWriteLogEntry) {}
    fn before_position_attempt(&self, id: &WindowIdentity) -> bool {
        if self.sent.get()
            || id != &self.expected.snap.identity
            || self.expected.current().as_ref() != Some(self.expected)
            || self.started.elapsed() >= WAIT_LIMIT
            || unsafe { GetForegroundWindow() }.0 as usize != self.foreground
        {
            return false;
        }
        self.sent.set(true);
        true
    }
}

impl Trial {
    pub fn new(original: Target) -> Self {
        Self {
            original,
            applied: None,
        }
    }

    // 在工作线程调用。预览窗成为前台后依然核对原目标，不依赖切回它。
    pub fn perform(&mut self, preview: &Comparison, foreground: usize) -> ResultKind {
        if preview.sample != self.original.sample || !preview.actionable() || foreground == 0 {
            return ResultKind::Refused;
        }
        let (before, goal) = match self.applied.as_ref() {
            Some(after) => (after, self.original.sample.frame),
            None => (&self.original, preview.suggested),
        };
        let guard = Guard {
            expected: before,
            foreground,
            sent: Cell::new(false),
            started: Instant::now(),
        };
        if before.current().as_ref() != Some(before) {
            return ResultKind::Refused;
        }
        // 撤销也走只写一次的路径。把当前应有的写后快照交给引擎匹配，防止覆盖新的手调。
        let outcome = write_snapshot_rect_no_restore(&before.snap, goal, &guard);
        if !guard.sent.get() {
            return ResultKind::Refused;
        }

        // DWM 可比外框晚刷新。只复读，不再次移动。必须能把实际值归因于本次动作。
        let Some(after) = stable_readback(before, goal, outcome) else {
            return ResultKind::Uncertain;
        };
        let actual = after.sample.frame;
        if actual == before.sample.frame {
            return ResultKind::Unchanged;
        }
        if actual == self.original.sample.frame {
            if after.snap != self.original.snap {
                return ResultKind::Uncertain;
            }
            self.applied = None;
            return ResultKind::Restored;
        }
        // 与底层写入共用容差，避免给用户一个永远无法执行的撤销按钮。
        if !super::comparison::meaningfully_different(self.original.sample.frame, actual) {
            self.applied = None;
            return ResultKind::Negligible;
        }
        let exact = actual == goal;
        self.applied = Some(after);
        ResultKind::Applied { exact }
    }
}

fn stable_readback(before: &Target, goal: Rect, outcome: WriteOutcome) -> Option<Target> {
    sleep(Duration::from_millis(110));
    let first = before.current()?;
    sleep(Duration::from_millis(70));
    let after = before.current()?;
    let actual = after.sample.frame;
    if first != after
        || (actual != goal && outcome.actual() != Some(actual) && actual != before.sample.frame)
    {
        return None;
    }
    Some(after)
}
