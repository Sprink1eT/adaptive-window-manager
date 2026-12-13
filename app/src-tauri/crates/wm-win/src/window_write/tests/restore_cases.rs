use super::super::test_support::*;
use super::super::*;
use crate::window_snapshot::{SnapshotError, WindowState};
use wm_core::frame_geometry::GeometryError;

#[test]
fn 最大化先还原再按还原态边距写() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::Succeeded {
            actual: target,
            changed: true
        }
    );
    assert!(fake.call_index("restore").unwrap() < fake.call_index("set").unwrap());
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(193, 150, 1014, 707)]
    );
}

#[test]
fn 最小化先还原再写() {
    let target = rect(120, 80, 1000, 600);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Minimized,
            rect(0, 0, 10, 10),
            margins(0, 0, 0, 0),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::Succeeded {
            actual: target,
            changed: true
        }
    );
    assert!(fake.call_index("restore").unwrap() < fake.call_index("set").unwrap());
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(113, 80, 1014, 607)]
    );
}

#[test]
fn 最大化后最小化_两次还原后写成功() {
    // WPF_RESTORETOMAXIMIZED：第一次还原只回到最大化，第二次才回普通态。
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Minimized,
            rect(0, 0, 10, 10),
            margins(0, 0, 0, 0),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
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
        fake.calls
            .borrow()
            .iter()
            .filter(|call| **call == "restore")
            .count(),
        2
    );
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(193, 150, 1014, 707)]
    );
}

#[test]
fn 还原后恰在容差_仍计受影响() {
    // IC-1 关键分支：SW_RESTORE 已改变 showCmd，即使普通框恰在目标容差内
    // 也必须 changed=true 进撤销栈，否则撤销会丢最大化态。
    let target = rect(200, 150, 1000, 700);
    for state in [WindowState::Maximized, WindowState::Minimized] {
        let fake = Fake::with_snapshots(vec![
            Ok(snap(state, rect(0, 0, 2560, 1392), margins(8, 8, 8, 8))),
            Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
        ]);
        let (outcome, entry) = write(&fake, target);
        assert_eq!(
            outcome,
            WriteOutcome::Succeeded {
                actual: target,
                changed: true
            },
            "还原后恰在容差: {state:?}"
        );
        assert!(outcome.counts_as_affected());
        assert_eq!(outcome.outcome_kind(), "succeeded");
        assert_eq!(entry.outcome.reason_code(), "succeeded");
        assert!(fake.set_outers.borrow().is_empty(), "不应再发 SetWindowPos");
        assert_eq!(call_count(&fake, "restore"), 1);
    }
}

#[test]
fn 还原无效_计受影响且不设矩形() {
    // 两次还原后仍是最大化：已发起还原，窗口可能已改变，必须计受影响。
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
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
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::RestoreNotEffective,
            actual: Some(rect(0, 0, 2560, 1392))
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(outcome.outcome_kind(), "failed_after_restore");
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(call_count(&fake, "restore"), 2);
}

#[test]
fn 还原后设矩形被拒_计受影响() {
    // 已还原成功，随后 SetWindowPos 被拒，窗口停在普通态。
    let restored_visible = rect(100, 100, 1200, 800);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            restored_visible,
            margins(7, 0, 7, 7),
        )),
    ]);
    fake.set_results.replace(
        [Err(PlatformFailure {
            api: "SetWindowPos",
            last_error: 5,
        })]
        .into(),
    );
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::AccessDenied {
                api: "SetWindowPos",
                last_error: 5
            },
            actual: Some(restored_visible)
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 1);
}

#[test]
fn 还原后身份复核失败_计受影响且不写() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Maximized,
        rect(0, 0, 2560, 1392),
        margins(8, 8, 8, 8),
    ))]);
    fake.verify_results
        .replace([Ok(()), Err(SnapshotError::WindowGone)].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::WindowGone,
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(fake.call_index("set"), None);
    assert!(fake.call_index("restore").is_some());
}

#[test]
fn 还原后不可见_计受影响且不写() {
    let restored_visible = rect(100, 100, 1200, 800);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            restored_visible,
            margins(7, 0, 7, 7),
        )),
    ]);
    fake.visible.replace([true, false].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::RestoreNotEffective,
            actual: Some(restored_visible)
        }
    );
    assert!(outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 还原后边距溢出_计受影响且不写() {
    let restored_visible = rect(100, 100, 1200, 800);
    let mut restored = snap(WindowState::Normal, restored_visible, margins(7, 0, 7, 7));
    let crate::window_snapshot::WindowFrame::Current(frame) = &mut restored.frame else {
        panic!("预期当前边框");
    };
    frame.margins.left = i32::MAX;
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(restored),
    ]);
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::InvalidTarget(GeometryError::Overflow),
            actual: Some(restored_visible)
        }
    );
    assert!(outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 还原后自相矛盾快照_不降级为拒绝() {
    // #121-2：prepare 返回普通态但无当前边框（自相矛盾）时，已还原必须
    // 报 FailedAfterChange，绝不能走旧 Rejected 把改动吞掉。
    let mut weird = snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    );
    weird.frame = crate::window_snapshot::WindowFrame::Minimized {
        raw_outer_edges: [0, 0, 10, 10],
    };
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(weird),
    ]);
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::Snapshot(SnapshotError::PlacementChanged),
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
}
