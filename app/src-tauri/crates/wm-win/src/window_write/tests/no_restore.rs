//! 不还原写入（#168）：非普通态直接拒绝且绝不触发还原调用。
use super::super::test_support::*;
use super::super::*;
use crate::window_snapshot::WindowState;

fn write_no_restore(fake: &Fake, target: Rect) -> (WriteOutcome, WindowWriteLogEntry) {
    let logger = CollectLogger::default();
    let outcome = write_no_restore_with_api(fake, HANDLE, &identity(), target, &logger);
    let entries = logger.0.borrow();
    assert_eq!(entries.len(), 1, "每次写入必须恰记一条日志");
    (outcome, entries[0])
}

#[test]
fn 不还原_最大化最小化直接拒绝且不触发还原() {
    for state in [WindowState::Maximized, WindowState::Minimized] {
        let fake = Fake::with_snapshots(vec![Ok(snap(
            state,
            rect(100, 100, 800, 600),
            margins(8, 8, 8, 8),
        ))]);
        let (outcome, entry) = write_no_restore(&fake, rect(200, 150, 1000, 700));
        assert_eq!(
            outcome,
            WriteOutcome::Rejected {
                reason: WriteRejectReason::NonNormalState
            },
            "状态 {state:?} 应直接拒绝"
        );
        assert_eq!(entry.outcome.reason_code(), "non_normal_state");
        assert!(!outcome.counts_as_affected());
        assert_eq!(call_count(&fake, "restore"), 0, "绝不走 SW_RESTORE 路径");
        assert_eq!(call_count(&fake, "set"), 0, "拒绝时绝不设矩形");
    }
}

#[test]
fn 不还原_普通态写入并回读成功() {
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 800, 600),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(200, 150, 1000, 700),
            margins(8, 8, 8, 8),
        )),
    ]);
    let (outcome, _) = write_no_restore(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Succeeded {
            actual: rect(200, 150, 1000, 700),
            changed: true
        }
    );
    assert_eq!(call_count(&fake, "restore"), 0);
    assert_eq!(call_count(&fake, "set"), 1);
}

#[test]
fn 不还原_已在目标容差内为无操作成功() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(200, 150, 1000, 700),
        margins(8, 8, 8, 8),
    ))]);
    let (outcome, entry) = write_no_restore(&fake, rect(201, 149, 999, 701));
    assert!(matches!(
        outcome,
        WriteOutcome::Succeeded { changed: false, .. }
    ));
    assert_eq!(entry.outcome.reason_code(), "unchanged");
    assert!(!outcome.counts_as_affected());
    assert_eq!(call_count(&fake, "set"), 0, "无操作不得调用 SetWindowPos");
}
