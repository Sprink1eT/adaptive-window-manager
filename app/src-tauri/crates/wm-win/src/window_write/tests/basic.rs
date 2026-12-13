use super::super::test_support::*;
use super::super::*;
use crate::window_snapshot::{SnapshotError, WindowState};
use wm_core::frame_geometry::GeometryError;
use wm_core::window_write::SkipReason;

#[test]
fn 匿名标识_稳定且区分窗口() {
    assert_eq!(identity().anonymous_log_id(), identity().anonymous_log_id());
    assert_ne!(
        identity().anonymous_log_id(),
        other_identity().anonymous_log_id()
    );
    assert_ne!(
        identity().anonymous_log_id(),
        crate::window_snapshot::WindowIdentity::for_test(1, 11, 20, 1234).anonymous_log_id()
    );
}

#[test]
fn 无效目标_不碰平台() {
    let fake = Fake::default();
    let (outcome, entry) = write(&fake, rect(0, 0, 0, 600));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::InvalidTarget(GeometryError::InvalidSize)
        }
    );
    assert_eq!(entry.outcome.reason_code(), "invalid_target");
    assert_eq!(outcome.outcome_kind(), "rejected");
    assert!(!outcome.counts_as_affected());
    assert!(fake.calls.borrow().is_empty());

    let fake = Fake::default();
    let (outcome, _) = write(&fake, rect(i32::MAX, 0, 1, 600));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::InvalidTarget(GeometryError::Overflow)
        }
    );
    assert!(fake.calls.borrow().is_empty());
}

#[test]
fn 身份不符与窗口已关闭_拒绝且不写() {
    let fake = Fake::default();
    fake.verify_results
        .replace([Err(SnapshotError::IdentityMismatch)].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::IdentityMismatch
        }
    );
    assert_eq!(entry.outcome.reason_code(), "identity_mismatch");
    assert!(fake.set_outers.borrow().is_empty());

    let fake = Fake::default();
    fake.verify_results
        .replace([Err(SnapshotError::WindowGone)].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::WindowGone
        }
    );
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 快照身份与令牌不符_拒绝且不写() {
    let mut foreign = snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    );
    foreign.identity = other_identity();
    let fake = Fake::with_snapshots(vec![Ok(foreign)]);
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::IdentityMismatch
        }
    );
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 隐藏窗口_跳过且不写() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.visible.replace([false].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Skipped {
            reason: SkipReason::Hidden,
            actual: Some(rect(100, 100, 1200, 800))
        }
    );
    assert_eq!(entry.outcome.reason_code(), "hidden");
    assert_eq!(outcome.outcome_kind(), "skipped");
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(fake.call_index("restore"), None);
}

#[test]
fn cloaked窗口_跳过且不写() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.cloaked.replace([true].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Skipped {
            reason: SkipReason::Cloaked,
            actual: Some(rect(100, 100, 1200, 800))
        }
    );
    assert_eq!(entry.outcome.reason_code(), "cloaked");
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(fake.call_index("restore"), None);
}

#[test]
fn 普通态直接写_外框按边距补偿() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
    ]);
    let (outcome, entry) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::Succeeded {
            actual: target,
            changed: true
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(outcome.outcome_kind(), "succeeded");
    assert_eq!(entry.outcome.reason_code(), "succeeded");
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(193, 150, 1014, 707)]
    );
}

#[test]
fn 已在容差内_无操作成功不写() {
    // IC-1：普通态无操作 changed=false，不计受影响，不得进撤销栈。
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(201, 149, 1001, 699),
        margins(7, 0, 7, 7),
    ))]);
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Succeeded {
            actual: rect(201, 149, 1001, 699),
            changed: false
        }
    );
    assert!(!outcome.counts_as_affected());
    assert_eq!(outcome.outcome_kind(), "unchanged");
    assert_eq!(entry.outcome.reason_code(), "unchanged");
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 边距使外框溢出_拒绝且不写() {
    let mut snapshot = snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    );
    let crate::window_snapshot::WindowFrame::Current(frame) = &mut snapshot.frame else {
        panic!("预期当前边框");
    };
    frame.margins.left = i32::MAX;
    let fake = Fake::with_snapshots(vec![Ok(snapshot)]);
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::InvalidTarget(GeometryError::Overflow)
        }
    );
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn dpi上下文错误_完全没动拒绝() {
    let fake = Fake::with_snapshots(vec![Err(SnapshotError::DpiContext)]);
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::Snapshot(SnapshotError::DpiContext)
        }
    );
    assert_eq!(entry.outcome.reason_code(), "dpi_context");
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(fake.call_index("restore"), None);
}

#[test]
fn 结果种类与原因码_稳定且合法() {
    // 枚举全变体钉住 outcome_kind/reason_code，避免日志码漂移。
    let cases: [(WriteOutcome, &str, &str); 8] = [
        (
            WriteOutcome::Succeeded {
                actual: rect(0, 0, 10, 10),
                changed: true,
            },
            "succeeded",
            "succeeded",
        ),
        (
            WriteOutcome::Succeeded {
                actual: rect(0, 0, 10, 10),
                changed: false,
            },
            "unchanged",
            "unchanged",
        ),
        (
            WriteOutcome::Partial {
                actual: rect(0, 0, 10, 10),
            },
            "partial",
            "partial",
        ),
        (
            WriteOutcome::FailedAfterChange {
                stage: FailedStage::AfterRestore,
                reason: WriteRejectReason::RestoreNotEffective,
                actual: None,
            },
            "failed_after_restore",
            "restore_not_effective",
        ),
        (
            WriteOutcome::FailedAfterChange {
                stage: FailedStage::AfterWrite,
                reason: WriteRejectReason::ReadbackFailed(SnapshotError::WindowGone),
                actual: None,
            },
            "failed_after_write",
            "readback_failed",
        ),
        (
            WriteOutcome::Rejected {
                reason: WriteRejectReason::WindowGone,
            },
            "rejected",
            "window_gone",
        ),
        (
            WriteOutcome::Skipped {
                reason: SkipReason::Hidden,
                actual: None,
            },
            "skipped",
            "hidden",
        ),
        (
            WriteOutcome::Skipped {
                reason: SkipReason::Cloaked,
                actual: None,
            },
            "skipped",
            "cloaked",
        ),
    ];
    for (outcome, kind, code) in cases {
        assert_eq!(outcome.outcome_kind(), kind);
        assert_eq!(outcome.reason_code(), code);
        assert!(
            code.len() <= 48
                && code
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "原因码不合法: {code}"
        );
    }
}
