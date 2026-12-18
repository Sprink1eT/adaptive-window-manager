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
    use retirement_rules::{retirement_signal, ExitRequest, RetirementSignal};
    assert_eq!(
        retirement_signal(ExitRequest::Process(None), true, true),
        RetirementSignal::Cancel
    );
}

#[test]
fn worker_exit_after_cleanup_requires_completed_retirement_signal() {
    use retirement_rules::{
        retirement_signal, ExitRequest, RetirementSignal, PHASE_FINISHED, RETIREMENT_FINISHED,
    };
    assert_eq!(
        retirement_signal(ExitRequest::Process(Some(PHASE_FINISHED)), false, false),
        RetirementSignal::Start
    );
    assert_eq!(
        retirement_signal(ExitRequest::Process(Some(PHASE_FINISHED)), true, false),
        RetirementSignal::Cancel
    );
    assert_eq!(
        retirement_signal(ExitRequest::Process(Some(RETIREMENT_FINISHED)), false, true),
        RetirementSignal::Cancel
    );
    assert_eq!(
        retirement_signal(ExitRequest::Process(Some(RETIREMENT_FINISHED)), true, false),
        RetirementSignal::Cancel
    );
    assert_eq!(
        retirement_signal(ExitRequest::Process(Some(RETIREMENT_FINISHED)), true, true),
        RetirementSignal::Finish
    );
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
    assert_eq!(start(1400, 100, Some(120), 1000), Ok(false));
    assert_eq!(start(1420, 100, Some(120), 1000), Ok(true));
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
fn preparation_retry_keeps_original_deadline_and_demands_full_idle_after_new_release() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let deadline = now + Duration::from_secs(5);
    let mut prep = receipt_pair::Preparation::new(deadline);
    assert_eq!(prep.retry(deadline), Err("probe_input_idle_timeout"));
    assert_eq!(prep.retry(now + Duration::from_secs(3)), Ok(deadline));

    let mut pair = ReceiptPair::default();
    pair.arm(3100);
    assert_eq!(pair.entry_button(0x0201, true, 3200), Ok(Some(true)));
    assert_eq!(pair.advance(true, true), None);
    assert_eq!(pair.entry_button(0x0202, true, 3300), Ok(Some(false)));
    assert_eq!(pair.advance(false, true), Some(true));
    let tick = receipt_pair::confirmed_release_tick(true, true, 3300, Some(3300)).unwrap();
    assert_eq!(
        receipt_pair::probe_can_start(4599, tick, Some(tick), 1000),
        Ok(false)
    );
    assert_eq!(
        receipt_pair::probe_can_start(4600, tick, Some(tick), 1000),
        Ok(true)
    );
}

#[test]
fn preparation_has_only_one_retry() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let deadline = now + Duration::from_secs(5);
    let mut prep = receipt_pair::Preparation::new(deadline);
    assert_eq!(prep.retry(now), Ok(deadline));
    assert_eq!(
        prep.retry(now + Duration::from_millis(1)),
        Err("entry_retry_used")
    );
}

#[test]
fn preparation_retry_cannot_change_windows() {
    for wrong_button in [0x0201, 0x0202] {
        let mut pair = ReceiptPair::default();
        pair.arm(100);
        if wrong_button == 0x0202 {
            assert_eq!(pair.entry_button(0x0201, true, 101), Ok(Some(true)));
            assert_eq!(pair.advance(true, true), None);
        }
        assert_eq!(
            pair.entry_button(wrong_button, false, 102),
            Err("entry_wrong_window")
        );
        assert_eq!(
            pair.entry_button(0x0201, true, 103),
            Err("entry_unexpected_input")
        );
        assert_eq!(
            pair.entry_button(0x0202, true, 104),
            Err("entry_unexpected_input")
        );
    }
    assert_eq!(
        receipt_pair::confirmed_release_tick(true, false, 102, Some(102)),
        None
    );
}

#[test]
fn preparation_retry_requires_fresh_down_and_up() {
    let mut pair = ReceiptPair::default();
    pair.arm(101);
    for tick in [99, 100, 101] {
        assert_eq!(pair.entry_button(0x0201, true, tick), Ok(None));
        assert_eq!(pair.entry_button(0x0202, true, tick), Ok(None));
    }
    assert_eq!(pair.entry_button(0x0202, true, 102), Ok(Some(false)));
    assert_eq!(pair.advance(false, true), Some(false));
    assert_eq!(pair.entry_button(0x0201, true, 110), Ok(Some(true)));
    assert_eq!(
        pair.entry_button(0x0202, true, 109),
        Err("entry_click_pair_invalid")
    );
}

