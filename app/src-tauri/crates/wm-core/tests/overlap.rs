use wm_core::frame_geometry::Rect;
use wm_core::layout::overlap::{place_new_window, Window};

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn landscape() -> (Rect, Window, Window) {
    let existing = Window {
        frame: rect(80, 160, 880, 680),
        title: rect(32, 0, 160, 36),
        focus: rect(30, 64, 626, 570),
    };
    let incoming = Window {
        frame: rect(380, 166, 640, 660),
        title: rect(20, 0, 160, 36),
        focus: rect(220, 60, 380, 560),
    };
    (rect(0, 0, 1440, 900), existing, incoming)
}

// 直接从画面坐标核对前窗是否挡住后窗，不使用求解器的禁区计算。
fn visible(behind: Window, front: Rect) -> bool {
    [behind.title, behind.focus].iter().all(|area| {
        let x = behind.frame.x + area.x;
        let y = behind.frame.y + area.y;
        x + area.width <= front.x
            || x >= front.x + front.width
            || y + area.height <= front.y
            || y >= front.y + front.height
    })
}

fn check_overlap(work: Rect, existing: Window, incoming: Window, expected: Rect) {
    assert!(existing.frame.width + incoming.frame.width > work.width);
    assert!(existing.frame.height + incoming.frame.height > work.height);
    assert!(!visible(existing, incoming.frame));
    assert!(!visible(incoming, existing.frame));
    let target = place_new_window(work, existing, incoming).unwrap();
    assert_eq!(target, expected);
    let placed = Window {
        frame: target,
        ..incoming
    };
    assert!(visible(existing, target));
    assert!(visible(placed, existing.frame));
    assert_eq!(place_new_window(work, existing, placed), Some(target));
}

#[test]
fn protects_both_windows_on_either_side() {
    let (work, existing, incoming) = landscape();
    check_overlap(work, existing, incoming, rect(740, 124, 640, 660));
    let mirror = |r: Rect, width| Rect {
        x: width - r.x - r.width,
        ..r
    };
    let flip = |w: Window| Window {
        frame: mirror(w.frame, work.width),
        title: mirror(w.title, w.frame.width),
        focus: mirror(w.focus, w.frame.width),
    };
    check_overlap(
        work,
        flip(existing),
        flip(incoming),
        rect(60, 124, 640, 660),
    );
}

#[test]
fn moves_only_as_far_as_needed_to_uncover_the_existing_window() {
    let (work, mut existing, mut incoming) = landscape();
    incoming.frame = rect(740, 166, 640, 660);
    incoming.title.x = 220;
    // 新窗的两块区域本已可见。仅主窗的标题段被挡，向下 30 像素就足够。
    existing.title = rect(560, 0, 180, 36);
    assert!(visible(incoming, existing.frame));
    assert_eq!(
        place_new_window(work, existing, incoming),
        Some(rect(740, 196, 640, 660))
    );
    // 仅主窗的关注区被挡时，水平平移即可。
    existing.title.x = 32;
    existing.focus.width += 9;
    assert_eq!(
        place_new_window(work, existing, incoming),
        Some(rect(745, 166, 640, 660))
    );
}

#[test]
fn portrait_with_title_on_the_right_and_focus_below() {
    let existing = Window {
        frame: rect(55, 50, 570, 620),
        title: rect(40, 8, 180, 32),
        focus: rect(20, 50, 490, 360),
    };
    let incoming = Window {
        frame: rect(222, 312, 490, 530),
        title: rect(380, 4, 96, 32),
        focus: rect(24, 168, 410, 290),
    };
    check_overlap(
        rect(0, 0, 820, 1060),
        existing,
        incoming,
        rect(245, 502, 490, 530),
    );
}

#[test]
fn translation_invariant_at_coordinate_limits() {
    let (work, mut existing, mut incoming) = landscape();
    for (x, y) in [
        (i32::MIN, -1000),
        (i32::MAX - work.width, i32::MAX - work.height),
    ] {
        existing.frame = rect(x + 80, y + 160, 880, 680);
        incoming.frame = rect(x + 380, y + 166, 640, 660);
        check_overlap(
            rect(x, y, work.width, work.height),
            existing,
            incoming,
            rect(x + 740, y + 124, 640, 660),
        );
    }
}

#[test]
fn no_room_does_not_shrink_or_claim_success() {
    let (work, existing, incoming) = landscape();
    let full = Window {
        frame: work,
        ..existing
    };
    assert_eq!(place_new_window(work, full, incoming), None);
    // 新窗的关注区至少需 420 像素右侧空间。少 1 像素也不遮住它。
    assert_eq!(
        place_new_window(rect(0, 0, 1379, 900), existing, incoming),
        None
    );
    assert_eq!(
        place_new_window(rect(0, 0, 1380, 900), existing, incoming),
        Some(rect(740, 124, 640, 660))
    );
}

#[test]
fn rejects_missing_or_unreliable_bounds() {
    let (work, existing, incoming) = landscape();
    for invalid in [
        rect(0, 0, 0, 900),
        rect(0, 0, 1440, -1),
        rect(1, 0, i32::MAX, 900),
        rect(0, 0, 1000, 900),
    ] {
        assert_eq!(place_new_window(invalid, existing, incoming), None);
    }
    for invalid in [
        Window {
            title: rect(0, 0, 0, 30),
            ..incoming
        },
        Window {
            focus: rect(-1, 4, 10, 10),
            ..incoming
        },
        Window {
            focus: rect(600, 0, 41, 12),
            ..incoming
        },
        Window {
            title: rect(1, 1, 2, i32::MAX),
            ..incoming
        },
        Window {
            frame: rect(0, 0, 1441, 660),
            ..incoming
        },
    ] {
        assert_eq!(place_new_window(work, existing, invalid), None);
        assert_eq!(place_new_window(work, invalid, existing), None);
    }
}
