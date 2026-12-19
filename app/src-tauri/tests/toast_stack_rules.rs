//! 无窗双卡邀请回归。
#[path = "../examples/auto_fit_toast_check/stack_gate.rs"]
mod stack_gate;

use stack_gate::{decide_layout, LayoutDecision, Sample};

const SAMPLE: Sample = Sample {
    token: 7,
    returned_at_ms: 725,
    cards: [[0, 1], [1, 2]],
    pending_revision: false,
    complete: true,
    button_hit: true,
    host_and_separation_valid: true,
    undo_selected: false,
    gap_lower_hit: true,
    pending_height: false,
    animating: false,
};

fn reject(sample: Option<Sample>) {
    assert_eq!(decide_layout(sample, 7, 750), LayoutDecision::Unverified);
}

#[test]
fn missing() {
    reject(None);
}

#[test]
fn expired() {
    reject(Some(Sample {
        returned_at_ms: 750,
        ..SAMPLE
    }));
}

#[test]
fn wrong_card() {
    reject(Some(Sample {
        cards: [[2, 1], [1, 2]],
        ..SAMPLE
    }));
}

#[test]
fn swapped_cards() {
    reject(Some(Sample {
        cards: [[1, 1], [0, 2]],
        ..SAMPLE
    }));
}

#[test]
fn clipped() {
    reject(Some(Sample {
        complete: false,
        ..SAMPLE
    }));
}

#[test]
fn button_unhittable() {
    reject(Some(Sample {
        button_hit: false,
        ..SAMPLE
    }));
}

#[test]
fn valid() {
    assert_eq!(decide_layout(Some(SAMPLE), 7, 750), LayoutDecision::Ready);
}

#[test]
fn rejecting_a_different_request_or_reused_card_alias() {
    reject(Some(Sample { token: 8, ..SAMPLE }));
    reject(Some(Sample {
        cards: [[0, 1], [1, 1]],
        ..SAMPLE
    }));
    reject(Some(Sample {
        host_and_separation_valid: false,
        ..SAMPLE
    }));
}

#[test]
fn receipt_requires_a_fresh_ordered_press_and_release_for_this_request() {
    use stack_gate::Receipt;
    let receipt = Receipt {
        token: 7,
        down_ms: Some(10.0),
        down_revision: Some(2),
        down_shown: true,
        up_ms: Some(20.0),
        invalid: false,
    };
    assert!(receipt.paired(7, 21));
    assert!(!receipt.paired(8, 21));
    assert!(!receipt.paired(7, 20));
    for changed in [
        Receipt {
            down_revision: None,
            ..receipt
        },
        Receipt {
            down_shown: false,
            ..receipt
        },
        Receipt {
            down_ms: Some(0.0),
            ..receipt
        },
        Receipt {
            up_ms: None,
            ..receipt
        },
        Receipt {
            down_ms: None,
            ..receipt
        },
        Receipt {
            up_ms: Some(5.0),
            ..receipt
        },
        Receipt {
            invalid: true,
            ..receipt
        },
    ] {
        assert!(!changed.paired(7, 21));
    }
}

#[path = "../examples/auto_fit_toast_check/stack_round.rs"]
mod stack_round;

fn shown() -> adaptive_wm::ipc::auto_fit::AutoFitToastSnapshot {
    use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};
    AutoFitToastSnapshot {
        contract_version: "1.0.0".into(),
        session_id: "synthetic".into(),
        toast_id: "old".into(),
        toast_seq: 1,
        undo_token: "test".into(),
        revision: 1,
        phase: AutoFitToastPhase::Shown,
        held: false,
        issued_at_ms: 1000,
        expires_at_ms: Some(11000),
        affected_count: 1,
        changed_at_ms: 1000,
        fitted_size: None,
        failure_category: None,
    }
}

#[test]
fn first_hold_and_release_leave_the_second_launch_eligible() {
    let first = shown();
    for (held, revision, expires_at_ms) in [(true, 2, 61_000), (false, 3, 7500)] {
        let current = adaptive_wm::ipc::auto_fit::AutoFitToastSnapshot {
            held,
            revision,
            expires_at_ms: Some(expires_at_ms),
            ..first.clone()
        };
        assert!(stack_round::shown_round(&first, &current));
    }
}

#[test]
fn second_hold_during_sample_or_button_arm_requests_new_witness() {
    let second = shown();
    assert_eq!(stack_round::refresh_layout(&second, &second), Ok(false));
    let mut held = second.clone();
    held.held = true;
    held.revision += 1;
    held.expires_at_ms = Some(61_000);
    assert_eq!(stack_round::refresh_layout(&second, &held), Ok(true));
    let mut released = held.clone();
    released.held = false;
    released.revision += 1;
    released.expires_at_ms = Some(7500);
    assert_eq!(stack_round::refresh_layout(&held, &released), Ok(true));
}