#[test]
fn preparation_retry_is_closed_as_soon_as_any_probe_starts() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let mut prep = receipt_pair::Preparation::new(now + Duration::from_secs(5));
    prep.start_probe();
    assert_eq!(prep.retry(now), Err("entry_probe_started"));
}

#[test]
fn entry_rejects_unexpected_input_before_left_down_including_same_tick() {
    for message in [
        0x0100, // WM_KEYDOWN
        0x0204, // WM_RBUTTONDOWN
        0x020a, // WM_MOUSEWHEEL
        0x0203, // WM_LBUTTONDBLCLK
        0x00a1, // WM_NCLBUTTONDOWN
        0x0240, // WM_TOUCH
        0x0245, // WM_POINTERUPDATE
        0x0246, // WM_POINTERDOWN
    ] {
        for tick in [100, 101, 102] {
            let mut pair = ReceiptPair::default();
            pair.arm(100);
            assert_eq!(
                pair.entry_button(message, true, tick),
                Err("entry_unexpected_input")
            );
            assert_eq!(
                pair.entry_button(0x0201, true, 102),
                Err("entry_unexpected_input")
            );
            assert_eq!(
                pair.entry_button(0x0202, true, 104),
                Err("entry_unexpected_input")
            );
        }
    }
}

#[test]
fn entry_rejects_unexpected_input_between_left_down_and_up() {
    for message in [0x0101, 0x0203, 0x0205, 0x020e, 0x0247] {
        for tick in [102, 103] {
            let mut pair = ReceiptPair::default();
            pair.arm(100);
            let down = pair.entry_button(0x0201, true, 102).unwrap().unwrap();
            assert_eq!(pair.advance(down, true), None);
            assert_eq!(
                pair.entry_button(message, true, tick),
                Err("entry_unexpected_input")
            );
            assert_eq!(
                pair.entry_button(0x0202, true, 104),
                Err("entry_unexpected_input")
            );
            assert_eq!(
                pair.entry_button(0x0201, true, 105),
                Err("entry_unexpected_input")
            );
        }
    }
}

