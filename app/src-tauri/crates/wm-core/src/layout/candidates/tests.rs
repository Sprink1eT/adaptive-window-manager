use std::collections::BTreeSet;

use crate::auto_fit_policy::WindowId;
use crate::layout::{solve_layout, SelectedWindow, Size};

use super::*;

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

fn window(value: u64, current: Rect) -> SelectedWindow {
    SelectedWindow {
        id: id(value),
        current,
        minimum: Some(Size {
            width: 10,
            height: 10,
        }),
        preferred_size: None,
    }
}

fn row() -> [SelectedWindow; 3] {
    [
        window(1, rect(-80, 0, 40, 90)),
        window(2, rect(-40, 0, 40, 90)),
        window(3, rect(0, 0, 40, 90)),
    ]
}

fn input<'a>(selected: &'a [SelectedWindow], stacks: &'a [&'a [WindowId]]) -> LayoutInput<'a> {
    LayoutInput {
        work_area: rect(-80, 0, 120, 90),
        selected,
        stacks,
    }
}

#[test]
fn keeps_the_exact_first_layout_and_adds_only_different_structures() {
    let selected = row();
    let request = input(&selected, &[]);
    let output = solve_layout_candidates(request).unwrap();
    assert!(output.search_complete());
    assert_eq!(
        output.candidates[0].placements,
        solve_layout(request).unwrap()
    );
    assert_eq!(
        output
            .candidates
            .iter()
            .map(|c| c.structure)
            .collect::<Vec<_>>(),
        [
            LayoutStructure::Horizontal,
            LayoutStructure::MainAndAuxiliaries,
            LayoutStructure::Vertical,
        ]
    );
    let primary = &output.candidates[1].placements;
    assert!(primary[0].target.width > primary[1].target.width);
    assert!(primary[0].target.height > primary[2].target.height);
    let reordered = [selected[2], selected[1], selected[0]];
    assert_eq!(
        output,
        solve_layout_candidates(input(&reordered, &[])).unwrap()
    );
}

#[test]
fn touching_on_the_cross_axis_does_not_offer_a_one_pixel_copy() {
    let selected = [window(1, rect(0, 0, 40, 1)), window(2, rect(40, 1, 40, 40))].map(|window| {
        SelectedWindow {
            minimum: None,
            ..window
        }
    });
    let request = LayoutInput {
        work_area: rect(0, 0, 80, 50),
        selected: &selected,
        stacks: &[],
    };
    let output = solve_layout_candidates(request).unwrap();
    assert_eq!(output.candidates.len(), 2);
    assert_eq!(
        output.candidates[0].placements,
        solve_layout(request).unwrap()
    );
    assert_eq!(output.candidates[1].structure, LayoutStructure::Vertical);
}

#[test]
fn a_different_main_window_in_the_exact_solution_does_not_hide_the_primary_template() {
    let selected = [
        (
            window(1, rect(0, 0, 20, 100)),
            Size {
                width: 60,
                height: 100,
            },
        ),
        (
            window(2, rect(40, 0, 60, 80)),
            Size {
                width: 40,
                height: 50,
            },
        ),
        (
            window(3, rect(60, 50, 40, 50)),
            Size {
                width: 40,
                height: 50,
            },
        ),
    ]
    .map(|(window, preference)| SelectedWindow {
        preferred_size: Some(preference),
        ..window
    });
    let request = LayoutInput {
        work_area: rect(0, 0, 100, 100),
        selected: &selected,
        stacks: &[],
    };
    let output = solve_layout_candidates(request).unwrap();
    let first = &output.candidates[0];
    assert_eq!(first.placements, solve_layout(request).unwrap());
    assert_eq!(first.placements[0].target.width, 60);
    assert_eq!(first.structure, LayoutStructure::Other);
    let preferred = &output.candidates[1];
    assert_eq!(preferred.structure, LayoutStructure::MainAndAuxiliaries);
    assert!(preferred.placements[1].target.width > preferred.placements[0].target.width);
    assert!(preferred.placements[1].target.width > preferred.placements[2].target.width);
}

#[test]
fn visible_area_breaks_ties_by_window_not_by_first_id_in_the_stack() {
    let work = rect(-80, 0, 120, 90);
    let selected = [
        window(1, rect(-500, 0, 400, 90)),
        window(2, rect(0, 0, 40, 90)),
        window(3, rect(-80, 0, 40, 90)),
    ];
    let stacks: &[&[WindowId]] = &[&[id(3), id(1)]];
    let slots = prepare(input(&selected, stacks)).unwrap();
    assert_eq!(slots[primary_slot(work, &slots)].members[0].id, id(2));
}

