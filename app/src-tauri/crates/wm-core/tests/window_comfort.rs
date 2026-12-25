//! #358 单窗舒适尺寸与位置纯逻辑回归测试。

use wm_core::frame_geometry::Rect;
use wm_core::layout::window_comfort::{
    evaluate_window_comfort, ComfortError, ComfortInput, CoupledSizeOption, DecisionKind,
    DensityBias, DisplayConstraints, EvidenceSufficiency, ReasonCode, SizeBand, UserPreference,
    VerifiedDisplayConstraints,
};
use wm_core::layout::Size;

const WQHD: Rect = Rect {
    x: 0,
    y: 0,
    width: 2560,
    height: 1400,
};

fn verified_input(current_frame: Rect, constraints: VerifiedDisplayConstraints) -> ComfortInput {
    ComfortInput {
        work_area: WQHD,
        current_frame,
        dpi: 96,
        app_min_size: Some(Size {
            width: 480,
            height: 360,
        }),
        display_constraints: DisplayConstraints::Verified(constraints),
        preference: UserPreference::default(),
    }
}

fn assert_idempotent(input: &ComfortInput) {
    let first = evaluate_window_comfort(input).expect("first evaluation should succeed");
    if first.decision == DecisionKind::CannotFitOrConflict {
        return;
    }
    let second_input = ComfortInput {
        current_frame: first.recommended_frame,
        ..input.clone()
    };
    let second = evaluate_window_comfort(&second_input).expect("second evaluation should succeed");
    assert_eq!(
        second.decision,
        DecisionKind::KeepOriginal,
        "re-evaluating recommended_frame must stay KeepOriginal, got {:?} ({})",
        second.decision,
        second.reason_summary
    );
    assert_eq!(second.recommended_frame, first.recommended_frame);
}

#[test]
fn cramped_window_below_min_usable_expands_to_feasible_option() {
    let input = verified_input(
        Rect {
            x: 80,
            y: 110,
            width: 680,
            height: 860,
        },
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 1040,
                height: 680,
            },
            max_useful: Some(Size {
                width: 1960,
                height: 1220,
            }),
            preferred_band: Some(SizeBand {
                min: Size {
                    width: 1240,
                    height: 780,
                },
                max: Size {
                    width: 1680,
                    height: 1060,
                },
            }),
            coupled_options: Vec::new(),
        },
    );

    let result = evaluate_window_comfort(&input).unwrap();
    assert_eq!(result.decision, DecisionKind::AdjustSizeAndPosition);
    assert_eq!(result.evidence, EvidenceSufficiency::Sufficient);
    assert_eq!(result.reason_code, ReasonCode::ExpandedForUsability);
    assert!(result.recommended_frame.width >= 1040);
    assert!(result.recommended_frame.height >= 680);
    assert!(result.recommended_margins.left >= 0 && result.recommended_margins.right >= 0);
    assert_idempotent(&input);
}

#[test]
fn comfortable_window_stays_keep_original() {
    let frame = Rect {
        x: 560,
        y: 150,
        width: 1440,
        height: 980,
    };
    let input = verified_input(
        frame,
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 960,
                height: 640,
            },
            max_useful: Some(Size {
                width: 1920,
                height: 1280,
            }),
            preferred_band: Some(SizeBand {
                min: Size {
                    width: 1180,
                    height: 820,
                },
                max: Size {
                    width: 1680,
                    height: 1120,
                },
            }),
            coupled_options: Vec::new(),
        },
    );

    let result = evaluate_window_comfort(&input).unwrap();
    assert_eq!(result.decision, DecisionKind::KeepOriginal);
    assert_eq!(result.evidence, EvidenceSufficiency::Sufficient);
    assert_eq!(result.recommended_frame, frame);
    assert_idempotent(&input);
}

#[test]
fn position_only_preserves_exact_width_and_height() {
    let input = verified_input(
        Rect {
            x: 4,
            y: 6,
            width: 1260,
            height: 920,
        },
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 840,
                height: 620,
            },
            max_useful: Some(Size {
                width: 1700,
                height: 1240,
            }),
            preferred_band: Some(SizeBand {
                min: Size {
                    width: 1080,
                    height: 760,
                },
                max: Size {
                    width: 1460,
                    height: 1060,
                },
            }),
            coupled_options: Vec::new(),
        },
    );

    let result = evaluate_window_comfort(&input).unwrap();
    assert_eq!(result.decision, DecisionKind::AdjustPositionOnly);
    assert_eq!(result.recommended_frame.width, 1260);
    assert_eq!(result.recommended_frame.height, 920);
    assert!(result.recommended_margins.left > result.original_margins.left);
    assert_idempotent(&input);
}

