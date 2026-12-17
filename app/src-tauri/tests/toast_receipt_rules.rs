//! 独立纯测试目标。只编译样式和时间/消息状态规则。
#[path = "../examples/auto_fit_toast_check/receipt_pair.rs"]
mod receipt_pair;
#[path = "../examples/auto_fit_toast_check/target_style.rs"]
mod target_style;

use receipt_pair::ReceiptPair;

#[test]
fn stale_equal_and_expired_messages_do_not_enter_the_pair() {
    let mut pair = ReceiptPair::default();
    pair.arm(u32::MAX - 10);
    assert!(!pair.in_window_for(u32::MAX - 11, 8_000));
    assert!(!pair.in_window_for(u32::MAX - 10, 8_000));
    assert!(pair.in_window_for(0, 8_000));
    assert!(pair.in_window_for(7989, 8_000));
    assert!(!pair.in_window_for(7990, 8_000));
}

#[test]
fn one_valid_press_followed_by_a_valid_release_completes_the_pair() {
    let mut pair = ReceiptPair::default();
    assert_eq!(pair.advance(true, true), None);
    assert_eq!(pair.advance(false, true), Some(true));
}

#[test]
fn release_first_duplicate_and_invalid_geometry_fail() {
    assert_eq!(ReceiptPair::default().advance(false, true), Some(false));
    assert_eq!(ReceiptPair::default().advance(true, false), Some(false));
    let mut duplicate = ReceiptPair::default();
    assert_eq!(duplicate.advance(true, true), None);
    assert_eq!(duplicate.advance(true, true), Some(false));
    let mut wrong_region = ReceiptPair::default();
    assert_eq!(wrong_region.advance(true, true), None);
    assert_eq!(wrong_region.advance(false, false), Some(false));
}

#[test]
fn user_exit_after_queued_success_still_cancels() {
    assert!(receipt_pair::exit_requests_cancel(None, true));
}

#[test]
fn confirmed_exit_is_unsuccessful_if_cancellation_already_arrived() {
    assert_eq!(receipt_pair::confirmed_exit(0, Some(0), true), 1);
}

#[test]
fn worker_exit_after_cleanup_compares_both_codes() {
    assert!(!receipt_pair::exit_requests_cancel(Some(0), true));
    assert!(receipt_pair::exit_requests_cancel(Some(0), false));
    assert_eq!(receipt_pair::confirmed_exit(0, Some(0), false), 0);
    assert_eq!(receipt_pair::confirmed_exit(1, Some(1), false), 1);
    assert_eq!(receipt_pair::confirmed_exit(0, Some(1), false), 2);
    assert_eq!(receipt_pair::confirmed_exit(0, None, false), 2);
}

#[test]
fn activation_on_mouse_down_does_not_set_the_quiet_baseline() {
    let mut pair = ReceiptPair::default();
    let down = pair.advance(true, true);
    assert_eq!(
        receipt_pair::confirmed_release_tick(down == Some(true), true, 0, Some(100)),
        None
    );
    let up = pair.advance(false, true);
    assert_eq!(
        receipt_pair::confirmed_release_tick(up == Some(true), true, 113, Some(113)),
        Some(113)
    );
}

#[test]
fn input_after_the_confirmed_release_is_not_used_as_a_replacement_baseline() {
    assert_eq!(
        receipt_pair::confirmed_release_tick(true, true, 113, Some(120)),
        None
    );
    assert_eq!(
        receipt_pair::confirmed_release_tick(true, false, 113, Some(113)),
        None
    );
    assert_eq!(
        receipt_pair::confirmed_release_tick(true, true, 113, None),
        None
    );
}

#[test]
fn isolated_height_log_counts_only_fixed_outcomes_and_epoch_hits() {
    let mut counts = receipt_pair::HeightLogCounts::default();
    for line in [
        "[1] toast surface height outcome=Applied changed=true",
        "[2] toast surface height outcome=Limited changed=false",
        "[3] toast surface height outcome=internal reason=dispatch",
        "[4] toast surface height outcome=inactive",
        "[5] some text mentions toast surface height outcome=Applied",
        "[6] some text includes surfaceEpoch and surfaceEpoch",
    ] {
        counts.observe(line);
    }
    assert_eq!((counts.verified, counts.internal, counts.epoch), (2, 1, 2));
}

#[test]
fn worker_does_not_credit_an_earlier_release_after_other_input() {
    let mut pair = ReceiptPair::default();
    assert_eq!(pair.advance(true, true), None);
    let confirmed = pair.advance(false, true) == Some(true);
    let released_at =
        receipt_pair::confirmed_release_tick(confirmed, true, 260, Some(260)).unwrap();

    assert_eq!(
        receipt_pair::confirmed_release_tick(true, true, released_at, Some(261)),
        None
    );
    assert_eq!(
        receipt_pair::confirmed_release_tick(true, true, released_at, Some(260)),
        Some(260)
    );
}
