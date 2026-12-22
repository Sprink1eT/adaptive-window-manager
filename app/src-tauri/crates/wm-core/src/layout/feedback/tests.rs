use crate::layout::{solve_layout_candidates, LayoutInput, SelectedWindow, Size};

use super::*;

fn id(value: u64) -> WindowId {
    WindowId::new(value).unwrap()
}

fn candidates() -> CandidateSet {
    let work_area = Rect {
        x: -30,
        y: 20,
        width: 160,
        height: 100,
    };
    let selected = [0, 1].map(|index| SelectedWindow {
        id: id((index + 1) as u64),
        current: Rect {
            x: -30 + 80 * index,
            y: 20,
            width: 80,
            height: 100,
        },
        minimum: Some(Size {
            width: 20,
            height: 20,
        }),
        preferred_size: None,
    });
    solve_layout_candidates(LayoutInput {
        work_area,
        selected: &selected,
        stacks: &[],
    })
    .unwrap()
}

#[test]
fn preview_cancellation_missing_activity_and_invalid_choices_record_nothing() {
    let candidates = candidates();
    let mut feedback = LayoutFeedback::new(&candidates);
    assert!(!feedback.record_selection(2));
    assert!(!feedback.confirm_applied(&candidates.candidates()[0].placements));
    feedback.finish();
    assert!(!feedback.record_selection(0));
    assert_eq!(feedback.report(), FeedbackReport::default());
}

#[test]
fn selection_is_independent_of_apply_success_and_manual_source() {
    let candidates = candidates();
    let expected = &candidates.candidates()[1].placements;
    let mut feedback = LayoutFeedback::new(&candidates);
    assert!(feedback.record_selection(1));
    assert!(!feedback.record_selection(0));
    assert!(!feedback.confirm_applied(&[expected[0], expected[0]]));
    let changed = Rect {
        x: expected[0].target.x + 5,
        ..expected[0].target
    };
    assert!(!feedback.observe_geometry(
        expected[0].window,
        changed,
        GeometrySource::ManualCompleted
    ));
    assert_eq!(
        feedback.report(),
        FeedbackReport {
            selection: Some(SelectionFeedback {
                candidate_index: 1,
                structure: LayoutStructure::Vertical
            }),
            corrections: CorrectionMetrics::default(),
        }
    );
    assert!(feedback.confirm_applied(&[expected[1], expected[0]]));
    assert!(!feedback.confirm_applied(expected));
    assert!(!feedback.observe_geometry(id(3), changed, GeometrySource::ManualCompleted));
    assert!(!feedback.observe_geometry(id(1), changed, GeometrySource::ManualInProgress));
    assert!(feedback.observe_geometry(id(1), changed, GeometrySource::ManualCompleted));
    assert!(!feedback.observe_geometry(id(1), changed, GeometrySource::ManualCompleted));
    let resized = Rect {
        width: changed.width - 4,
        ..changed
    };
    assert!(feedback.observe_geometry(id(1), resized, GeometrySource::ManualCompleted));
    assert_eq!(
        feedback.report().corrections,
        CorrectionMetrics {
            adjusted_windows: 1,
            moves: 1,
            resizes: 1,
            movement_px: 5,
            resize_px: 4,
        }
    );
}

#[test]
fn programmatic_or_unknown_movement_and_undo_end_correction_attribution() {
    let candidates = candidates();
    let expected = &candidates.candidates()[0].placements;
    for source in [
        GeometrySource::AutoFit,
        GeometrySource::Programmatic,
        GeometrySource::Unknown,
        GeometrySource::UndoRestore,
    ] {
        let mut feedback = LayoutFeedback::new(&candidates);
        assert!(feedback.record_selection(0));
        assert!(feedback.confirm_applied(expected));
        assert!(!feedback.observe_geometry(
            id(1),
            expected[0].target,
            GeometrySource::Programmatic
        ));
        let moved = Rect {
            x: expected[0].target.x + 4,
            ..expected[0].target
        };
        let observed = if source == GeometrySource::UndoRestore {
            expected[0].target
        } else {
            moved
        };
        assert!(!feedback.observe_geometry(id(1), observed, source));
        assert!(!feedback.observe_geometry(id(1), moved, GeometrySource::ManualCompleted));
        assert_eq!(feedback.report().corrections, CorrectionMetrics::default());
        assert!(feedback.report().selection.is_some());
    }
}

