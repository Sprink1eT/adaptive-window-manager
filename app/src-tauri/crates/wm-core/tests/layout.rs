use wm_core::auto_fit_policy::WindowId;
use wm_core::frame_geometry::Rect;
use wm_core::layout::{solve_layout, LayoutError, LayoutInput, Placement, SelectedWindow, Size};

fn id(value: u64) -> WindowId {
    WindowId::new(value).unwrap()
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn size(width: i32, height: i32) -> Size {
    Size { width, height }
}

fn window(
    value: u64,
    current: Rect,
    minimum: Option<Size>,
    preferred_size: Option<Size>,
) -> SelectedWindow {
    SelectedWindow {
        id: id(value),
        current,
        minimum,
        preferred_size,
    }
}

fn solve(
    area: Rect,
    selected: &[SelectedWindow],
    stacks: &[&[WindowId]],
) -> Result<Vec<Placement>, LayoutError> {
    solve_layout(LayoutInput {
        work_area: area,
        selected,
        stacks,
    })
}

#[test]
fn preferred_size_outranks_no_movement() {
    let area = rect(-50, 0, 100, 50);
    let first = window(
        1,
        rect(-50, 0, 50, 50),
        Some(size(20, 30)),
        Some(size(60, 50)),
    );
    let second = window(
        2,
        rect(0, 0, 50, 50),
        Some(size(20, 30)),
        Some(size(40, 50)),
    );
    let layout = solve(area, &[second, first], &[]).unwrap();
    assert_eq!(
        layout,
        [
            Placement {
                window: id(1),
                target: rect(-50, 0, 60, 50)
            },
            Placement {
                window: id(2),
                target: rect(10, 0, 40, 50)
            },
        ]
    );
}

#[test]
fn no_preference_balances_space_and_preserves_an_already_balanced_layout() {
    let area = rect(0, 0, 120, 80);
    let right = window(1, rect(60, 0, 60, 80), Some(size(20, 20)), None);
    let left = window(2, rect(0, 0, 60, 80), Some(size(20, 20)), None);
    let expected = [
        Placement {
            window: id(1),
            target: right.current,
        },
        Placement {
            window: id(2),
            target: left.current,
        },
    ];
    assert_eq!(solve(area, &[left, right], &[]).unwrap(), expected);
    assert_eq!(solve(area, &[right, left], &[]).unwrap(), expected);
}

#[test]
fn stacked_windows_share_one_target_and_count_as_one_slot() {
    let area = rect(0, 0, 900, 500);
    let fixed = window(1, rect(0, 0, 400, 500), None, None);
    let in_stack = window(
        2,
        rect(0, 0, 350, 500),
        Some(size(350, 500)),
        Some(size(400, 500)),
    );
    let separate = window(
        3,
        rect(400, 0, 500, 500),
        Some(size(500, 500)),
        Some(size(500, 500)),
    );
    let layout = solve(area, &[separate, in_stack, fixed], &[&[id(2), id(1)]]).unwrap();
    assert_eq!(
        layout,
        [
            Placement {
                window: id(1),
                target: fixed.current
            },
            Placement {
                window: id(2),
                target: fixed.current
            },
            Placement {
                window: id(3),
                target: separate.current
            },
        ]
    );
}

#[test]
fn unknown_minimum_reports_why_unshrunk_slots_do_not_fit() {
    let area = rect(0, 0, 100, 100);
    let unknown = window(1, rect(5, 5, 60, 60), None, Some(size(10, 10)));
    let known = window(2, rect(0, 0, 60, 60), Some(size(60, 60)), None);
    assert_eq!(
        solve(area, &[unknown, known], &[]),
        Err(LayoutError::NoFeasibleLayout {
            unknown_minimum: Some(id(1))
        })
    );
}
