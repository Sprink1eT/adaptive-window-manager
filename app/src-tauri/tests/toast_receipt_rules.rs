//! 独立无窗测试目标，含纯规则和本轮隔离临时目录文件测试。
#[cfg(windows)]
#[path = "../examples/auto_fit_toast_check/fixture_cleanup.rs"]
mod fixture_cleanup;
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

#[test]
fn click_hint_uses_the_measured_region_instead_of_the_instruction_strip() {
    use wm_core::frame_geometry::Rect;
    let lower = Rect {
        x: 2228,
        y: 1236,
        width: 320,
        height: 192,
    };
    let region = Rect {
        x: 2228,
        y: 1284,
        width: 320,
        height: 89,
    };
    let hint = receipt_pair::click_hint_area(lower, region).unwrap();
    assert!(hint.y >= region.y);
    assert!(hint.y + hint.height <= region.y + region.height);
    assert_eq!(hint.y + hint.height / 2, region.y + region.height / 2);
    assert_eq!(hint.x + hint.width / 2, region.x + region.width / 2);
    assert_eq!(
        receipt_pair::click_hint_area(lower, Rect { y: 1235, ..region }),
        None
    );
}

#[test]
fn click_diagnostics_distinguish_a_missed_press_and_keep_no_pointer_coordinates() {
    use receipt_pair::{ClickSample, ClickTally};
    let mut tally = ClickTally::default();
    let valid = ClickSample {
        in_region: true,
        root_hit: true,
        foreground_kept: true,
        frames_kept: true,
    };
    assert_eq!(
        tally.record(
            true,
            ClickSample {
                in_region: false,
                ..valid
            }
        ),
        Err("outside_click_outside_region")
    );
    assert_eq!(
        (tally.down, tally.up, tally.inside, tally.root_hit),
        (1, 0, 0, 1)
    );
    assert!(!tally.paired);
    assert_eq!(
        tally.record(
            false,
            ClickSample {
                root_hit: false,
                ..valid
            }
        ),
        Err("outside_click_root_mismatch")
    );
    assert_eq!(
        (tally.down, tally.up, tally.inside, tally.root_hit),
        (1, 1, 1, 1)
    );
    assert_eq!(
        tally.record(
            false,
            ClickSample {
                foreground_kept: false,
                ..valid
            }
        ),
        Err("outside_click_foreground_changed")
    );
    assert_eq!(
        tally.record(
            false,
            ClickSample {
                frames_kept: false,
                ..valid
            }
        ),
        Err("outside_click_frame_changed")
    );
}

#[test]
fn cleanup_retries_only_temporary_windows_errors_and_has_a_fixed_budget() {
    use receipt_pair::cleanup_retry_ms;
    let waits: Vec<_> = (0..10)
        .filter_map(|n| cleanup_retry_ms(n, Some(32), false))
        .collect();
    assert_eq!(waits, [100, 200, 400, 800, 1400]);
    assert!(waits.iter().sum::<u64>() < 3000);
    assert_eq!(cleanup_retry_ms(0, Some(123), false), None);
    assert_eq!(cleanup_retry_ms(0, None, true), Some(100));
    assert_eq!(cleanup_retry_ms(5, None, true), None);
}

#[test]
fn clicks_queued_before_paint_or_in_its_tick_cannot_enter_the_pair() {
    let now = std::cell::Cell::new(10);
    let armed = receipt_pair::after_hint_tick(
        || {
            now.set(20);
            Ok::<(), ()>(())
        },
        || now.get(),
    )
    .unwrap();
    let mut pair = ReceiptPair::default();
    pair.arm(armed);
    assert!(!pair.in_window_for(19, 12_000));
    assert!(!pair.in_window_for(20, 12_000));
    assert!(pair.in_window_for(21, 12_000));
}

#[test]
fn failed_hint_paint_never_samples_an_arming_tick() {
    let result = receipt_pair::after_hint_tick(
        || Err("paint_failed"),
        || panic!("failed paint cannot arm a watch"),
    );
    assert_eq!(result, Err("paint_failed"));
}

#[test]
fn probe_does_not_create_during_the_accepted_release_tick_or_idle_window() {
    let ready = |now| receipt_pair::probe_can_start(now, 100, Some(100), 1000);
    assert_eq!(ready(100), Ok(false));
    assert_eq!(ready(1100), Ok(false));
    assert_eq!(ready(1399), Ok(false));
    assert_eq!(ready(1400), Ok(true));
}

#[test]
fn probe_rechecks_the_original_input_and_rejects_missing_or_uncredible_clocks() {
    let start = receipt_pair::probe_can_start;
    assert_eq!(
        start(1400, 100, Some(120), 1000),
        Err("baseline_input_changed")
    );
    assert_eq!(start(1400, 100, None, 1000), Err("baseline_input_read"));
    assert_eq!(
        start(99, 100, Some(100), 1000),
        Err("probe_input_clock_unverified")
    );
    let accepted = u32::MAX - 499;
    assert_eq!(start(799, accepted, Some(accepted), 1000), Ok(false));
    assert_eq!(start(800, accepted, Some(accepted), 1000), Ok(true));
}

#[test]
fn anonymous_observation_skips_keep_only_whitelisted_counters() {
    let mut notes = receipt_pair::ObservationCounts::default();
    for code in [
        "interaction_unknown",
        "permission_denied",
        "duplicate_event",
        "unlisted_user_specific_reason",
        "unknown_origin",
        "existing_at_startup",
    ] {
        notes.note(code);
    }
    assert_eq!(
        (
            notes.interaction_unknown,
            notes.permission_denied,
            notes.duplicate_event,
            notes.unknown_origin,
            notes.existing_at_startup,
            notes.permission_unknown,
            notes.other
        ),
        (1, 1, 1, 1, 1, 0, 1),
    );
}

#[test]
fn verified_auxiliary_candidate_never_completes_observation_or_renews_deadline() {
    let mut counts = receipt_pair::ObservationCounts::default();
    assert_eq!(counts.candidate(true, false, true), Ok(false));
    assert_eq!(counts.auxiliary_candidate, 1);
    assert_eq!(
        counts.candidate(false, true, false),
        Err("target_observation_timeout")
    );
    assert_eq!(counts.candidate(true, true, false), Ok(true));
}

#[test]
fn unmatched_candidate_without_verified_auxiliary_identity_fails() {
    let mut counts = receipt_pair::ObservationCounts::default();
    assert_eq!(
        counts.candidate(true, false, false),
        Err("target_observation_wrong_candidate")
    );
    assert_eq!(counts.auxiliary_candidate, 0);
    assert_eq!(counts.unexpected_candidate, 1);
}

#[test]
fn auxiliary_requires_its_setup_identity_and_a_fresh_validation() {
    use receipt_pair::cached_auxiliary_matches;
    let cached = [(41, 1), (52, 4)];
    assert!(cached_auxiliary_matches(&cached, &(41, 1), |known| *known == (41, 1)));
    assert!(!cached_auxiliary_matches(&cached, &(52, 4), |_| false));
    assert!(!cached_auxiliary_matches(&cached, &(41, 2), |_| panic!(
        "uncached generation must not be queried"
    )));
    assert!(!cached_auxiliary_matches(&cached, &(63, 1), |_| panic!(
        "late window must not be queried"
    )));
}