#[test]
fn entry_accepts_ordinary_mouse_motion_before_a_fresh_pair() {
    let mut pair = ReceiptPair::default();
    pair.arm(100);
    assert_eq!(pair.entry_button(0x0200, true, 101), Ok(None)); // WM_MOUSEMOVE
    assert_eq!(pair.entry_button(0x00a0, true, 102), Ok(None)); // WM_NCMOUSEMOVE
    let down = pair.entry_button(0x0201, true, 103).unwrap().unwrap();
    assert_eq!(pair.advance(down, true), None);
    let up = pair.entry_button(0x0202, true, 104).unwrap().unwrap();
    assert_eq!(pair.advance(up, true), Some(true));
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

#[path = "../examples/auto_fit_toast_check/retirement_rules.rs"]
mod retirement_rules;
#[path = "../examples/auto_fit_toast_check/run_verdict.rs"]
mod run_verdict;

#[test]
fn browser_retirement_requires_each_registered_callback_even_with_shared_process() {
    let mut proof = retirement_rules::BrowserExitProof::new(vec![10, 10, 20]);
    assert_eq!(proof.record(0, 10, true, true), Ok(false));
    assert_eq!(proof.record(0, 10, true, true), Ok(false));
    assert_eq!(proof.record(2, 20, true, true), Ok(false));
    assert_eq!(proof.record(1, 10, true, true), Ok(true));
}

#[test]
fn browser_retirement_rejects_unmatched_abnormal_and_out_of_window_callbacks() {
    for (slot, pid, normal, in_window, code) in [
        (1, 10, true, true, "webview_exit_unmatched"),
        (0, 12, true, true, "webview_exit_unmatched"),
        (0, 10, false, true, "webview_exit_abnormal"),
        (0, 10, true, false, "webview_exit_out_of_window"),
    ] {
        let mut proof = retirement_rules::BrowserExitProof::new(vec![10]);
        assert_eq!(proof.record(slot, pid, normal, in_window), Err(code));
    }
}

#[test]
fn cleanup_exit_requires_retirement_and_keeps_cancelled_business_from_passing() {
    use retirement_rules::retired_code;
    assert_eq!(retired_code(0, true, true, false), 0);
    assert_eq!(retired_code(1, true, true, false), 1);
    assert_eq!(
        retired_code(0, true, true, true),
        run_verdict::PHASE_UNVERIFIED
    );
    assert_eq!(
        retired_code(1, true, true, true),
        run_verdict::PHASE_UNVERIFIED
    );
    assert_eq!(
        retired_code(run_verdict::PHASE_UNVERIFIED, true, true, false),
        run_verdict::PHASE_UNVERIFIED
    );
    assert_eq!(retired_code(0, true, false, false), 2);
    assert_eq!(retired_code(0, false, true, false), 2);
    assert_eq!(retired_code(2, true, true, false), 2);
}

#[test]
fn closing_one_window_in_a_multi_window_phase_cancels_without_process_exit() {
    use retirement_rules::{retirement_signal, ExitRequest, RetirementSignal};
    assert_eq!(
        retirement_signal(ExitRequest::WindowClose, false, false),
        RetirementSignal::Cancel
    );
}

#[test]
fn closing_a_window_during_retirement_cancels_even_with_a_queued_browser_proof() {
    use retirement_rules::{retirement_signal, ExitRequest, RetirementSignal};
    assert_eq!(
        retirement_signal(ExitRequest::WindowClose, true, false),
        RetirementSignal::Cancel
    );
    assert_eq!(
        retirement_signal(ExitRequest::WindowClose, true, true),
        RetirementSignal::Cancel
    );
}

#[path = "../examples/auto_fit_toast_check/stack_rules.rs"]
mod stack_rules;

const STACK_SINGLE: wm_core::frame_geometry::Rect = wm_core::frame_geometry::Rect {
    x: -320,
    y: 200,
    width: 320,
    height: 72,
};

#[test]
fn double_stack_preserves_left_width_and_bottom() {
    let tall = wm_core::frame_geometry::Rect {
        y: 128,
        height: 144,
        ..STACK_SINGLE
    };
    let wrong_bottom = wm_core::frame_geometry::Rect { y: 129, ..tall };
    let wrong_width = wm_core::frame_geometry::Rect { width: 319, ..tall };
    assert_eq!(stack_rules::growth_region(STACK_SINGLE, wrong_bottom), None);
    assert_eq!(stack_rules::growth_region(STACK_SINGLE, wrong_width), None);
    assert_eq!(
        stack_rules::growth_region(STACK_SINGLE, tall),
        Some(wm_core::frame_geometry::Rect { height: 72, ..tall })
    );
}

#[test]
fn shrink_needs_a_expired_and_b_not_expired() {
    assert!(!stack_rules::returned_single(
        STACK_SINGLE,
        STACK_SINGLE,
        999,
        1000,
        1500
    ));
    assert!(stack_rules::returned_single(
        STACK_SINGLE,
        STACK_SINGLE,
        1000,
        1000,
        1500
    ));
    assert!(!stack_rules::returned_single(
        STACK_SINGLE,
        STACK_SINGLE,
        1500,
        1000,
        1500
    ));
}

#[test]
fn double_stack_requires_adjacent_serials_and_toast_sequences() {
    assert!(stack_rules::consecutive(2, 3));
    assert!(!stack_rules::consecutive(2, 4));
    assert!(!stack_rules::consecutive(2, 2));
}

#[test]
fn hidden_host_requires_a_positive_frame_and_no_reshow() {
    assert!(stack_rules::hidden_positive(false, STACK_SINGLE));
    assert!(!stack_rules::hidden_positive(true, STACK_SINGLE));
    assert!(!stack_rules::hidden_positive(
        false,
        wm_core::frame_geometry::Rect {
            height: 0,
            ..STACK_SINGLE
        }
    ));
}

#[test]
fn stack_keeps_a_to_b_business_sequence_when_auxiliary_serials_are_accounted_for() {
    let mut observed = stack_rules::StackObservations::default();
    assert!(observed.accept_candidate(true));
    observed.skip(6);
    observed.skip(6);
    assert!(observed.accept_candidate(true));
    assert!(observed.pair_explained(5, 7));
    assert!(!observed.pair_explained(5, 8));
    assert!(!observed.pair_explained(7, 5));
    assert!(!observed.accept_candidate(true));
}

#[test]
fn skipped_serial_does_not_supply_a_second_candidate_or_authorize_a_third() {
    let mut observed = stack_rules::StackObservations::default();
    assert!(!observed.accept_candidate(false));
    assert!(observed.accept_candidate(true));
    observed.skip(11);
    assert!(!observed.pair_explained(10, 11));
    assert!(!observed.accept_candidate(false));
    assert!(observed.accept_candidate(true));
    assert!(observed.pair_explained(10, 12));
}

#[test]
fn vacated_click_accepts_only_area_formerly_inside_the_host_and_now_outside() {
    let tall = wm_core::frame_geometry::Rect {
        y: 128,
        height: 144,
        ..STACK_SINGLE
    };
    let vacancy = wm_core::frame_geometry::Rect { height: 72, ..tall };
    let inside_host = wm_core::frame_geometry::Rect {
        y: 220,
        height: 8,
        ..tall
    };
    let crosses_host = wm_core::frame_geometry::Rect {
        y: 196,
        height: 8,
        ..tall
    };
    let outside_old_host = wm_core::frame_geometry::Rect {
        y: 124,
        height: 8,
        ..tall
    };
    let empty = wm_core::frame_geometry::Rect {
        height: 0,
        ..vacancy
    };
    assert_eq!(
        stack_rules::vacated_click_region(STACK_SINGLE, tall, vacancy),
        Some(vacancy)
    );
    // 尚未缩回时，该带仍在较高宿主内，不能提前布防。
    assert_eq!(stack_rules::vacated_click_region(tall, tall, vacancy), None);
    for candidate in [inside_host, crosses_host, outside_old_host, empty] {
        assert_eq!(
            stack_rules::vacated_click_region(STACK_SINGLE, tall, candidate),
            None
        );
    }
}

#[test]
fn receipt_cannot_credit_left_pair_after_an_owned_window_input_cancels() {
    for (message, on_receiver) in [
        (0x0100, true),  // WM_KEYDOWN
        (0x0104, false), // WM_SYSKEYDOWN
        (0x0204, true),  // WM_RBUTTONDOWN
        (0x020a, true),  // WM_MOUSEWHEEL
        (0x0246, false), // WM_POINTERDOWN
        (0x0201, false), // WM_LBUTTONDOWN on another fixture
    ] {
        let mut pair = ReceiptPair::default();
        pair.arm(100);
        assert_eq!(
            pair.mouse_button(message, on_receiver, 100),
            Err("outside_unexpected_input")
        );
        assert_eq!(
            pair.mouse_button(0x0201, true, 101),
            Err("outside_unexpected_input")
        );
        assert_eq!(
            pair.mouse_button(0x0202, true, 102),
            Err("outside_unexpected_input")
        );
    }
}

#[test]
fn receipt_allows_mouse_motion_and_keeps_early_left_messages_out_of_the_pair() {
    let mut pair = ReceiptPair::default();
    pair.arm(100);
    assert_eq!(pair.mouse_button(0x0200, true, 101), Ok(None)); // WM_MOUSEMOVE
    assert_eq!(pair.mouse_button(0x00a0, false, 101), Ok(None)); // WM_NCMOUSEMOVE
    assert_eq!(pair.mouse_button(0x000f, true, 101), Ok(None)); // WM_PAINT
    assert_eq!(pair.mouse_button(0x0201, true, 100), Ok(None));
    let down = pair.mouse_button(0x0201, true, 103).unwrap().unwrap();
    assert_eq!(pair.advance(down, true), None);
    let up = pair.mouse_button(0x0202, true, 108).unwrap().unwrap();
    assert_eq!(pair.advance(up, true), Some(true));
}

#[path = "../examples/auto_fit_toast_check/failed_rules.rs"]
mod failed_rules;

fn failed_card_test_state() -> (
    adaptive_wm::ipc::auto_fit::AutoFitToastSnapshot,
    adaptive_wm::ipc::auto_fit::AutoFitToastSnapshot,
    adaptive_wm::ipc::types::UndoState,
) {
    use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot, FailureCategory};
    use adaptive_wm::ipc::types::{UndoFailure, UndoPhase, UndoState};
    let shown = AutoFitToastSnapshot {
        contract_version: "test".into(),
        session_id: "test-session".into(),
        toast_id: "test-toast".into(),
        toast_seq: 1,
        undo_token: "test-token".into(),
        revision: 1,
        phase: AutoFitToastPhase::Shown,
        held: false,
        issued_at_ms: 100,
        expires_at_ms: Some(10_100),
        affected_count: 1,
        changed_at_ms: 100,
        fitted_size: None,
        failure_category: None,
    };
    let failed = AutoFitToastSnapshot {
        revision: 3,
        phase: AutoFitToastPhase::UndoFailed,
        expires_at_ms: None,
        changed_at_ms: 290,
        failure_category: Some(FailureCategory::WindowClosed),
        ..shown.clone()
    };
    let undo = UndoState {
        can_undo: false,
        phase: UndoPhase::RetryRequired,
        history_depth: 0,
        active_item_count: 0,
        failed_count: 1,
        last_failure: Some(UndoFailure {
            window_id: "test-window".into(),
            reason_code: "window_gone".into(),
        }),
    };
    (shown, failed, undo)
}

