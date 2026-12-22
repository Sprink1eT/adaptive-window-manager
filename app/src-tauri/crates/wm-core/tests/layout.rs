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

#[test]
fn fixed_size_windows_only_translate_and_ties_follow_window_id() {
    let area = rect(0, 0, 8, 3);
    let first = window(1, rect(2, 0, 4, 3), None, Some(size(2, 1)));
    let second = window(2, first.current, None, Some(size(7, 3)));
    assert_eq!(
        solve(area, &[second, first], &[]).unwrap(),
        [
            Placement {
                window: id(1),
                target: rect(0, 0, 4, 3)
            },
            Placement {
                window: id(2),
                target: rect(4, 0, 4, 3)
            },
        ]
    );
}

#[test]
fn coordinates_near_integer_limits_and_touching_edges_are_valid() {
    let area = rect(i32::MIN, i32::MAX - 25, 70, 25);
    let first = window(1, rect(i32::MIN, i32::MAX - 25, 35, 25), None, None);
    let second = window(2, rect(i32::MIN + 35, i32::MAX - 25, 35, 25), None, None);
    let layout = solve(area, &[second, first], &[]).unwrap();
    assert_eq!(layout[0].target, first.current);
    assert_eq!(layout[1].target, second.current);

    let invalid = rect(i32::MAX - 10, 0, 70, 25);
    assert_eq!(
        solve(invalid, &[first, second], &[]),
        Err(LayoutError::InvalidWorkArea)
    );
}

#[test]
fn infeasible_known_minima_are_not_misreported_as_missing_information() {
    let area = rect(0, 0, 10, 10);
    let first = window(1, rect(0, 0, 6, 6), Some(size(6, 6)), None);
    let second = window(2, first.current, first.minimum, None);
    assert_eq!(
        solve(area, &[first, second], &[]),
        Err(LayoutError::NoFeasibleLayout {
            unknown_minimum: None
        })
    );
}

#[test]
fn oversized_stack_reports_the_member_whose_minimum_exceeds_the_work_area() {
    let area = rect(0, 0, 10, 10);
    let first = window(1, rect(0, 0, 6, 6), Some(size(6, 6)), None);
    let second = window(2, first.current, Some(size(11, 2)), None);
    assert_eq!(
        solve(area, &[second, first], &[&[id(1), id(2)]]),
        Err(LayoutError::MinimumOutsideWorkArea { window: id(2) })
    );
}

#[test]
fn three_overlapping_preferences_are_compromised_by_the_minimum_total_size_error() {
    let area = rect(0, 0, 1920, 1040);
    let selected = [
        window(
            1,
            rect(0, 0, 850, 700),
            Some(size(300, 250)),
            Some(size(850, 700)),
        ),
        window(
            2,
            rect(80, 50, 850, 700),
            Some(size(300, 250)),
            Some(size(850, 700)),
        ),
        window(
            3,
            rect(160, 100, 850, 700),
            Some(size(300, 250)),
            Some(size(850, 700)),
        ),
    ];
    let result = solve(area, &selected, &[]).unwrap();
    let error: i32 = result
        .iter()
        .map(|placement| {
            (placement.target.width - 850).abs() + (placement.target.height - 700).abs()
        })
        .sum();
    // 三窗横排至少少 630 像素。上下分隔一对只需合计少 360 像素高度。
    assert_eq!(error, 360);
    let reversed: Vec<_> = selected.iter().rev().copied().collect();
    assert_eq!(solve(area, &reversed, &[]).unwrap(), result);
}

#[test]
fn four_conflicting_preferred_sizes_finish_within_the_deterministic_budget() {
    let area = rect(0, 0, 1920, 1040);
    let selected: Vec<_> = (0..4)
        .map(|offset| {
            window(
                (offset + 1) as u64,
                rect(80 * offset, 50 * offset, 850, 700),
                Some(size(300, 250)),
                Some(size(850, 700)),
            )
        })
        .collect();
    let result = solve(area, &selected, &[]).unwrap();
    assert_eq!(result.len(), 4);
    let mut size_error = 0;
    for (index, placement) in result.iter().enumerate() {
        let target = placement.target;
        assert!(target.x >= 0 && target.x + target.width <= area.width);
        assert!(target.y >= 0 && target.y + target.height <= area.height);
        assert!(target.width >= 300 && target.height >= 250);
        assert!(result[..index]
            .iter()
            .all(|previous| separated(previous.target, target)));
        size_error += (target.width - 850).abs() + (target.height - 700).abs();
    }
    assert_eq!(size_error, 720);
}