#[test]
fn changed_toast_session_or_phase_cannot_reach_layout_or_invitation() {
    use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};
    let first = shown();
    for invalid in [
        AutoFitToastSnapshot {
            toast_id: "new".into(),
            ..first.clone()
        },
        AutoFitToastSnapshot {
            toast_seq: 2,
            ..first.clone()
        },
        AutoFitToastSnapshot {
            session_id: "another".into(),
            ..first.clone()
        },
        AutoFitToastSnapshot {
            phase: AutoFitToastPhase::Expired,
            ..first.clone()
        },
        AutoFitToastSnapshot {
            phase: AutoFitToastPhase::Consumed,
            ..first.clone()
        },
    ] {
        assert!(!stack_round::shown_round(&first, &invalid));
        assert!(stack_round::refresh_layout(&first, &invalid).is_err());
    }
}

#[test]
fn undo_launch_can_follow_a_stable_first_card_well_before_four_and_a_half_seconds() {
    let first = shown();
    let mut stable = stack_round::StableFirst::default();
    assert_eq!(stable.observe(Some(70), first.revision), None);
    assert_eq!(stable.observe(Some(70), first.revision), None);
    assert_eq!(stable.observe(Some(70), first.revision), Some(70));
    assert_eq!(
        stack_round::second_launch_due(first.issued_at_ms, 1400, true),
        Ok(true)
    );
    assert_eq!(
        stack_round::undo_launch_live(&first, &first, 1400, 1410),
        Ok(())
    );
    let mut second = first.clone();
    second.toast_id = "current".into();
    second.toast_seq += 1;
    second.issued_at_ms = 1450;
    let expiry = first.expires_at_ms.unwrap();
    assert!(stack_round::pair_overlaps(
        &first,
        &second,
        expiry,
        Some(1400)
    ));
    assert!(!stack_round::pair_overlaps(&first, &second, expiry, None));
    assert!(!stack_round::pair_overlaps(
        &first,
        &second,
        expiry,
        Some(1451)
    ));
    second.issued_at_ms = expiry;
    assert!(!stack_round::pair_overlaps(
        &first,
        &second,
        expiry,
        Some(1400)
    ));
    second.issued_at_ms = 5500;
    assert!(stack_round::pair_overlaps(&first, &second, expiry, None));
    second.session_id = "wrong-session".into();
    assert!(!stack_round::pair_overlaps(
        &first,
        &second,
        expiry,
        Some(1400)
    ));
}

#[test]
fn early_launch_needs_three_fresh_samples_and_a_live_exact_witness_at_execution() {
    use adaptive_wm::ipc::auto_fit::AutoFitToastPhase;
    let first = shown();
    let mut stable = stack_round::StableFirst::default();
    for (sample, revision) in [
        (None, 1),
        (Some(55), 1),
        (Some(55), 1),
        (None, 1),
        (Some(55), 1),
        (Some(56), 1),
        (Some(56), 1),
        (Some(56), 2),
        (Some(56), 2),
    ] {
        assert_eq!(stable.observe(sample, revision), None);
    }
    assert_eq!(stable.observe(Some(56), 2), Some(56));
    let mut current = first.clone();
    current.revision += 1;
    assert!(stack_round::undo_launch_live(&first, &current, 1400, 1401).is_err());
    assert_eq!(
        stack_round::undo_launch_live(&current, &current, 1400, 1401),
        Ok(())
    );
    current.expires_at_ms = Some(1401);
    assert_eq!(
        stack_round::undo_launch_live(&current, &current, 1400, 1401),
        Err("stack_toast_already_expired")
    );
    current.expires_at_ms = first.expires_at_ms;
    assert_eq!(
        stack_round::undo_launch_live(&first, &first, 1400, 6001),
        Err("stack_second_launch_window")
    );
    assert!(stack_round::undo_launch_live(&first, &first, 1400, 1399).is_err());
    current.revision = first.revision;
    current.phase = AutoFitToastPhase::Expired;
    assert!(stack_round::undo_launch_live(&first, &current, 1400, 1401).is_err());
    current.phase = AutoFitToastPhase::Shown;
    current.session_id = "other".into();
    assert!(stack_round::undo_launch_live(&first, &current, 1400, 1401).is_err());
}

