use super::*;
use wm_core::frame_geometry::FrameMargins;

#[test]
fn exact_pair_rejects_a_pixel_in_either_frame_or_changed_show_cmd() {
    let visible = Rect {
        x: 100,
        y: 100,
        width: 600,
        height: 440,
    };
    let original = Rect { x: 320, ..visible };
    let margins = FrameMargins {
        left: 8,
        top: 0,
        right: 8,
        bottom: 8,
    };
    let frame = |rect| FrameBounds {
        visible: rect,
        outer: outer_for_visible(rect, margins).unwrap(),
        margins,
        source: FrameSource::Dwm,
    };
    let before = frame(original);
    let moved = frame(visible);
    assert!(exact_frames(before, moved, visible, 1, 1));
    let offset_outer = FrameBounds {
        outer: Rect {
            x: moved.outer.x + 1,
            ..moved.outer
        },
        ..moved
    };
    assert!(!exact_frames(before, offset_outer, visible, 1, 1));
    assert!(!exact_frames(
        before,
        moved,
        Rect {
            x: visible.x + 1,
            ..visible
        },
        1,
        1
    ));
    assert!(!exact_frames(before, moved, visible, 1, 3));
}

#[test]
fn audit_rejects_wrong_duplicate_or_failed_write_and_manual_save() {
    let write = "[1] window write id=17 target=(0,0,1,1) actual=(0,0,1,1) outcome=succeeded reason=succeeded";
    let restore = "[1] window restore id=17 target_state=Normal target_visible=(0,0,1,1) outcome=succeeded reason=succeeded";
    assert_eq!(
        audit_text(&format!("{write}\n{write}\n{restore}"), 17, 2, 1),
        Ok(())
    );
    assert_eq!(audit_text(write, 18, 1, 0), Err("unexpected_write"));
    assert_eq!(
        audit_text(&format!("{write}\n{write}"), 17, 1, 0),
        Err("write_count")
    );
    assert_eq!(
        audit_text(
            &write.replace("reason=succeeded", "reason=partial"),
            17,
            1,
            0
        ),
        Err("unexpected_write"),
    );
    assert_eq!(
        audit_text(
            &format!("{write}\n[2] auto_fit manual_recorded window=1 revision=2"),
            17,
            1,
            0
        ),
        Err("unexpected_manual_save"),
    );
}
