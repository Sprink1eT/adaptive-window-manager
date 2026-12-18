//! 无窗双卡邀请回归。
#[path = "../examples/auto_fit_toast_check/stack_gate.rs"]
mod stack_gate;

use stack_gate::{decide_layout, LayoutDecision, Sample};

const SAMPLE: Sample = Sample {
    token: 7,
    returned_at_ms: 725,
    cards: [[0, 1], [1, 2]],
    complete: true,
    button_hit: true,
    host_and_gap_valid: true,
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
        host_and_gap_valid: false,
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
