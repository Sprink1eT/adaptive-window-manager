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