#[test]
fn oversized_search_reports_budget_instead_of_infeasibility() {
    let selected: Vec<_> = (1..=400)
        .map(|value| window(value, rect(0, 0, 1, 1), None, None))
        .collect();
    assert_eq!(
        solve(rect(0, 0, 20, 20), &selected, &[]),
        Err(LayoutError::SearchLimit)
    );
}

fn small_rectangles(window: SelectedWindow) -> Vec<Rect> {
    let mut output = Vec::new();
    for width in 1..=4 {
        for height in 1..=3 {
            let allowed = match window.minimum {
                Some(minimum) => width >= minimum.width && height >= minimum.height,
                None => (width, height) == (window.current.width, window.current.height),
            };
            if allowed {
                for x in 0..=4 - width {
                    for y in 0..=3 - height {
                        output.push(rect(x, y, width, height));
                    }
                }
            }
        }
    }
    output
}

fn separated(a: Rect, b: Rect) -> bool {
    a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y
}

fn brute_force_pair(input: [SelectedWindow; 2]) -> Option<[Rect; 2]> {
    let mut best = None;
    for a in small_rectangles(input[0]) {
        for b in small_rectangles(input[1]) {
            if !separated(a, b) {
                continue;
            }
            let mut preferred_error = 0;
            let mut balanced_error = 0;
            let mut movement = 0;
            for (window, target) in input.into_iter().zip([a, b]) {
                if let Some(preference) = window.preferred_size {
                    preferred_error += (target.width - preference.width).abs()
                        + (target.height - preference.height).abs();
                } else {
                    // 4×3 工作区分两份，三个合法均分尺寸。
                    balanced_error += [(2, 3), (4, 1), (4, 2)]
                        .map(|(w, h)| (target.width - w).abs() + (target.height - h).abs())
                        .into_iter()
                        .min()
                        .unwrap();
                }
                movement +=
                    (window.current.x - target.x).abs() + (window.current.y - target.y).abs();
            }
            let relative_change = ((b.x - a.x) - (input[1].current.x - input[0].current.x)).abs()
                + ((b.y - a.y) - (input[1].current.y - input[0].current.y)).abs();
            let geometry = [a, b].map(|r| (r.x, r.y, r.width, r.height));
            let key = (
                preferred_error,
                balanced_error,
                movement,
                relative_change,
                geometry,
            );
            if best.as_ref().is_none_or(|(previous, _)| key < *previous) {
                best = Some((key, [a, b]));
            }
        }
    }
    best.map(|(_, targets)| targets)
}

#[test]
fn small_layouts_match_exhaustive_integer_geometry_for_every_priority() {
    let minima = [None, Some(size(1, 1)), Some(size(3, 2))];
    let preferences = [None, Some(size(4, 3)), Some(size(1, 2))];
    for a_min in minima {
        for b_min in minima {
            for a_pref in preferences {
                for b_pref in preferences {
                    let pair = [
                        window(1, rect(1, 1, 2, 2), a_min, a_pref),
                        window(2, rect(1, 0, 3, 2), b_min, b_pref),
                    ];
                    let outcome = solve(rect(0, 0, 4, 3), &[pair[1], pair[0]], &[]);
                    if let Some([a, b]) = brute_force_pair(pair) {
                        assert_eq!(
                            outcome.unwrap(),
                            [
                                Placement {
                                    window: id(1),
                                    target: a
                                },
                                Placement {
                                    window: id(2),
                                    target: b
                                },
                            ],
                            "{pair:?}"
                        );
                    } else {
                        assert!(
                            matches!(outcome, Err(LayoutError::NoFeasibleLayout { .. })),
                            "{pair:?}"
                        );
                    }
                }
            }
        }
    }
}