#[test]
fn failed_card_requires_the_same_advanced_round_and_one_closed_window_failure() {
    use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, FailureCategory};
    use adaptive_wm::ipc::types::UndoPhase;
    let (shown, failed, undo) = failed_card_test_state();
    assert!(failed_rules::failed_round(&shown, &failed, &undo));
    let mut wrong = failed.clone();
    wrong.toast_id = "another-toast".into();
    assert!(!failed_rules::failed_round(&shown, &wrong, &undo));
    for mutation in [
        (
            0,
            Some(FailureCategory::WindowClosed),
            None,
            AutoFitToastPhase::UndoFailed,
        ),
        (
            3,
            Some(FailureCategory::WindowClosed),
            Some(10_100),
            AutoFitToastPhase::UndoFailed,
        ),
        (
            3,
            Some(FailureCategory::Unknown),
            None,
            AutoFitToastPhase::UndoFailed,
        ),
        (
            3,
            Some(FailureCategory::WindowClosed),
            None,
            AutoFitToastPhase::Consumed,
        ),
    ] {
        let mut wrong = failed.clone();
        (
            wrong.revision,
            wrong.failure_category,
            wrong.expires_at_ms,
            wrong.phase,
        ) = mutation;
        assert!(!failed_rules::failed_round(&shown, &wrong, &undo));
    }
    let mut wrong = undo.clone();
    wrong.phase = UndoPhase::Restoring;
    assert!(!failed_rules::failed_round(&shown, &failed, &wrong));
    let mut wrong = undo;
    wrong.failed_count = 2;
    assert!(!failed_rules::failed_round(&shown, &failed, &wrong));
}

