//! 纯离线集成测试（零真实窗口、零 UIA）：
//! - 验证左右镜像对称性（同时覆盖保留容器与 Blink 剪枝静态容器两种树形）。
//! - 验证搜索框、双侧可编辑、无输入框、树截断/过期/超时/归属未证一律停手。
//! - 显式固定两个无法靠纯非文本结构区分的失败反例（同构搜索窗、底部搜索侧栏）。
//! - 直接对接 #345 `wm_core::layout::region_evidence::decide_new_window_placement`，证明未核实候选绝不触发移动。

use input_anchor_probe::detector::{
    detect_from_snapshot, detect_from_walker_pair, detect_input_anchored_pane,
};
use input_anchor_probe::diagram::render_comparison_svg;
use input_anchor_probe::fixtures::{
    all_scenarios, evaluate_scenario, synthetic_snapshot_with_shape, wrap_in_host_tree,
    ChosenRegion, ScenarioId, SyntheticTreeShape, Verdict, VIEWPORT,
};
use input_anchor_probe::model::{
    DetectionOutcome, Rect, SnapshotStatus, StructuralNode, UnknownReason, WalkerView,
    UIA_CONTROL_EDIT, UIA_CONTROL_GROUP,
};
use input_anchor_probe::run_offline_simulation;
use wm_core::frame_geometry::Rect as WmRect;
use wm_core::layout::region_evidence::{
    decide_new_window_placement, EvidenceStatus, PlacementDecision, RegionEvidence, WindowEvidence,
};

#[test]
fn mirrored_short_chat_and_top_search_sidebar_hit_both_tree_shapes() {
    for shape in [
        SyntheticTreeShape::WithContainers,
        SyntheticTreeShape::PrunedStaticContainers,
    ] {
        for (id, expected_x, expected_w) in [
            (ScenarioId::ShortChatLeft, 0, 640),
            (ScenarioId::ShortChatRight, 320, 640),
            (ScenarioId::SidebarSearchLeftChat, 0, 640),
            (ScenarioId::SidebarSearchRightChat, 320, 640),
        ] {
            let fixture = all_scenarios()
                .into_iter()
                .find(|f| f.id == id)
                .expect("scenario exists");
            let snap = synthetic_snapshot_with_shape(id, shape);
            let (outcome, _stats) = detect_from_snapshot(&snap);
            assert!(outcome.input_located());
            assert!(outcome.panel_located());
            assert!(!outcome.latest_reply_visible());

            match &outcome {
                DetectionOutcome::Candidate { panel_bounds, .. } => {
                    assert_eq!(panel_bounds.x, expected_x, "{id:?} {shape:?}");
                    assert_eq!(panel_bounds.width, expected_w, "{id:?} {shape:?}");
                }
                other => panic!("expected candidate for {id:?} {shape:?}, got {other:?}"),
            }

            let (region, verdict, iou) = evaluate_scenario(fixture.expected, &outcome);
            assert_eq!(region, ChosenRegion::ContentSide, "{id:?} {shape:?}");
            assert_eq!(verdict, Verdict::Hit, "{id:?} {shape:?}");
            assert!(iou.unwrap_or(0.0) >= 0.99, "{id:?} {shape:?}");
        }
    }
}

#[test]
fn top_search_only_both_editable_and_no_input_never_select_sidebar() {
    for shape in [
        SyntheticTreeShape::WithContainers,
        SyntheticTreeShape::PrunedStaticContainers,
    ] {
        for (id, expect_reason_kind, expect_input_only) in [
            (ScenarioId::BothSidesEditable, "ambiguous", false),
            (ScenarioId::OnlySidebarTopSearch, "top_only", true),
            (ScenarioId::NoInputBox, "no_input", false),
        ] {
            let fixture = all_scenarios()
                .into_iter()
                .find(|f| f.id == id)
                .expect("scenario exists");
            let snap = synthetic_snapshot_with_shape(id, shape);
            let (outcome, _) = detect_from_snapshot(&snap);
            assert!(!outcome.panel_located(), "{id:?} {shape:?}");
            assert!(!outcome.latest_reply_visible(), "{id:?} {shape:?}");
            assert_eq!(
                outcome.input_located(),
                expect_input_only,
                "{id:?} {shape:?}: {outcome:?}"
            );

            match &outcome {
                DetectionOutcome::Unknown { reason, .. } => match expect_reason_kind {
                    "ambiguous" => {
                        assert!(matches!(reason, UnknownReason::AmbiguousInputPanels { .. }))
                    }
                    "top_only" => assert!(matches!(
                        reason,
                        UnknownReason::TopOnlyInputPossibleSearch { top_edit_count: 1 }
                    )),
                    "no_input" => assert_eq!(*reason, UnknownReason::NoInputControl),
                    _ => unreachable!(),
                },
                other => panic!("expected unknown for {id:?} {shape:?}, got {other:?}"),
            }

            let (region, verdict, _) = evaluate_scenario(fixture.expected, &outcome);
            assert_eq!(region, ChosenRegion::Unknown, "{id:?} {shape:?}");
            assert_eq!(verdict, Verdict::ExpectedUnknown, "{id:?} {shape:?}");
        }
    }
}

