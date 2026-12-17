//! 只执行许可状态机和静态样式断言。验收示例及 Windows 入口不属于此测试目标。

#[path = "../examples/auto_fit_check/hosted_permit.rs"]
mod hosted_permit;
#[path = "../examples/auto_fit_check/hosted_target_style.rs"]
mod hosted_target_style;

#[test]
fn hosted_target_has_the_regular_extended_style_required_by_production() {
    // wm-win 的常规窗口门禁明确接受 0，排除不激活窗和工具窗扩展标记。
    assert_eq!(
        std::hint::black_box(hosted_target_style::HOSTED_TARGET_EX_STYLE),
        0
    );
}

use hosted_permit::{Operation, Permit};

#[test]
fn wrong_target_multiple_candidates_and_reused_generation_close_the_gate() {
    let mut wrong = Permit::default();
    assert!(!wrong.observe(1, false));
    assert!(!wrong.approve(1, Operation::Fit));

    let mut multiple = Permit::default();
    assert!(multiple.observe(1, true));
    assert!(!multiple.observe(2, true));
    assert!(!multiple.approve(1, Operation::Fit));

    let mut replaced = Permit::default();
    assert!(replaced.observe((1, 1), true));
    assert!(!replaced.approve((1, 2), Operation::Fit));
    assert!(!replaced.consume(Operation::Fit, true, true, true));

    let mut destroyed = observed();
    assert!(destroyed.approve(1, Operation::Fit));
    destroyed.destroy(1);
    assert!(!destroyed.consume(Operation::Fit, true, true, true));
    assert!(!destroyed.healthy());
}

#[test]
fn pending_user_takeover_timeout_and_revoked_ownership_are_denied() {
    let mut pending = observed();
    assert!(pending.awaiting(Operation::Fit));
    assert!(!pending.consume(Operation::Fit, true, true, true));

    for (owned, controlled, unexpired) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        let mut permit = observed();
        assert!(permit.approve(1, Operation::Fit));
        assert!(!permit.consume(Operation::Fit, owned, controlled, unexpired));
        assert!(!permit.healthy());
        assert!(!permit.consume(Operation::Fit, true, true, true));
    }
}

#[test]
fn fit_then_undo_consume_their_permits_once_and_reject_a_retry() {
    let mut permit = moved();
    assert!(permit.awaiting(Operation::Undo));
    assert!(permit.approve(1, Operation::Undo));
    assert!(permit.consume(Operation::Undo, true, true, true));
    assert!(permit.healthy());
    assert!(!permit.consume(Operation::Undo, true, true, true));
    assert!(!permit.healthy());
    assert!(!permit.approve(1, Operation::Undo));

    let mut fit_retry = moved();
    assert!(!fit_retry.consume(Operation::Fit, true, true, true));
    assert!(!fit_retry.approve(1, Operation::Undo));
}

#[test]
fn denies_out_of_order_and_repeated_approval_without_recovery() {
    let mut out_of_order = observed();
    assert!(!out_of_order.approve(1, Operation::Undo));
    assert!(!out_of_order.approve(1, Operation::Fit));

    let mut repeated = observed();
    assert!(repeated.approve(1, Operation::Fit));
    assert!(!repeated.approve(1, Operation::Fit));
    assert!(!repeated.consume(Operation::Fit, true, true, true));

    let mut wrong_attempt = observed();
    assert!(wrong_attempt.approve(1, Operation::Fit));
    assert!(!wrong_attempt.consume(Operation::Undo, true, true, true));
    assert!(!wrong_attempt.consume(Operation::Fit, true, true, true));
}

fn observed() -> Permit<u32> {
    let mut permit = Permit::default();
    assert!(permit.observe(1, true));
    permit
}

fn moved() -> Permit<u32> {
    let mut permit = observed();
    assert!(permit.approve(1, Operation::Fit));
    assert!(permit.consume(Operation::Fit, true, true, true));
    permit
}
