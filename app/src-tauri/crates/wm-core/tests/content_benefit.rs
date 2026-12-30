use wm_core::layout::{
    content_benefit::{compare, Change, Detail, Effect, Evidence, Sample},
    Size,
};

const SMALL: Size = Size {
    width: 466,
    height: 353,
};
const LARGER: Size = Size {
    width: 566,
    height: 392,
};
const WIDE: Size = Size {
    width: 946,
    height: 643,
};
const NARROWER: Size = Size {
    width: 781,
    height: 643,
};

fn rows(frame: Size, full_height: u32, complete_items: u32, clickable_items: u32) -> Sample {
    Sample {
        view_revision: 1.try_into().unwrap(),
        frame,
        total_items: 32,
        complete_items,
        detail: Detail::Rows {
            full_height,
            clickable_items,
        },
    }
}

fn tasks(frame: Size, complete_items: u32, visible_buttons: u32) -> Sample {
    Sample {
        view_revision: 1.try_into().unwrap(),
        frame,
        total_items: 12,
        complete_items,
        detail: Detail::InlineButtons { visible_buttons },
    }
}

fn measured(before: Sample, after: Sample) -> Change {
    compare(Evidence::Verified(before), Evidence::Verified(after)).unwrap()
}

#[test]
fn explorer_615_more_height_is_partial_and_space_savings_do_not_erase_loss() {
    let small = rows(SMALL, 5, 0, 6);
    let larger = rows(LARGER, 7, 0, 7);
    assert_eq!(
        measured(small, larger),
        Change {
            complete_items: 0,
            detail: Detail::Rows {
                full_height: 2,
                clickable_items: 1
            },
            area_px: 566 * 392 - 466 * 353,
            effect: Effect::PartialGain,
        }
    );
    assert_eq!(measured(larger, small).effect, Effect::Loss);

    let wide = rows(WIDE, 16, 16, 17);
    let narrower = rows(NARROWER, 16, 16, 16);
    assert_eq!(
        measured(wide, narrower),
        Change {
            complete_items: 0,
            detail: Detail::Rows {
                full_height: 0,
                clickable_items: -1
            },
            area_px: -165 * 643,
            effect: Effect::Loss,
        }
    );
    assert_eq!(measured(narrower, wide).effect, Effect::PartialGain);
}

#[test]
fn chrome_617_no_count_gain_for_either_area_change() {
    for (a, b, count) in [(SMALL, LARGER, 3), (WIDE, NARROWER, 8)] {
        let change = measured(tasks(a, count, count), tasks(b, count, count));
        assert_eq!(change.effect, Effect::SameCounts);
        assert_eq!(change.complete_items, 0);
        assert_eq!(change.detail, Detail::InlineButtons { visible_buttons: 0 });
        assert_ne!(change.area_px, 0);
    }
}

#[test]
fn more_complete_items_cannot_hide_a_lost_action() {
    let start = tasks(SMALL, 2, 4);
    assert_eq!(measured(start, tasks(LARGER, 3, 4)).effect, Effect::Gain);
    let mixed = measured(start, tasks(LARGER, 3, 3));
    assert_eq!(mixed.effect, Effect::Mixed);
    assert_eq!(mixed.complete_items, 1);
    assert_eq!(
        mixed.detail,
        Detail::InlineButtons {
            visible_buttons: -1
        }
    );
}

#[test]
fn reject_unverified_and_incompatible_evidence_in_either_order() {
    let start = tasks(SMALL, 2, 3);
    let valid = Evidence::Verified(start);
    let end = tasks(LARGER, 3, 4);
    for bad in [
        Evidence::Missing,
        Evidence::Stale,
        Evidence::Conflicting,
        Evidence::Verified(Sample {
            view_revision: 2.try_into().unwrap(),
            ..end
        }),
        Evidence::Verified(Sample {
            total_items: 13,
            ..end
        }),
        Evidence::Verified(Sample {
            total_items: 12,
            ..rows(LARGER, 4, 3, 4)
        }),
        Evidence::Verified(tasks(LARGER, 3, 2)),
        Evidence::Verified(tasks(LARGER, 3, 13)),
        Evidence::Verified(tasks(Size { width: 0, ..LARGER }, 3, 4)),
        Evidence::Verified(tasks(SMALL, 3, 4)),
    ] {
        assert_eq!(compare(valid, bad), None);
        assert_eq!(compare(bad, valid), None);
    }
    for bad in [
        rows(LARGER, 3, 4, 4),
        rows(LARGER, 33, 2, 3),
        rows(LARGER, 3, 2, 33),
    ] {
        assert_eq!(
            compare(
                Evidence::Verified(rows(SMALL, 3, 2, 3)),
                Evidence::Verified(bad)
            ),
            None
        );
    }
}