#[test]
fn launch_window_uses_issuance_not_the_held_or_released_expiry() {
    let first = shown();
    assert_eq!(
        stack_round::second_launch_due(first.issued_at_ms, 5499, false),
        Ok(false)
    );
    assert_eq!(
        stack_round::second_launch_due(first.issued_at_ms, 5500, false),
        Ok(true)
    );
    assert_eq!(
        stack_round::second_launch_due(first.issued_at_ms, 6000, false),
        Ok(true)
    );
    assert_eq!(
        stack_round::second_launch_due(first.issued_at_ms, 6001, false),
        Err("stack_second_launch_window")
    );
}

#[test]
fn pending_revision_retries_only_with_an_otherwise_valid_layout() {
    let pending = Sample {
        pending_revision: true,
        ..SAMPLE
    };
    assert_eq!(
        decide_layout(Some(pending), 7, 750),
        LayoutDecision::PendingRevision
    );
    reject(Some(Sample {
        button_hit: false,
        ..pending
    }));
    reject(Some(Sample {
        cards: [[2, 1], [1, 2]],
        ..pending
    }));
    reject(Some(Sample {
        returned_at_ms: 750,
        ..pending
    }));
}

#[test]
fn valid_undo_does_not_require_gap_passthrough() {
    let host_hit = Sample {
        gap_lower_hit: false,
        ..SAMPLE
    };
    reject(Some(host_hit));
    assert_eq!(
        decide_layout(
            Some(Sample {
                undo_selected: true,
                ..host_hit
            }),
            7,
            750
        ),
        LayoutDecision::Ready
    );
}

#[test]
fn proven_height_transition_requires_fresh_complete_sample_before_deadline() {
    let transition = Sample {
        complete: false,
        button_hit: false,
        pending_height: true,
        ..SAMPLE
    };
    assert_eq!(
        decide_layout(Some(transition), 7, 750),
        LayoutDecision::PendingHeight
    );
    assert_eq!(decide_layout(Some(SAMPLE), 7, 750), LayoutDecision::Ready);
    reject(Some(Sample {
        returned_at_ms: 750,
        ..transition
    }));
    reject(Some(Sample {
        cards: [[1, 1], [0, 2]],
        ..transition
    }));
    reject(Some(Sample {
        complete: false,
        ..SAMPLE
    }));
    reject(Some(Sample {
        button_hit: false,
        ..SAMPLE
    }));
}

#[test]
fn transitional_72px_host_can_grow_with_same_anchor_and_no_invitation_until_full_sample() {
    use stack_gate::host_height_advanced;
    assert_eq!(host_height_advanced(true, 72, 107), Some(true));
    assert_eq!(host_height_advanced(true, 107, 107), Some(false));
    assert_eq!(host_height_advanced(true, 107, 72), None);
    assert_eq!(host_height_advanced(false, 72, 107), None);
    let transition = Sample {
        pending_height: true,
        complete: false,
        ..SAMPLE
    };
    for ms in [100, 300, 749] {
        assert_eq!(
            decide_layout(
                Some(Sample {
                    returned_at_ms: ms,
                    ..transition
                }),
                7,
                750
            ),
            LayoutDecision::PendingHeight
        );
    }
    reject(Some(Sample {
        returned_at_ms: 750,
        ..transition
    }));
    assert_eq!(
        decide_layout(
            Some(Sample {
                returned_at_ms: 749,
                ..SAMPLE
            }),
            7,
            750
        ),
        LayoutDecision::Ready
    );
}

#[test]
fn hard_sample_and_arm_rejection_cannot_be_washed_out_by_a_later_ready_frame() {
    use stack_gate::{resolve_stage, StageEvidence};
    for reason in ["missing", "late", "swapped", "arm_button_unhittable"] {
        let frames = [
            (StageEvidence::Reject(reason), true),
            (StageEvidence::Ready(14), false),
        ];
        let result = frames
            .into_iter()
            .map(|(sample, moved)| resolve_stage(sample, moved))
            .find(|decision| !matches!(decision, StageEvidence::Retry(_)));
        assert_eq!(result, Some(StageEvidence::Reject(reason)));
    }
}

#[test]
fn proven_transition_can_retry_and_accept_a_later_complete_frame() {
    use stack_gate::{resolve_stage, StageEvidence};
    let frames = [
        (StageEvidence::Retry("stack_layout_viewport_short"), true),
        (StageEvidence::Ready(14), false),
    ];
    let result = frames
        .into_iter()
        .map(|(sample, moved)| resolve_stage(sample, moved))
        .find(|decision| !matches!(decision, StageEvidence::Retry(_)));
    assert_eq!(result, Some(StageEvidence::Ready(14)));
}
