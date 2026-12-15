//! 恢复执行器单测共享 fake 与历史辅助。

mod failures;
mod regression;

use super::*;
use crate::window_snapshot::SnapshotError;
use crate::window_write::test_support::{margins, rect, snap, CollectLogger, HANDLE};
use crate::window_write::PlatformFailure;
use std::cell::RefCell;
use std::collections::VecDeque;
use wm_core::undo_history::{Token, UndoHistory};

/// 拼一份带标志性 placement 的原快照：恢复时必须原样传给 SetWindowPlacement，
/// 且重读核验必须对上这份 normal_rect，而不是任意一张快照。
pub(super) fn original_snapshot(state: WindowState) -> WindowSnapshot {
    let visible = match state {
        WindowState::Normal => rect(100, 100, 1200, 800),
        WindowState::Maximized => rect(0, 0, 2560, 1392),
        WindowState::Minimized => rect(0, 0, 10, 10),
    };
    let snap_margins = if state == WindowState::Maximized {
        margins(8, 8, 8, 8)
    } else {
        margins(7, 0, 7, 7)
    };
    let mut snapshot = snap(state, visible, snap_margins);
    snapshot.placement.show_cmd = match state {
        WindowState::Normal => 1,
        WindowState::Maximized => 3,
        WindowState::Minimized => 2,
    };
    snapshot.placement.flags = 7;
    snapshot.placement.normal_rect = [111, 122, 1311, 922];
    snapshot
}

#[derive(Default)]
pub(super) struct FakeRestore {
    pub(super) verify_results: RefCell<VecDeque<Result<(), SnapshotError>>>,
    pub(super) elevation_results: RefCell<VecDeque<Result<ElevationCheck, SnapshotError>>>,
    pub(super) visible: RefCell<VecDeque<bool>>,
    pub(super) cloaked: RefCell<VecDeque<bool>>,
    pub(super) placements: RefCell<VecDeque<Result<(), PlatformFailure>>>,
    pub(super) readbacks: RefCell<VecDeque<Result<WindowSnapshot, SnapshotError>>>,
    pub(super) write_outcomes: RefCell<VecDeque<WriteOutcome>>,
    pub(super) placement_calls: RefCell<Vec<WindowPlacement>>,
    pub(super) written_targets: RefCell<Vec<Rect>>,
    /// 不还原写入队列与调用留痕（S-2 回归：与普通写入严格分开计数）。
    pub(super) write_no_restore_outcomes: RefCell<VecDeque<WriteOutcome>>,
    pub(super) written_no_restore_targets: RefCell<Vec<Rect>>,
}

impl RestoreApi for FakeRestore {
    fn verify_identity(&self, _: HWND, _: &WindowIdentity) -> Result<(), SnapshotError> {
        self.verify_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(()))
    }

    fn read_snapshot(&self, _: HWND) -> Result<WindowSnapshot, SnapshotError> {
        self.readbacks
            .borrow_mut()
            .pop_front()
            .expect("fake 回读快照队列已用完")
    }

    fn check_elevation(
        &self,
        _: HWND,
        _: &WindowIdentity,
    ) -> Result<ElevationCheck, SnapshotError> {
        self.elevation_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(ElevationCheck::Writable))
    }

    fn is_visible(&self, _: HWND) -> bool {
        self.visible.borrow_mut().pop_front().unwrap_or(true)
    }

    fn is_cloaked(&self, _: HWND) -> bool {
        self.cloaked.borrow_mut().pop_front().unwrap_or(false)
    }

    fn write_rect(
        &self,
        _: HWND,
        _: &WindowIdentity,
        target: Rect,
        _: &dyn WindowWriteLogger,
    ) -> WriteOutcome {
        self.written_targets.borrow_mut().push(target);
        self.write_outcomes
            .borrow_mut()
            .pop_front()
            .expect("fake 写入结果队列已用完")
    }

    fn write_rect_no_restore(
        &self,
        _: HWND,
        _: &WindowIdentity,
        target: Rect,
        _: &dyn WindowWriteLogger,
    ) -> WriteOutcome {
        self.written_no_restore_targets.borrow_mut().push(target);
        self.write_no_restore_outcomes
            .borrow_mut()
            .pop_front()
            .expect("fake 不还原写入结果队列已用完")
    }

    fn set_placement(&self, _: HWND, placement: &WindowPlacement) -> Result<(), PlatformFailure> {
        self.placement_calls.borrow_mut().push(*placement);
        self.placements.borrow_mut().pop_front().unwrap_or(Ok(()))
    }
}

#[derive(Default)]
pub(super) struct CollectRestoreLogger(pub(super) RefCell<Vec<WindowRestoreLogEntry>>);

impl WindowRestoreLogger for CollectRestoreLogger {
    fn record_window_restore(&self, entry: &WindowRestoreLogEntry) {
        self.0.borrow_mut().push(*entry);
    }
}