#[test]
fn same_outer_frame_with_different_constraints_yields_distinct_decisions() {
    let same_frame = Rect {
        x: 120,
        y: 90,
        width: 980,
        height: 860,
    };
    let multi_column = verified_input(
        same_frame,
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 1320,
                height: 780,
            },
            max_useful: Some(Size {
                width: 2100,
                height: 1260,
            }),
            preferred_band: None,
            coupled_options: vec![CoupledSizeOption {
                min: Size {
                    width: 1380,
                    height: 820,
                },
                max: Size {
                    width: 1920,
                    height: 1180,
                },
                label: "多栏并行",
            }],
        },
    );
    let single_column = verified_input(
        same_frame,
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 760,
                height: 600,
            },
            max_useful: Some(Size {
                width: 1400,
                height: 1240,
            }),
            preferred_band: Some(SizeBand {
                min: Size {
                    width: 880,
                    height: 740,
                },
                max: Size {
                    width: 1220,
                    height: 1080,
                },
            }),
            coupled_options: Vec::new(),
        },
    );

    let r_multi = evaluate_window_comfort(&multi_column).unwrap();
    let r_single = evaluate_window_comfort(&single_column).unwrap();

    assert_eq!(r_multi.decision, DecisionKind::AdjustSizeAndPosition);
    assert_eq!(r_single.decision, DecisionKind::AdjustPositionOnly);
    assert_ne!(r_multi.recommended_frame, r_single.recommended_frame);
    assert_idempotent(&multi_column);
    assert_idempotent(&single_column);
}

#[test]
fn coupled_options_are_never_cross_combined() {
    let opt_a = CoupledSizeOption {
        min: Size {
            width: 900,
            height: 980,
        },
        max: Size {
            width: 1100,
            height: 1120,
        },
        label: "竖向列表",
    };
    let opt_b = CoupledSizeOption {
        min: Size {
            width: 1500,
            height: 700,
        },
        max: Size {
            width: 1750,
            height: 820,
        },
        label: "宽屏横排",
    };
    let input = verified_input(
        Rect {
            x: 200,
            y: 120,
            width: 1200,
            height: 900,
        },
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 800,
                height: 600,
            },
            max_useful: None,
            preferred_band: None,
            coupled_options: vec![opt_a, opt_b],
        },
    );

    let result = evaluate_window_comfort(&input).unwrap();
    for opt in &result.usable_options {
        let in_a = opt.size.width >= opt_a.min.width
            && opt.size.width <= opt_a.max.width
            && opt.size.height >= opt_a.min.height
            && opt.size.height <= opt_a.max.height;
        let in_b = opt.size.width >= opt_b.min.width
            && opt.size.width <= opt_b.max.width
            && opt.size.height >= opt_b.min.height
            && opt.size.height <= opt_b.max.height;
        assert!(
            in_a || in_b,
            "candidate {:?} cross-combined coupled options",
            opt.size
        );
    }
    assert_idempotent(&input);
}

#[test]
fn unknown_constraints_always_mark_insufficient_visual_only() {
    for app_min_size in [
        None,
        Some(Size {
            width: 480,
            height: 320,
        }),
    ] {
        let input = ComfortInput {
            work_area: WQHD,
            current_frame: Rect {
                x: 160,
                y: 120,
                width: 720,
                height: 500,
            },
            dpi: 96,
            app_min_size,
            display_constraints: DisplayConstraints::Unknown,
            preference: UserPreference::default(),
        };
        let result = evaluate_window_comfort(&input).unwrap();
        assert_eq!(result.evidence, EvidenceSufficiency::InsufficientVisualOnly);
        assert_ne!(result.decision, DecisionKind::AdjustSizeAndPosition);
        assert_idempotent(&input);
    }
}