#[test]
fn failed_card_action_boundary_rejects_pre_prompt_input_and_needs_to_outlive_the_old_deadline() {
    assert_eq!(failed_rules::action_boundary(100, 120, Some(100)), None);
    assert_eq!(failed_rules::action_boundary(100, 120, Some(119)), None);
    assert_eq!(failed_rules::action_boundary(100, 120, Some(120)), None);
    assert_eq!(
        failed_rules::action_boundary(100, 120, Some(121)),
        Some(121)
    );
    assert!(!failed_rules::beyond_original_expiry(10_100, 10_100));
    assert!(failed_rules::beyond_original_expiry(10_101, 10_100));
}

#[test]
fn failed_surface_can_settle_after_the_runtime_reports_failure() {
    use wm_core::frame_geometry::Rect;

    let former = Rect {
        x: 100,
        y: 100,
        width: 320,
        height: 144,
    };
    let shrunk = Rect {
        y: 189,
        height: 55,
        ..former
    };
    assert_eq!(
        failed_rules::failed_surface_ready(former, former, true),
        Ok(false)
    );
    assert_eq!(
        failed_rules::failed_surface_ready(former, shrunk, true),
        Ok(true)
    );
    assert!(failed_rules::failed_surface_ready(former, shrunk, false).is_err());
    assert!(failed_rules::failed_surface_ready(former, Rect { x: 99, ..shrunk }, true).is_err());
}

