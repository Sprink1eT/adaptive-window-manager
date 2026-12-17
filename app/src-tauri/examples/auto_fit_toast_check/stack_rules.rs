//! 双卡场景的纯几何和时间判定。
use std::collections::BTreeSet;
use wm_core::frame_geometry::Rect;

pub(crate) fn consecutive(first: u64, second: u64) -> bool {
    first.checked_add(1) == Some(second)
}

pub(crate) fn same_anchor(first: Rect, second: Rect) -> bool {
    first.width > 0
        && first.height > 0
        && second.height > 0
        && first.x == second.x
        && first.width == second.width
        && first
            .y
            .checked_add(first.height)
            .is_some_and(|bottom| second.y.checked_add(second.height) == Some(bottom))
}

pub(crate) fn growth_region(single: Rect, stacked: Rect) -> Option<Rect> {
    (same_anchor(single, stacked) && stacked.height > single.height).then(|| Rect {
        height: stacked.height - single.height,
        ..stacked
    })
}

pub(crate) fn returned_single(
    expected: Rect,
    actual: Rect,
    now: u64,
    first_expiry: u64,
    second_expiry: u64,
) -> bool {
    actual == expected && (first_expiry..second_expiry).contains(&now)
}

pub(crate) fn hidden_positive(visible: bool, rect: Rect) -> bool {
    !visible && rect.width > 0 && rect.height > 0
}

#[derive(Default)]
pub(crate) struct StackObservations {
    candidates: u8,
    skipped: BTreeSet<u64>,
}

impl StackObservations {
    pub(crate) fn accept_candidate(&mut self, expected: bool) -> bool {
        if !expected || self.candidates == 2 {
            return false;
        }
        self.candidates += 1;
        true
    }

    pub(crate) fn skip(&mut self, serial: u64) {
        self.skipped.insert(serial);
    }

    pub(crate) fn pair_explained(&self, first: u64, second: u64) -> bool {
        self.candidates == 2
            && second.checked_sub(first).is_some_and(|difference| {
                difference != 0
                    && self.skipped.range((first + 1)..second).count() as u64 == difference - 1
            })
    }
}

pub(crate) fn vacated_click_region(single: Rect, stacked: Rect, candidate: Rect) -> Option<Rect> {
    let vacancy = growth_region(single, stacked)?;
    contains(vacancy, candidate).then_some(candidate)
}

fn contains(outer: Rect, inner: Rect) -> bool {
    inner.width > 0
        && inner.height > 0
        && inner.x >= outer.x
        && inner.y >= outer.y
        && i64::from(inner.x) + i64::from(inner.width)
            <= i64::from(outer.x) + i64::from(outer.width)
        && i64::from(inner.y) + i64::from(inner.height)
            <= i64::from(outer.y) + i64::from(outer.height)
}