#[test]
fn high_dpi_narrow_work_area_allows_single_tier_without_fabricating_slack() {
    let narrow = Rect {
        x: 0,
        y: 0,
        width: 1440,
        height: 900,
    };
    let exact = Size {
        width: 1440,
        height: 900,
    };
    let input = ComfortInput {
        work_area: narrow,
        current_frame: Rect {
            x: 0,
            y: 0,
            width: 1440,
            height: 900,
        },
        dpi: 192, // 200%
        app_min_size: Some(exact),
        display_constraints: DisplayConstraints::Verified(VerifiedDisplayConstraints {
            min_usable: exact,
            max_useful: Some(exact),
            preferred_band: None,
            coupled_options: Vec::new(),
        }),
        preference: UserPreference {
            density_bias: DensityBias::Compact,
            ..UserPreference::default()
        },
    };
    let result = evaluate_window_comfort(&input).unwrap();
    assert_eq!(result.decision, DecisionKind::KeepOriginal);
    assert_eq!(result.usable_options.len(), 1);
    assert_eq!(result.usable_options[0].size, exact);
    assert_eq!(
        result.usable_options[0].logical_size,
        Size {
            width: 720,
            height: 450
        }
    );
    assert_idempotent(&input);
}

#[test]
fn out_of_bounds_clamps_back_preserving_size() {
    let input = verified_input(
        Rect {
            x: 1800,
            y: 780,
            width: 1200,
            height: 900,
        },
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 960,
                height: 680,
            },
            max_useful: Some(Size {
                width: 1800,
                height: 1220,
            }),
            preferred_band: Some(SizeBand {
                min: Size {
                    width: 1080,
                    height: 760,
                },
                max: Size {
                    width: 1560,
                    height: 1080,
                },
            }),
            coupled_options: Vec::new(),
        },
    );
    let result = evaluate_window_comfort(&input).unwrap();
    assert_eq!(result.decision, DecisionKind::AdjustPositionOnly);
    assert_eq!(result.reason_code, ReasonCode::ClampedIntoWorkArea);
    assert_eq!(result.recommended_frame.width, 1200);
    assert_eq!(result.recommended_frame.height, 900);
    assert!(result.recommended_margins.right >= 0);
    assert!(result.recommended_margins.bottom >= 0);
    assert_idempotent(&input);
}

#[test]
fn verified_usability_overrides_conflicting_user_preference() {
    let mut input = verified_input(
        Rect {
            x: 400,
            y: 200,
            width: 1200,
            height: 850,
        },
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 1120,
                height: 760,
            },
            max_useful: Some(Size {
                width: 1920,
                height: 1200,
            }),
            preferred_band: None,
            coupled_options: Vec::new(),
        },
    );
    input.preference.target_band = Some(SizeBand {
        min: Size {
            width: 500,
            height: 400,
        },
        max: Size {
            width: 700,
            height: 550,
        },
    });
    let result = evaluate_window_comfort(&input).unwrap();
    assert!(result.recommended_frame.width >= 1120);
    assert!(result.recommended_frame.height >= 760);
    assert_idempotent(&input);
}

#[test]
fn conflicting_constraints_and_invalid_inputs() {
    // 最小可用尺寸大于工作区
    let too_big = verified_input(
        Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 700,
        },
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 2800,
                height: 900,
            },
            max_useful: None,
            preferred_band: None,
            coupled_options: Vec::new(),
        },
    );
    let r = evaluate_window_comfort(&too_big).unwrap();
    assert_eq!(r.decision, DecisionKind::CannotFitOrConflict);
    assert_eq!(r.evidence, EvidenceSufficiency::Conflicting);
    assert!(r.usable_options.is_empty());

    // min_usable > max_useful
    let inverted = verified_input(
        Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 700,
        },
        VerifiedDisplayConstraints {
            min_usable: Size {
                width: 1200,
                height: 800,
            },
            max_useful: Some(Size {
                width: 1000,
                height: 700,
            }),
            preferred_band: None,
            coupled_options: Vec::new(),
        },
    );
    assert_eq!(
        evaluate_window_comfort(&inverted).unwrap().decision,
        DecisionKind::CannotFitOrConflict
    );

    // 非法 DPI 与非法工作区
    let mut bad_dpi = inverted.clone();
    bad_dpi.dpi = 0;
    assert_eq!(
        evaluate_window_comfort(&bad_dpi),
        Err(ComfortError::InvalidDpi)
    );

    let mut bad_work = inverted;
    bad_work.work_area.width = 0;
    assert_eq!(
        evaluate_window_comfort(&bad_work),
        Err(ComfortError::InvalidWorkArea)
    );
}
