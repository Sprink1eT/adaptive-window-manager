use super::*;
use crate::window_snapshot::SnapshotError;
use crate::window_write::test_support::{blocked_check, margins, rect, snap};
use crate::window_write::WriteOutcome;

#[test]
fn 失败原因_进重试并可放弃() {
    // 总管回归 3：各类拒绝一律 confirm(false) 进 RetryRequired 后可 abandon，
    // 绝不因恢复失败把窗口说成已恢复。
    let original = original_snapshot(WindowState::Maximized);

    // 窗口已关闭。
    let fake = FakeRestore::default();
    fake.verify_results
        .borrow_mut()
        .push_back(Err(SnapshotError::WindowGone));
    assert_retry_then_abandon(
        &original,
        &fake,
        RestoreFailureReason::WindowGone,
        "window_gone",
    );

    // 替身窗口（身份令牌不符）。
    let fake = FakeRestore::default();
    fake.verify_results
        .borrow_mut()
        .push_back(Err(SnapshotError::IdentityMismatch));
    assert_retry_then_abandon(
        &original,
        &fake,
        RestoreFailureReason::IdentityMismatch,
        "identity_mismatch",
    );

    // 快照层其他错误原样保留在 Snapshot(_) 里。
    let fake = FakeRestore::default();
    fake.verify_results
        .borrow_mut()
        .push_back(Err(SnapshotError::DpiContext));
    assert_retry_then_abandon(
        &original,
        &fake,
        RestoreFailureReason::Snapshot(SnapshotError::DpiContext),
        "dpi_context",
    );

    // 提权/UIPI 拦截。
    let fake = FakeRestore::default();
    fake.elevation_results
        .borrow_mut()
        .push_back(Ok(blocked_check()));
    assert_retry_then_abandon(
        &original,
        &fake,
        RestoreFailureReason::ElevatedWindow,
        "elevated_window",
    );

    // 隐藏窗口。
    let fake = FakeRestore::default();
    fake.visible.borrow_mut().push_back(false);
    assert_retry_then_abandon(&original, &fake, RestoreFailureReason::Hidden, "hidden");

    // cloaked 窗口。
    let fake = FakeRestore::default();
    fake.cloaked.borrow_mut().push_back(true);
    assert_retry_then_abandon(&original, &fake, RestoreFailureReason::Cloaked, "cloaked");

    // SetWindowPlacement 后状态变了（回普通态而非原最大化）。
    let fake = FakeRestore::default();
    fake.readbacks.borrow_mut().push_back(Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    )));
    assert_retry_then_abandon(
        &original,
        &fake,
        RestoreFailureReason::StateMismatch,
        "state_mismatch",
    );

    // 状态对但 rcNormalPosition 被改，二者必有一不一致即不算成功。
    let fake = FakeRestore::default();
    let mut drifted = original;
    drifted.placement.normal_rect = [0, 0, 10, 10];
    fake.readbacks.borrow_mut().push_back(Ok(drifted));
    assert_retry_then_abandon(
        &original,
        &fake,
        RestoreFailureReason::StateMismatch,
        "state_mismatch",
    );
}

#[test]
fn 普通态恢复写入部分生效_不伪装成功() {
    // Partial 是失败：只能进重试，不得 confirm 成功。
    let original = original_snapshot(WindowState::Normal);
    let fake = FakeRestore::default();
    let partial = WriteOutcome::Partial {
        actual: rect(120, 120, 900, 600),
    };
    fake.write_outcomes.borrow_mut().push_back(partial);
    assert_retry_then_abandon(
        &original,
        &fake,
        RestoreFailureReason::WriteFailed(partial),
        "partial",
    );
}

#[test]
fn 结果原因码_成功与各类失败合法() {
    assert_eq!(
        RestoreOutcome::Succeeded {
            actual_state: WindowState::Normal,
            actual_visible: Some(rect(0, 0, 10, 10)),
        }
        .reason_code(),
        "succeeded"
    );
    for reason in [
        RestoreFailureReason::WindowGone,
        RestoreFailureReason::IdentityMismatch,
        RestoreFailureReason::ElevatedWindow,
        RestoreFailureReason::Hidden,
        RestoreFailureReason::Cloaked,
        RestoreFailureReason::StateMismatch,
        RestoreFailureReason::ApiFailure {
            api: "SetWindowPlacement",
            last_error: 5,
        },
    ] {
        let outcome = RestoreOutcome::Failed { reason };
        assert!(!outcome.is_succeeded());
        assert_code_valid(outcome.reason_code());
    }
}