#[test]
fn both_sides_editable_is_order_independent() {
    for shape in [
        SyntheticTreeShape::WithContainers,
        SyntheticTreeShape::PrunedStaticContainers,
    ] {
        let snap_a = synthetic_snapshot_with_shape(ScenarioId::BothSidesEditable, shape);
        let mut snap_b = snap_a.clone();
        snap_b.root.as_mut().unwrap().children[0].children[0]
            .children
            .reverse();

        let (out_a, _) = detect_from_snapshot(&snap_a);
        let (out_b, _) = detect_from_snapshot(&snap_b);
        assert_eq!(out_a, out_b, "{shape:?}");
        assert!(matches!(
            out_a,
            DetectionOutcome::Unknown {
                reason: UnknownReason::AmbiguousInputPanels { count: 2 },
                located_input_bounds: None
            }
        ));
    }
}

#[test]
fn structural_twin_and_bottom_search_sidebar_reproduce_fundamental_failures() {
    let scenarios = all_scenarios();

    // 同构反例：HTML 与 ShortChatLeft 完全一致，仅交换用户真实任务目标。
    let left_html = &scenarios
        .iter()
        .find(|f| f.id == ScenarioId::ShortChatLeft)
        .unwrap()
        .html;
    let twin_fixture = scenarios
        .iter()
        .find(|f| f.id == ScenarioId::StructuralTwinBottomSearch)
        .unwrap();
    assert_eq!(left_html, &twin_fixture.html);

    for shape in [
        SyntheticTreeShape::WithContainers,
        SyntheticTreeShape::PrunedStaticContainers,
    ] {
        let (twin_out, _) = detect_from_snapshot(&synthetic_snapshot_with_shape(
            ScenarioId::StructuralTwinBottomSearch,
            shape,
        ));
        let (twin_region, twin_verdict, _) = evaluate_scenario(twin_fixture.expected, &twin_out);
        assert_eq!(twin_region, ChosenRegion::Sidebar, "{shape:?}");
        assert_eq!(twin_verdict, Verdict::MisclassifiedSidebar, "{shape:?}");

        let bottom_fixture = scenarios
            .iter()
            .find(|f| f.id == ScenarioId::OnlySidebarBottomSearch)
            .unwrap();
        let (bottom_out, _) = detect_from_snapshot(&synthetic_snapshot_with_shape(
            ScenarioId::OnlySidebarBottomSearch,
            shape,
        ));
        let (bottom_region, bottom_verdict, _) =
            evaluate_scenario(bottom_fixture.expected, &bottom_out);
        assert_eq!(bottom_region, ChosenRegion::Sidebar, "{shape:?}");
        assert_eq!(bottom_verdict, Verdict::MisclassifiedSidebar, "{shape:?}");
    }
}

#[test]
fn truncated_stale_timeout_and_unverified_snapshots_always_stop() {
    // 复现 #349 反例：双侧可编辑仅读到一侧且标记 Truncated，绝不能再输出候选。
    let mut partial = synthetic_snapshot_with_shape(
        ScenarioId::BothSidesEditable,
        SyntheticTreeShape::WithContainers,
    );
    partial.root.as_mut().unwrap().children[0].children[0]
        .children
        .truncate(1);
    partial.status = SnapshotStatus::Truncated;
    let (out, stats) = detect_from_snapshot(&partial);
    assert_eq!(
        out,
        DetectionOutcome::Unknown {
            reason: UnknownReason::TreeTruncated,
            located_input_bounds: None
        }
    );
    assert!(stats.truncated);

    // 验证其余异常快照状态一律停手。
    for (status, expected_reason) in [
        (SnapshotStatus::Stale, UnknownReason::EvidenceStale),
        (SnapshotStatus::QueryTimeout, UnknownReason::QueryTimeout),
        (
            SnapshotStatus::OwnershipUnverified,
            UnknownReason::OwnershipUnverified,
        ),
        (SnapshotStatus::EmptyTree, UnknownReason::EmptyTree),
        (
            SnapshotStatus::HostUnavailable,
            UnknownReason::HostUnavailable,
        ),
    ] {
        let mut snap = synthetic_snapshot_with_shape(
            ScenarioId::ShortChatLeft,
            SyntheticTreeShape::WithContainers,
        );
        snap.status = status;
        let (out, _) = detect_from_snapshot(&snap);
        assert_eq!(
            out,
            DetectionOutcome::Unknown {
                reason: expected_reason,
                located_input_bounds: None
            }
        );
    }

    // RawFallback 发生截断或归属未证时，也不得退回 Control 给出不完整结论。
    let ctrl_only_edit = wrap_in_host_tree(
        vec![StructuralNode {
            control_type: UIA_CONTROL_EDIT,
            bounds: Rect {
                x: 12,
                y: 552,
                width: 616,
                height: 76,
            },
            is_offscreen: false,
            vertically_scrollable: false,
            vertical_view_size: None,
            children: Vec::new(),
        }],
        SnapshotStatus::Ok,
    );
    let mut raw_truncated = synthetic_snapshot_with_shape(
        ScenarioId::ShortChatLeft,
        SyntheticTreeShape::WithContainers,
    );
    raw_truncated.status = SnapshotStatus::Truncated;
    let (out_trunc, stats_trunc, chosen_status) =
        detect_from_walker_pair(ctrl_only_edit.clone(), Some(raw_truncated));
    assert_eq!(chosen_status, SnapshotStatus::Truncated);
    assert_eq!(stats_trunc.walker_view, WalkerView::RawFallback);
    assert_eq!(
        out_trunc,
        DetectionOutcome::Unknown {
            reason: UnknownReason::TreeTruncated,
            located_input_bounds: None
        }
    );

    let mut raw_unverified = ctrl_only_edit.clone();
    raw_unverified.status = SnapshotStatus::OwnershipUnverified;
    let (out_unv, _, status_unv) = detect_from_walker_pair(ctrl_only_edit, Some(raw_unverified));
    assert_eq!(status_unv, SnapshotStatus::OwnershipUnverified);
    assert_eq!(
        out_unv,
        DetectionOutcome::Unknown {
            reason: UnknownReason::OwnershipUnverified,
            located_input_bounds: None
        }
    );
}