#[test]
fn early_failure_without_webviews_cleans_up_only_with_an_empty_owned_profile() {
    assert_eq!(retirement_rules::empty_inventory_code(1, true, true), 1);
    assert_eq!(retirement_rules::empty_inventory_code(1, true, false), 2);
    assert_eq!(retirement_rules::empty_inventory_code(1, false, true), 2);
    assert_eq!(retirement_rules::empty_inventory_code(0, true, true), 2);
}

#[path = "../examples/auto_fit_toast_check/preflight_rules.rs"]
mod preflight_rules;

#[test]
fn joint_build_preflight_rejects_missing_handler_and_embedded_files() {
    let source = r"
        .invoke_handler(tauri::generate_handler![
            ipc::commands::ipc_handshake,
            ipc::commands::list_windows,
            ipc::commands::get_undo_state,
            ipc::commands::undo_last,
            ipc::commands::retry_undo,
            ipc::commands::abandon_undo,
            ipc::commands::list_hotkey_bindings,
            ipc::commands::set_hotkey_bindings,
            ipc::commands::get_settings,
            ipc::commands::set_settings,
            ipc::commands::get_auto_fit_state,
            ipc::commands::get_auto_fit_toast_state,
            ipc::commands::undo_auto_fit_toast,
            ipc::commands::set_auto_fit_toast_hold,
            ipc::commands::report_toast_surface_empty,
            ipc::commands::report_toast_surface_height,
            ipc::commands::open_main_for_undo,
        ])
    ";
    let assets: [(&str, &[u8]); 5] = [
        (
            "/index.html",
            br#"<script src="/assets/index-a.js"></script><link href="/assets/index-b.css">"#,
        ),
        (
            "/assets/index-a.js",
            b"surfaceEpoch report_toast_surface_height",
        ),
        ("/assets/index-b.css", b".toast-stack{}"),
        ("/assets/DemoPage-c.js", b"demo"),
        ("/assets/window-d.js", b"window"),
    ];
    let check = |source: &str, entries: &[(&str, &[u8])]| {
        let keys: Vec<_> = entries.iter().map(|(key, _)| *key).collect();
        preflight_rules::check_build(source, &keys, |key| {
            entries
                .iter()
                .find(|(entry, _)| *entry == key)
                .map(|(_, bytes)| bytes.to_vec())
        })
    };
    assert_eq!(check(source, &assets), Ok(()));
    let missing_command = source.replace(
        "ipc::commands::report_toast_surface_height,",
        "// ipc::commands::report_toast_surface_height,",
    );
    assert_eq!(
        check(&missing_command, &assets),
        Err("required_toast_command_missing")
    );
    for i in 0..assets.len() {
        let mut incomplete = assets.to_vec();
        incomplete.remove(i);
        assert!(check(source, &incomplete).is_err());
    }
}

#[test]
fn failed_hit_probe_requires_both_hits_even_without_outside_click() {
    assert!(failed_rules::failed_hit_probe(true, true).is_ok());
    assert!(failed_rules::failed_hit_probe(false, true).is_err());
    assert!(failed_rules::failed_hit_probe(true, false).is_err());
    assert!(failed_rules::failed_hit_probe(false, false).is_err());
}

#[test]
fn moving_input_does_not_extend_probe_deadline() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let deadline = now + Duration::from_secs(5);
    for offset in [1000, 2500, 4900] {
        assert_eq!(
            receipt_pair::probe_deadline(now + Duration::from_millis(offset), deadline),
            Ok(())
        );
        assert_eq!(
            receipt_pair::probe_can_start(offset as u32, 100, Some(offset as u32), 1000),
            Ok(false)
        );
    }
    assert_eq!(
        receipt_pair::probe_deadline(deadline, deadline),
        Err("probe_quiet_not_reached")
    );
}

#[test]
fn after_probe_input_is_observed_and_identity_or_focus_still_stops() {
    use receipt_pair::{baseline_status, observed_input};
    assert_eq!(
        baseline_status(true, true).and_then(|()| observed_input(42, Some(43))),
        Ok(Some(43))
    );
    assert_eq!(
        baseline_status(true, true).and_then(|()| observed_input(43, Some(43))),
        Ok(None)
    );
    for input in [Some(42), Some(43), None] {
        assert_eq!(
            baseline_status(false, true).and_then(|()| observed_input(42, input)),
            Err("baseline_foreground_changed")
        );
        assert_eq!(
            baseline_status(true, false).and_then(|()| observed_input(42, input)),
            Err("baseline_identity_changed")
        );
    }
}
