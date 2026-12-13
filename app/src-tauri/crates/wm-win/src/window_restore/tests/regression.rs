use super::*;
use crate::window_snapshot::SnapshotError;
use crate::window_write::test_support::{identity, Fake, HANDLE};
use crate::window_write::{
    write_with_api, FailedStage, PlatformFailure, WriteOutcome, WriteRejectReason,
};
use wm_core::undo_history::UndoPhaseKind;

#[test]
fn 最大化与最小化_还原后写入失败仍可撤销恢复() {
    // 总管回归 1：真实写入引擎 SW_RESTORE 成功、SetWindowPos 被拒后
    // 报 FailedAfterChange(AfterRestore) 并计受影响；再经 UndoHistory
    // 走 undo + restore_window_snapshot 恢复回原状态与 rcNormalPosition。
    for state in [WindowState::Maximized, WindowState::Minimized] {
        let original = original_snapshot(state);
        let restored_visible = rect(100, 100, 1200, 800);
        let target = rect(200, 150, 1000, 700);
        let fake_write = Fake::with_snapshots(vec![
            Ok(original),
            Ok(snap(
                WindowState::Normal,
                restored_visible,
                margins(7, 0, 7, 7),
            )),
        ]);
        fake_write.set_results.replace(
            [Err(PlatformFailure {
                api: "SetWindowPos",
                last_error: 5,
            })]
            .into(),
        );
        let write_logger = CollectLogger::default();
        let write_outcome = write_with_api(&fake_write, HANDLE, &identity(), target, &write_logger);
        assert_eq!(
            write_outcome,
            WriteOutcome::FailedAfterChange {
                stage: FailedStage::AfterRestore,
                reason: WriteRejectReason::AccessDenied {
                    api: "SetWindowPos",
                    last_error: 5,
                },
                actual: Some(restored_visible),
            },
            "原状态 {state:?}"
        );
        assert!(write_outcome.counts_as_affected());
        assert_eq!(write_outcome.outcome_kind(), "failed_after_restore");
        assert_eq!(write_logger.0.borrow().len(), 1);

        let mut history = committed_history(&original, write_outcome.counts_as_affected());
        assert!(history.summary().can_undo);
        assert_eq!(history.summary().history_depth, 1);
        let (token, pending) = undo_next(&mut history);
        assert_eq!(pending, original);

        // 恢复阶段：placement 原样下发，重读快照三项全等才成功。
        let fake_restore = FakeRestore::default();
        fake_restore.readbacks.borrow_mut().push_back(Ok(original));
        let restore_write_logger = CollectLogger::default();
        let (outcome, _entry) = restore_logged(&fake_restore, &pending, &restore_write_logger);
        assert_eq!(
            outcome,
            RestoreOutcome::Succeeded {
                actual_state: state,
                actual_visible: if state == WindowState::Maximized {
                    Some(rect(0, 0, 2560, 1392))
                } else {
                    None
                },
            },
            "原状态 {state:?} 应恢复成功"
        );
        assert!(outcome.is_succeeded());
        let placements = fake_restore.placement_calls.borrow();
        assert_eq!(placements.len(), 1);
        assert_eq!(placements[0], original.placement);
        assert_eq!(
            placements[0].normal_rect,
            [111, 122, 1311, 922],
            "rcNormalPosition 必须原样下发"
        );
        drop(placements);

        history.confirm(&token, true).expect("确认恢复成功");
        let summary = history.summary();
        assert_eq!(summary.phase, UndoPhaseKind::Idle);
        assert!(!summary.can_undo);
        assert_eq!(summary.history_depth, 0);
    }
}

#[test]
fn 普通态_写后回读失败仍可撤销恢复原矩形() {
    // 总管回归 2：SetWindowPos 已生效但回读失败报
    // FailedAfterChange(AfterWrite, ReadbackFailed(_), None)，
    // 仍须 commit 进 UndoHistory 并能恢复回原可见矩形。
    let original = original_snapshot(WindowState::Normal);
    let original_visible = rect(100, 100, 1200, 800);
    let read_error = SnapshotError::ApiFailure {
        api: "GetWindowRect",
        hresult: -2147467259,
    };
    let fake_write = Fake::with_snapshots(vec![Ok(original), Err(read_error)]);
    let write_logger = CollectLogger::default();
    let write_outcome = write_with_api(
        &fake_write,
        HANDLE,
        &identity(),
        rect(200, 150, 1000, 700),
        &write_logger,
    );
    assert_eq!(
        write_outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::ReadbackFailed(read_error),
            actual: None,
        }
    );
    assert!(write_outcome.counts_as_affected());
    assert_eq!(write_outcome.outcome_kind(), "failed_after_write");
    assert_eq!(write_logger.0.borrow().len(), 1);

    let mut history = committed_history(&original, write_outcome.counts_as_affected());
    assert!(history.summary().can_undo);
    let (token, pending) = undo_next(&mut history);

    let fake_restore = FakeRestore::default();
    fake_restore
        .write_outcomes
        .borrow_mut()
        .push_back(WriteOutcome::Succeeded {
            actual: original_visible,
            changed: true,
        });
    let restore_write_logger = CollectLogger::default();
    let (outcome, _entry) = restore_logged(&fake_restore, &pending, &restore_write_logger);
    assert_eq!(
        outcome,
        RestoreOutcome::Succeeded {
            actual_state: WindowState::Normal,
            actual_visible: Some(original_visible),
        }
    );
    assert_eq!(
        fake_restore.written_targets.borrow().as_slice(),
        [original_visible],
        "普通态恢复必须写回原可见矩形"
    );
    assert!(fake_restore.placement_calls.borrow().is_empty());

    history.confirm(&token, true).expect("确认恢复成功");
    let summary = history.summary();
    assert_eq!(summary.phase, UndoPhaseKind::Idle);
    assert!(!summary.can_undo);
}