/// 跑一次恢复并断言恰记一条日志，日志与结果、目标状态一致。
pub(super) fn restore_logged(
    fake: &FakeRestore,
    snapshot: &WindowSnapshot,
    write_logger: &dyn WindowWriteLogger,
) -> (RestoreOutcome, WindowRestoreLogEntry) {
    let logger = CollectRestoreLogger::default();
    let outcome = restore_with_api(fake, HANDLE, snapshot, write_logger, &logger);
    let entries = logger.0.borrow();
    assert_eq!(entries.len(), 1, "每次恢复必须恰记一条日志");
    let entry = entries[0];
    assert_eq!(entry.window_log_id, snapshot.identity.anonymous_log_id());
    assert_eq!(entry.target_state, snapshot.state);
    assert_eq!(entry.outcome, outcome);
    assert_code_valid(outcome.reason_code());
    (outcome, entry)
}

pub(super) fn assert_code_valid(code: &str) {
    assert!(
        !code.is_empty()
            && code.len() <= 48
            && code
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
        "稳定码不合法: {code}"
    );
}

/// 提交一份只含本窗的历史（受影响与否由调用方按真实写入结论决定）。
pub(super) fn committed_history(
    snapshot: &WindowSnapshot,
    affected: bool,
) -> UndoHistory<WindowIdentity, WindowSnapshot> {
    let mut history = UndoHistory::new(20).expect("容量非零");
    let token = history.begin().expect("开始待决组");
    history
        .record(&token, snapshot.identity, *snapshot)
        .expect("记录原快照");
    let ids = if affected {
        vec![snapshot.identity]
    } else {
        Vec::new()
    };
    history.commit(&token, &ids).expect("提交受影响子集");
    history
}

/// 进入撤销并取出唯一一项，返回尝试凭证与快照副本。
pub(super) fn undo_next(
    history: &mut UndoHistory<WindowIdentity, WindowSnapshot>,
) -> (Token, WindowSnapshot) {
    history.undo().expect("开始撤销");
    let (token, _key, snapshot) = history.next_item().expect("取下一项");
    (token, *snapshot)
}

/// 断言恢复失败后 confirm(false) 进入 RetryRequired 且可 abandon 回 Idle。
pub(super) fn assert_retry_then_abandon(
    snapshot: &WindowSnapshot,
    fake: &FakeRestore,
    expected_reason: RestoreFailureReason,
    expected_code: &str,
) {
    let mut history = committed_history(snapshot, true);
    let (token, pending) = undo_next(&mut history);
    let write_logger = CollectLogger::default();
    let (outcome, _entry) = restore_logged(fake, &pending, &write_logger);
    assert_eq!(
        outcome,
        RestoreOutcome::Failed {
            reason: expected_reason
        }
    );
    assert!(!outcome.is_succeeded());
    assert_eq!(outcome.reason_code(), expected_code);
    assert_code_valid(expected_code);

    history.confirm(&token, false).expect("确认失败");
    let summary = history.summary();
    assert_eq!(
        summary.phase,
        wm_core::undo_history::UndoPhaseKind::RetryRequired
    );
    assert_eq!(summary.failed_count, 1);
    assert_eq!(summary.active_item_count, 0);

    let round = history.retry_state().expect("读取失败轮").0.clone();
    let abandoned = history.abandon(&round).expect("放弃失败项");
    assert_eq!(abandoned.len(), 1);
    assert_eq!(abandoned[0].1, *snapshot);
    let summary = history.summary();
    assert_eq!(summary.phase, wm_core::undo_history::UndoPhaseKind::Idle);
    assert!(!summary.can_undo);
}

#[test]
fn 不还原恢复_当前非普通态拒绝且零还原写入() {
    // 原快照普通态；当前窗被外部最小化/最大化时，不还原写入被引擎以
    // NonNormalState 拒绝，恢复层绝不回退普通写入（零 SW_RESTORE 路径）。
    let snapshot = original_snapshot(WindowState::Normal);
    let fake = FakeRestore::default();
    fake.write_no_restore_outcomes
        .borrow_mut()
        .push_back(WriteOutcome::Rejected {
            reason: crate::window_write::WriteRejectReason::NonNormalState,
        });
    let write_logger = CollectLogger::default();
    let restore_logger = CollectRestoreLogger::default();
    let outcome =
        restore_no_restore_with_api(&fake, HANDLE, &snapshot, &write_logger, &restore_logger);
    assert_eq!(
        outcome,
        RestoreOutcome::Failed {
            reason: RestoreFailureReason::WriteFailed(WriteOutcome::Rejected {
                reason: crate::window_write::WriteRejectReason::NonNormalState,
            }),
        }
    );
    assert_eq!(outcome.reason_code(), "non_normal_state");
    // 普通写入（可还原路径）零调用：绝不触发 SW_RESTORE。
    assert!(fake.written_targets.borrow().is_empty());
    assert_eq!(
        *fake.written_no_restore_targets.borrow(),
        vec![rect(100, 100, 1200, 800)]
    );
    assert_eq!(restore_logger.0.borrow().len(), 1);
}