#[test]
fn offline_comparison_can_compare_correction_cost_without_reranking() {
    let candidates = candidates();
    let horizontal = &candidates.candidates()[0].placements;
    let vertical = &candidates.candidates()[1].placements;
    let desired = Rect {
        x: vertical[1].target.x + 2,
        ..vertical[1].target
    };
    let mut baseline = LayoutFeedback::new(&candidates);
    let mut alternative = LayoutFeedback::new(&candidates);
    for (feedback, index, placements) in [
        (&mut baseline, 0, horizontal),
        (&mut alternative, 1, vertical),
    ] {
        assert!(feedback.record_selection(index));
        assert!(feedback.confirm_applied(placements));
        assert!(feedback.observe_geometry(id(2), desired, GeometrySource::ManualCompleted));
        feedback.finish();
    }
    assert_eq!(baseline.report().selection.unwrap().candidate_index, 0);
    assert_eq!(alternative.report().selection.unwrap().candidate_index, 1);
    assert!(
        baseline.report().corrections.movement_px > alternative.report().corrections.movement_px
    );
    assert!(baseline.report().corrections.resize_px > alternative.report().corrections.resize_px);
    assert_eq!(alternative.report().corrections.movement_px, 2);
    assert_eq!(alternative.report().corrections.resize_px, 0);
}

#[test]
fn tracking_outlives_preview_but_cannot_confirm_a_second_choice() {
    let (mut tracking, original) = {
        let set = candidates();
        let mut feedback = LayoutFeedback::new(&set);
        let placements = &set.candidates()[0].placements;
        assert!(feedback.record_selection(0));
        assert!(feedback.confirm_applied(placements));
        (feedback.into_tracking().unwrap(), placements[0])
    };
    assert!(!tracking.record_selection(1));
    assert!(!tracking.confirm_applied(&[original]));
    let moved = Rect {
        x: original.target.x + 2,
        ..original.target
    };
    assert!(tracking.observe_geometry(original.window, moved, GeometrySource::ManualCompleted));
    assert_eq!(tracking.report().corrections.movement_px, 2);
    assert_eq!(tracking.report().selection.unwrap().candidate_index, 0);
}

#[test]
fn unrelated_changes_and_echoes_do_not_mask_a_later_external_move() {
    let set = candidates();
    let placements = &set.candidates()[0].placements;
    let mut feedback = LayoutFeedback::new(&set);
    assert!(feedback.record_selection(0));
    assert!(feedback.confirm_applied(placements));
    let mut f = feedback.into_tracking().unwrap();
    let Placement { window, target, .. } = placements[0];
    let intermediate = Rect {
        x: target.x + 40,
        ..target
    };
    f.observe_external_change(window, Some(intermediate), GeometrySource::Unknown, 100, 98);
    f.observe_external_change(
        window,
        Some(intermediate),
        GeometrySource::Programmatic,
        100,
        100,
    );
    f.observe_external_change(id(999), None, GeometrySource::Unknown, 100, 102);
    f.observe_external_change(window, Some(target), GeometrySource::Programmatic, 100, 105);
    let mut r = target;
    r.x += 5;
    assert!(f.observe_geometry(window, r, GeometrySource::ManualCompleted));
    r.x += 100;
    f.observe_external_change(window, Some(r), GeometrySource::Programmatic, 100, 300);
    r.x += 5;
    assert!(!f.observe_geometry(window, r, GeometrySource::ManualCompleted));
    assert_eq!(f.report().corrections.movement_px, 5);
}