#[test]
fn existing_stacks_share_a_fixed_size_without_creating_other_overlaps() {
    let mut selected = row();
    selected[0].current = rect(-80, 0, 30, 30);
    selected[0].minimum = None;
    let paired = [id(1), id(3)];
    let stacks: &[&[WindowId]] = &[&paired];
    let request = input(&selected, stacks);
    let output = solve_layout_candidates(request).unwrap();
    assert!(output.search_complete());
    assert_eq!(output.candidates.len(), 2);
    for candidate in output.candidates() {
        let [a, b, c] = candidate.placements.as_slice() else {
            panic!("窗口数应一致")
        };
        assert_eq!(a.target, c.target);
        assert_eq!((a.target.width, a.target.height), (30, 30));
        assert!(
            a.target.x + a.target.width <= b.target.x
                || b.target.x + b.target.width <= a.target.x
                || a.target.y + a.target.height <= b.target.y
                || b.target.y + b.target.height <= a.target.y
        );
    }
    assert!(matches!(
        solve_layout_candidates(input(&selected[..2], &[&paired])),
        Err(LayoutError::PartialStack { .. })
    ));
}

#[test]
fn one_feasible_structure_is_returned_without_pixel_variants() {
    let selected = [
        window(1, rect(-80, 0, 60, 90)),
        window(2, rect(-20, 0, 60, 90)),
    ]
    .map(|mut window| {
        window.minimum = None;
        window
    });
    let output = solve_layout_candidates(input(&selected, &[])).unwrap();
    assert!(output.search_complete());
    assert_eq!(output.candidates.len(), 1);
    assert_eq!(output.candidates[0].structure, LayoutStructure::Horizontal);
}

#[test]
fn keeps_one_or_two_verified_layouts_when_the_shared_budget_runs_out() {
    let selected = row();
    let request = input(&selected, &[]);
    let slots = prepare(request).unwrap();
    let first = solve_prepared(request.work_area, &slots, &mut Budget::default()).unwrap();
    let all = solve_layout_candidates(request).unwrap();
    for (units, expected) in [(0, 1), (12, 2)] {
        let result = collect(
            request.work_area,
            &slots,
            first.clone(),
            &mut Budget::limited(units),
        );
        assert!(!result.search_complete());
        assert_eq!(result.candidates(), &all.candidates()[..expected]);
    }
    assert_eq!(
        solve_with_budget(request, &mut Budget::limited(0)),
        Err(LayoutError::SearchLimit)
    );
    let impossible = selected.map(|window| SelectedWindow {
        minimum: Some(Size {
            width: 100,
            height: 80,
        }),
        ..window
    });
    assert_eq!(
        solve_with_budget(input(&impossible, &[]), &mut Budget::limited(0)),
        Err(LayoutError::NoFeasibleLayout {
            unknown_minimum: None
        })
    );
}

#[test]
fn templates_are_bounded_unique_and_valid_under_mixed_minima_and_preferences() {
    for a_fixed in [false, true] {
        for width in [20, 35, 50] {
            let mut selected = row();
            selected[0].current = rect(-80, -10, width, 35);
            if a_fixed {
                selected[0].minimum = None;
            }
            selected[1].minimum = Some(Size { width, height: 45 });
            selected[2].preferred_size = Some(Size {
                width: 500,
                height: 1000,
            });
            let request = input(&selected, &[]);
            let result = solve_layout_candidates(request).unwrap();
            assert!(result.candidates.len() <= 3 && result.search_complete());
            assert_eq!(
                result.candidates.len(),
                result
                    .candidates
                    .iter()
                    .map(|c| c.structure)
                    .collect::<BTreeSet<_>>()
                    .len()
            );
            for candidate in result.candidates() {
                for (index, (window, placement)) in
                    selected.iter().zip(&candidate.placements).enumerate()
                {
                    assert_eq!(window.id, placement.window);
                    let target = placement.target;
                    assert!(
                        target.x >= -80
                            && target.x + target.width <= 40
                            && target.y >= 0
                            && target.y + target.height <= 90
                    );
                    match window.minimum {
                        Some(minimum) => assert!(
                            target.width >= minimum.width && target.height >= minimum.height
                        ),
                        None => assert_eq!(
                            (target.width, target.height),
                            (window.current.width, window.current.height)
                        ),
                    }
                    assert!(candidate.placements[..index].iter().all(|p| {
                        let p = p.target;
                        target.x + target.width <= p.x
                            || p.x + p.width <= target.x
                            || target.y + target.height <= p.y
                            || p.y + p.height <= target.y
                    }));
                }
            }
        }
    }
}