#[test]
fn conflicting_unclear_edit_on_other_side_blocks_selection() {
    let other_side_mid_edit = StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x: 640,
            y: 0,
            width: 320,
            height: 640,
        },
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![StructuralNode {
            control_type: UIA_CONTROL_EDIT,
            bounds: Rect {
                x: 652,
                y: 280,
                width: 296,
                height: 36,
            },
            is_offscreen: false,
            vertically_scrollable: false,
            vertical_view_size: None,
            children: Vec::new(),
        }],
    };
    let left_chat = StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x: 0,
            y: 0,
            width: 640,
            height: 640,
        },
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![StructuralNode {
            control_type: UIA_CONTROL_EDIT,
            bounds: Rect {
                x: 12,
                y: 552,
                width: 616,
                height: 76,
            },
            is_offscreen: false,
            vertically_scrollable: false,
            vertical_view_size: None,
            children: Vec::new(),
        }],
    };
    let snap = wrap_in_host_tree(vec![left_chat, other_side_mid_edit], SnapshotStatus::Ok);
    let (out, _) = detect_input_anchored_pane(VIEWPORT, snap.root.as_ref().unwrap());
    assert_eq!(
        out,
        DetectionOutcome::Unknown {
            reason: UnknownReason::AmbiguousInputPanels { count: 2 },
            located_input_bounds: None
        }
    );
}

#[test]
fn all_outcomes_stay_unverified_candidates_and_refuse_movement_in_345_gate() {
    let work = WmRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let title = WmRect {
        x: 10,
        y: 0,
        width: 140,
        height: 30,
    };
    let browser = WindowEvidence::verified(
        WmRect {
            x: 50,
            y: 100,
            width: 900,
            height: 780,
        },
        title,
        WmRect {
            x: 0,
            y: 60,
            width: 740,
            height: 660,
        },
    );

    for shape in [
        SyntheticTreeShape::WithContainers,
        SyntheticTreeShape::PrunedStaticContainers,
    ] {
        let (report, svg) = run_offline_simulation(shape);
        assert_eq!(report.scenarios.len(), 9);
        assert!(svg.contains("production_verified=false"));
        assert!(svg.contains("latest_reply_visible=false"));
        let json = report.to_sanitized_json();
        assert!(json.contains("\"production_verified\": false"));
        assert!(json.contains("\"latest_reply_visible\": false"));
        assert!(json.contains("\"page_wait_ms\":"));
        assert!(json.contains("\"structure_read_ms\":"));
        assert!(json.contains("\"retry_wait_ms\":"));
        assert!(json.contains("\"detect_us\":"));

        for sc in &report.scenarios {
            let candidates: Vec<WmRect> = match &sc.outcome {
                DetectionOutcome::Candidate { panel_bounds, .. } => vec![WmRect {
                    x: panel_bounds.x,
                    y: 40 + panel_bounds.y,
                    width: panel_bounds.width,
                    height: panel_bounds.height,
                }],
                DetectionOutcome::Unknown { .. } => Vec::new(),
            };
            let incoming = WindowEvidence {
                frame: WmRect {
                    x: 430,
                    y: 170,
                    width: 960,
                    height: 680,
                },
                status: EvidenceStatus::Current,
                title: RegionEvidence::Verified(title),
                focus: RegionEvidence::UnverifiedCandidates(&candidates),
            };
            let decision = decide_new_window_placement(work, browser, incoming);
            assert!(
                matches!(decision, PlacementDecision::InsufficientEvidence { .. }),
                "scenario {:?} ({shape:?}) unexpectedly produced {decision:?}",
                sc.id
            );
        }
    }

    // 确认示意图仅基于检测输出渲染，不包含任何“真值”字段。
    let (report, _) = run_offline_simulation(SyntheticTreeShape::WithContainers);
    let panels = Vec::new();
    let empty_svg = render_comparison_svg("offline-sim", report.viewport, &panels);
    assert!(empty_svg.starts_with("<svg"));
}
