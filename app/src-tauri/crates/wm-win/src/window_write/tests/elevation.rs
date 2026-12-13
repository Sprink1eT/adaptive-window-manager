use super::super::test_support::*;
use super::super::*;
use crate::elevation::ElevationCheck;
use crate::window_snapshot::WindowState;
use wm_core::window_write::SkipReason;

#[test]
fn 正常态提权窗_拒绝且不写含已在目标处() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results.replace([blocked_check()].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::ElevatedWindow
        }
    );
    assert_eq!(entry.outcome.reason_code(), "elevated_window");
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(call_count(&fake, "restore"), 0);
    assert_eq!(call_count(&fake, "elevation"), 1);

    // 恰在目标容差内也要被拒，不能假报 Succeeded 进撤销栈。
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        target,
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results.replace([blocked_check()].into());
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::ElevatedWindow
        }
    );
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(call_count(&fake, "restore"), 0);
}

#[test]
fn 最大化与最小化提权窗_还原前拒绝() {
    for state in [WindowState::Maximized, WindowState::Minimized] {
        let fake = Fake::with_snapshots(vec![Ok(snap(
            state,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        ))]);
        fake.elevation_results.replace([blocked_check()].into());
        let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
        assert_eq!(
            outcome,
            WriteOutcome::Rejected {
                reason: WriteRejectReason::ElevatedWindow
            }
        );
        assert_eq!(entry.outcome.reason_code(), "elevated_window");
        assert!(!outcome.counts_as_affected());
        assert!(fake.set_outers.borrow().is_empty());
        assert_eq!(call_count(&fake, "restore"), 0);
        assert_eq!(call_count(&fake, "elevation"), 1);
    }
}

#[test]
fn 提权检查其他结论_分别映射拒绝原因() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results.replace(
        [ElevationCheck::AccessDenied {
            api: "OpenProcess",
            last_error: 5,
        }]
        .into(),
    );
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::ElevatedWindow
        }
    );
    assert_eq!(entry.outcome.reason_code(), "elevated_window");
    assert!(fake.set_outers.borrow().is_empty());

    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results
        .replace([ElevationCheck::ProcessGone].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::WindowGone
        }
    );
    assert_eq!(entry.outcome.reason_code(), "window_gone");
    assert!(fake.set_outers.borrow().is_empty());

    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results.replace(
        [ElevationCheck::QueryFailed {
            api: "GetTokenInformation",
            last_error: 1234,
        }]
        .into(),
    );
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::ApiFailure {
                api: "GetTokenInformation",
                last_error: 1234,
            }
        }
    );
    assert_eq!(entry.outcome.reason_code(), "api_failure");
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 隐藏与cloaked优先跳过_不查提权() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.visible.replace([false].into());
    fake.elevation_results.replace([blocked_check()].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Skipped {
            reason: SkipReason::Hidden,
            actual: Some(rect(100, 100, 1200, 800)),
        }
    );
    assert_eq!(call_count(&fake, "elevation"), 0);

    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.cloaked.replace([true].into());
    fake.elevation_results.replace([blocked_check()].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Skipped {
            reason: SkipReason::Cloaked,
            actual: Some(rect(100, 100, 1200, 800)),
        }
    );
    assert_eq!(call_count(&fake, "elevation"), 0);
    assert!(fake.set_outers.borrow().is_empty());
}
