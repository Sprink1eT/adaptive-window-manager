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
    assert!(!pair.in_window(u32::MAX - 11));
    assert!(!pair.in_window(u32::MAX - 10));
    assert!(pair.in_window(0));
    assert!(pair.in_window(7989));
    assert!(!pair.in_window(7990));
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
