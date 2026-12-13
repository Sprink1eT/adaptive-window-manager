use super::super::test_support::*;
use super::super::*;
use crate::window_snapshot::{SnapshotError, WindowState};

#[test]
fn 平台写失败_带错误码分拒绝类别() {
    let target = rect(200, 150, 1000, 700);
    for (last_error, expected) in [
        (
            5,
            WriteRejectReason::AccessDenied {
                api: "SetWindowPos",
                last_error: 5,
            },
        ),
        (
            1400,
            WriteRejectReason::ApiFailure {
                api: "SetWindowPos",
                last_error: 1400,
            },
        ),
    ] {
        let fake = Fake::with_snapshots(vec![Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        ))]);
        fake.set_results.replace(
            [Err(PlatformFailure {
                api: "SetWindowPos",
                last_error,
            })]
            .into(),
        );
        let (outcome, _) = write(&fake, target);
        assert_eq!(outcome, WriteOutcome::Rejected { reason: expected });
        assert!(!outcome.counts_as_affected());
        assert_eq!(fake.set_outers.borrow().len(), 1);
    }
}

#[test]
fn 回读超差用新边距重试一次成功() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(190, 150, 994, 697),
            margins(10, 0, 10, 10),
        )),
        Ok(snap(WindowState::Normal, target, margins(10, 0, 10, 10))),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::Succeeded {
            actual: target,
            changed: true
        }
    );
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(193, 150, 1014, 707), rect(190, 150, 1020, 710)]
    );
}

#[test]
fn 两次后仍超差_部分生效附实际矩形() {
    let clamped = rect(200, 150, 900, 650);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, clamped, margins(7, 0, 7, 7))),
        Ok(snap(WindowState::Normal, clamped, margins(7, 0, 7, 7))),
    ]);
    let (outcome, entry) = write(&fake, rect(200, 150, 500, 400));
    assert_eq!(outcome, WriteOutcome::Partial { actual: clamped });
    assert!(outcome.counts_as_affected());
    assert_eq!(outcome.outcome_kind(), "partial");
    assert_eq!(entry.outcome.reason_code(), "partial");
    assert_eq!(fake.set_outers.borrow().len(), 2);
}

#[test]
fn 回读身份变化与读取失败_已改动后失败不采信() {
    let target = rect(200, 150, 1000, 700);
    let mut foreign = snap(WindowState::Normal, target, margins(7, 0, 7, 7));
    foreign.identity = other_identity();
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(foreign),
    ]);
    let (outcome, entry) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::IdentityMismatch,
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(entry.actual, None);

    let read_error = SnapshotError::ApiFailure {
        api: "GetWindowRect",
        hresult: -2147467259,
    };
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Err(read_error),
    ]);
    let (outcome, entry) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::ReadbackFailed(read_error),
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(outcome.outcome_kind(), "failed_after_write");
    assert_eq!(entry.outcome.reason_code(), "readback_failed");
}

#[test]
fn 写后变最大化_已改动后失败且不再补写() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::StateChangedDuringWrite,
            actual: Some(rect(0, 0, 2560, 1392))
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 1);
}

#[test]
fn 回读身份复核失败_计受影响() {
    let target = rect(200, 150, 1000, 700);
    for error in [SnapshotError::WindowGone, SnapshotError::IdentityMismatch] {
        let fake = Fake::with_snapshots(vec![Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        ))]);
        fake.verify_results.replace([Ok(()), Err(error)].into());
        let (outcome, _) = write(&fake, target);
        let expected_reason = match error {
            SnapshotError::WindowGone => WriteRejectReason::WindowGone,
            _ => WriteRejectReason::IdentityMismatch,
        };
        assert_eq!(
            outcome,
            WriteOutcome::FailedAfterChange {
                stage: FailedStage::AfterWrite,
                reason: expected_reason,
                actual: None
            }
        );
        assert!(outcome.counts_as_affected());
        assert_eq!(fake.set_outers.borrow().len(), 1);
    }
}

#[test]
fn 重试设矩形失败_保留首次实际() {
    let first_actual = rect(190, 150, 994, 697);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Normal,
            first_actual,
            margins(10, 0, 10, 10),
        )),
    ]);
    fake.set_results.replace(
        [
            Ok(()),
            Err(PlatformFailure {
                api: "SetWindowPos",
                last_error: 5,
            }),
        ]
        .into(),
    );
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::AccessDenied {
                api: "SetWindowPos",
                last_error: 5
            },
            actual: Some(first_actual)
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 2);
}

#[test]
fn 重试后状态变化与回读失败_计受影响() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(190, 150, 994, 697),
            margins(10, 0, 10, 10),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::StateChangedDuringWrite,
            actual: Some(rect(0, 0, 2560, 1392))
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 2);

    let read_error = SnapshotError::ApiFailure {
        api: "GetWindowRect",
        hresult: -2147467259,
    };
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(190, 150, 994, 697),
            margins(10, 0, 10, 10),
        )),
        Err(read_error),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::ReadbackFailed(read_error),
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 2);
}
