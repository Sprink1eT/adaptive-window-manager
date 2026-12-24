//! 纯离线单元测试：零真实窗口、零 UIA，仅验证非文本结构识别器、真值隔离、边界退化与对照图输出。

use web_region_probe::detector::{
    count_document_descendants, detect_from_snapshot, detect_from_walker_pair,
    detect_primary_scrollable_pane,
};
use web_region_probe::diagram::{render_comparison_svg, DiagramPanel};
use web_region_probe::fixtures::{
    all_scenarios, build_scenario, evaluate_scenario, is_expected_behavior, synthetic_snapshot,
    ExpectedOutcome, ScenarioId, Verdict, UIA_CONTROL_DOCUMENT, UIA_CONTROL_GROUP,
    UIA_CONTROL_PANE, UIA_CONTROL_WINDOW, VIEWPORT,
};
use web_region_probe::model::{
    DetectionOutcome, Rect, SnapshotStatus, StructuralNode, TreeSnapshot, UnknownReason, WalkerView,
};
use web_region_probe::run_offline_simulation;

#[test]
fn a1_left_and_right_chat_both_hit_same_outer_viewport() {
    for (id, expected_x) in [(ScenarioId::LeftChat, 0), (ScenarioId::RightChat, 320)] {
        let fixture = build_scenario(id);
        let snapshot = synthetic_snapshot(id);
        let (outcome, stats) = detect_from_snapshot(&snapshot);
        let (verdict, iou) = evaluate_scenario(fixture.expected, &outcome);

        assert_eq!(verdict, Verdict::Hit, "scenario {:?} should hit", id);
        assert!(iou.unwrap_or(0.0) >= 0.99);
        assert_eq!(stats.scrollable_subpanes, 1);

        match outcome {
            DetectionOutcome::Candidate { bounds, signals } => {
                assert_eq!(
                    bounds,
                    Rect {
                        x: expected_x,
                        y: 0,
                        width: 640,
                        height: 640
                    }
                );
                assert!(signals.vertically_scrollable);
                assert!(signals.vertical_view_size.unwrap_or(100.0) < 60.0);
                assert_eq!(signals.width_ratio_pct, 66);
                assert!(signals.stacked_child_rows >= 7);
            }
            DetectionOutcome::Unknown(reason) => {
                panic!("expected candidate for {:?}, got {:?}", id, reason)
            }
        }
    }
}

#[test]
fn a2_ambiguous_pair_returns_unknown_regardless_of_sibling_order() {
    let fixture = build_scenario(ScenarioId::AmbiguousPair);
    let snapshot = synthetic_snapshot(ScenarioId::AmbiguousPair);
    let (outcome_forward, stats_forward) = detect_from_snapshot(&snapshot);

    // 反转两个相同滚动子面板的兄弟顺序，确保识别器与遍历顺序完全无关。
    let mut reversed_snapshot = snapshot.clone();
    let root = reversed_snapshot.root.as_mut().expect("synthetic root");
    let panes = &mut root.children[0].children[0].children[0].children;
    panes.reverse();
    let (outcome_reversed, stats_reversed) = detect_from_snapshot(&reversed_snapshot);

    assert_eq!(
        outcome_forward,
        DetectionOutcome::Unknown(UnknownReason::AmbiguousCandidates { count: 2 })
    );
    assert_eq!(outcome_reversed, outcome_forward);
    assert_eq!(stats_forward.scrollable_subpanes, 2);
    assert_eq!(stats_reversed.scrollable_subpanes, 2);

    let (verdict, iou) = evaluate_scenario(fixture.expected, &outcome_forward);
    assert_eq!(verdict, Verdict::Unknown);
    assert_eq!(iou, None);
    assert!(is_expected_behavior(fixture.expected, verdict));
}

#[test]
fn a2_missing_cues_returns_unknown_without_guessing_side() {
    let fixture = build_scenario(ScenarioId::MissingCues);
    let snapshot = synthetic_snapshot(ScenarioId::MissingCues);
    let (outcome, stats) = detect_from_snapshot(&snapshot);

    assert_eq!(
        outcome,
        DetectionOutcome::Unknown(UnknownReason::NoScrollablePane)
    );
    assert_eq!(stats.scrollable_subpanes, 0);

    let (verdict, _) = evaluate_scenario(fixture.expected, &outcome);
    assert_eq!(verdict, Verdict::Unknown);
    assert!(is_expected_behavior(fixture.expected, verdict));
}

#[test]
fn nested_wrapper_collapses_without_causing_false_ambiguity() {
    let inner_pane = StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x: 324,
            y: 4,
            width: 632,
            height: 632,
        },
        is_offscreen: false,
        vertically_scrollable: true,
        vertical_view_size: Some(48.0),
        children: Vec::new(),
    };
    let outer_wrapper = StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x: 320,
            y: 0,
            width: 640,
            height: 640,
        },
        is_offscreen: false,
        vertically_scrollable: true,
        vertical_view_size: Some(48.0),
        children: vec![inner_pane.clone()],
    };
    let root = StructuralNode {
        control_type: UIA_CONTROL_DOCUMENT,
        bounds: VIEWPORT,
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: Some(100.0),
        children: vec![outer_wrapper],
    };

    let (outcome, stats) = detect_primary_scrollable_pane(VIEWPORT, &root);
    assert_eq!(stats.scrollable_subpanes, 1);
    match outcome {
        DetectionOutcome::Candidate { bounds, .. } => assert_eq!(bounds, inner_pane.bounds),
        other => panic!("expected collapsed inner candidate, got {:?}", other),
    }
}

#[test]
fn full_viewport_root_scrollbar_is_ignored() {
    let root_only_scroll = StructuralNode {
        control_type: UIA_CONTROL_DOCUMENT,
        bounds: VIEWPORT,
        is_offscreen: false,
        vertically_scrollable: true,
        vertical_view_size: Some(50.0),
        children: Vec::new(),
    };
    let (outcome, stats) = detect_primary_scrollable_pane(VIEWPORT, &root_only_scroll);
    assert_eq!(
        outcome,
        DetectionOutcome::Unknown(UnknownReason::NoScrollablePane)
    );
    assert_eq!(stats.scrollable_nodes, 1);
    assert_eq!(stats.scrollable_subpanes, 0);
}

#[test]
fn failure_snapshots_always_degrade_to_explicit_unknown() {
    let cases = [
        (
            SnapshotStatus::OwnershipUnverified,
            UnknownReason::OwnershipUnverified,
        ),
        (SnapshotStatus::QueryTimeout, UnknownReason::QueryTimeout),
        (SnapshotStatus::EmptyTree, UnknownReason::EmptyTree),
        (
            SnapshotStatus::HostUnavailable,
            UnknownReason::HostUnavailable,
        ),
    ];

    for (status, expected_reason) in cases {
        let snap = TreeSnapshot {
            viewport: VIEWPORT,
            root: None,
            status,
            elapsed_ms: 12,
        };
        let (outcome, _) = detect_from_snapshot(&snap);
        assert_eq!(outcome, DetectionOutcome::Unknown(expected_reason));
    }

    let root = synthetic_snapshot(ScenarioId::LeftChat).root.unwrap();
    let (invalid_vp_outcome, _) = detect_primary_scrollable_pane(
        Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 640,
        },
        &root,
    );
    assert_eq!(
        invalid_vp_outcome,
        DetectionOutcome::Unknown(UnknownReason::InvalidViewport)
    );
}

#[test]
fn fixtures_are_self_contained_non_text_geometric_html() {
    for fixture in all_scenarios() {
        let lower = fixture.html.to_ascii_lowercase();
        assert!(lower.contains("<title></title>"));
        assert!(!lower.contains("http://"));
        assert!(!lower.contains("https://"));
        assert!(!lower.contains("<script"));
        assert!(!lower.contains("aria-"));
        assert!(!lower.contains("role="));
        assert!(!lower.contains("chat"));
        assert!(!lower.contains("sidebar"));
    }
}

#[test]
fn a3_svg_diagram_is_driven_strictly_by_detection_outcome_not_ground_truth() {
    let (report, svg) = run_offline_simulation();
    assert_eq!(report.runtime.execution_mode, "offline-sim");
    assert_eq!(report.scenarios.len(), 4);

    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("Mode: offline-sim"));
    assert!(svg.contains("Unverified candidate only (not production Verified)"));
    assert!(svg.contains("CANDIDATE (unverified)"));
    assert!(svg.contains("UNKNOWN (ambiguous(2))"));
    assert!(svg.contains("UNKNOWN (no_scrollable_pane)"));

    // 即便手动把某场景的真值改成相反侧，只要 DetectionOutcome 不变，SVG 输出必须逐字节一致。
    let panels: Vec<DiagramPanel> = report
        .scenarios
        .iter()
        .map(|sc| DiagramPanel {
            scenario_code: sc.id.as_code(),
            title: sc.id.panel_title(),
            outcome: sc.outcome.clone(),
            stats: sc.stats.clone(),
        })
        .collect();
    let svg_rebuilt = render_comparison_svg("offline-sim", VIEWPORT, &panels);
    assert_eq!(svg, svg_rebuilt);

    // 确认错误预测在真值核对阶段会被如实标为 Misclassified。
    let wrong_expected = ExpectedOutcome::SinglePane(Rect {
        x: 320,
        y: 0,
        width: 640,
        height: 640,
    });
    let (verdict, iou) = evaluate_scenario(wrong_expected, &report.scenarios[0].outcome);
    assert_eq!(verdict, Verdict::Misclassified);
    assert!(iou.unwrap_or(1.0) < 0.70);

    // 确认 JSON 报告明确标记 production_verified: false、offline-sim 及 R1 文档子树统计字段。
    let json = report.to_sanitized_json();
    assert!(json.contains("\"production_verified\": false"));
    assert!(json.contains("\"execution_mode\": \"offline-sim\""));
    assert!(json.contains("\"document_descendants\":23"));
    assert!(json.contains("\"control_view_document_descendants\":23"));
    assert!(json.contains("\"raw_view_document_descendants\":0"));
    assert!(json.contains("\"walker_view\":\"control\""));
}

#[test]
fn document_descendants_ignores_native_host_chrome_and_counts_inner_subtree() {
    // 即使外壳有多个原生节点，只要 Document (50030) 内无子节点，document_descendants 必须为 0。
    let empty_doc_tree = StructuralNode {
        control_type: UIA_CONTROL_WINDOW,
        bounds: VIEWPORT,
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![StructuralNode {
            control_type: UIA_CONTROL_PANE,
            bounds: VIEWPORT,
            is_offscreen: false,
            vertically_scrollable: false,
            vertical_view_size: None,
            children: vec![StructuralNode {
                control_type: UIA_CONTROL_DOCUMENT,
                bounds: VIEWPORT,
                is_offscreen: false,
                vertically_scrollable: false,
                vertical_view_size: None,
                children: Vec::new(),
            }],
        }],
    };
    assert_eq!(count_document_descendants(&empty_doc_tree), 0);

    let populated = synthetic_snapshot(ScenarioId::RightChat)
        .root
        .expect("synthetic root");
    // 1 flex wrapper + 2 panes + (4 + 16) blocks = 23 个位于 Document 内部的后代节点。
    assert_eq!(count_document_descendants(&populated), 23);
}

#[test]
fn walker_pair_prefers_control_and_falls_back_to_raw_without_masking_ownership() {
    let empty_doc_ctrl = TreeSnapshot {
        viewport: VIEWPORT,
        root: Some(StructuralNode {
            control_type: UIA_CONTROL_WINDOW,
            bounds: VIEWPORT,
            is_offscreen: false,
            vertically_scrollable: false,
            vertical_view_size: None,
            children: vec![StructuralNode {
                control_type: UIA_CONTROL_DOCUMENT,
                bounds: VIEWPORT,
                is_offscreen: false,
                vertically_scrollable: false,
                vertical_view_size: None,
                children: Vec::new(),
            }],
        }),
        status: SnapshotStatus::Ok,
        elapsed_ms: 5,
    };
    let populated_raw = synthetic_snapshot(ScenarioId::RightChat);

    // Control 视图 Document 子树为空时，回退至 RawFallback 并如实记录两侧文档后代数。
    let (outcome, stats, status) =
        detect_from_walker_pair(empty_doc_ctrl.clone(), Some(populated_raw.clone()));
    assert_eq!(status, SnapshotStatus::Ok);
    assert_eq!(stats.walker_view, WalkerView::RawFallback);
    assert_eq!(stats.control_view_document_descendants, 0);
    assert_eq!(stats.raw_view_document_descendants, 23);
    assert_eq!(stats.document_descendants, 23);
    assert!(matches!(outcome, DetectionOutcome::Candidate { bounds, .. } if bounds.x == 320));

    // Control 视图本身已有文档后代和滚动节点时，保持 Control 视图不被 Raw 覆盖。
    let populated_ctrl = synthetic_snapshot(ScenarioId::LeftChat);
    let (ctrl_outcome, ctrl_stats, _) =
        detect_from_walker_pair(populated_ctrl, Some(populated_raw));
    assert_eq!(ctrl_stats.walker_view, WalkerView::Control);
    assert_eq!(ctrl_stats.control_view_document_descendants, 23);
    assert_eq!(ctrl_stats.raw_view_document_descendants, 23);
    assert!(matches!(ctrl_outcome, DetectionOutcome::Candidate { bounds, .. } if bounds.x == 0));

    // 若 Raw 视图检出进程归属越界，必须直接向上传递 OwnershipUnverified，绝不静默吞掉。
    let bad_raw = TreeSnapshot {
        viewport: VIEWPORT,
        root: None,
        status: SnapshotStatus::OwnershipUnverified,
        elapsed_ms: 2,
    };
    let (err_outcome, err_stats, err_status) =
        detect_from_walker_pair(empty_doc_ctrl, Some(bad_raw));
    assert_eq!(err_status, SnapshotStatus::OwnershipUnverified);
    assert_eq!(err_stats.walker_view, WalkerView::RawFallback);
    assert_eq!(
        err_outcome,
        DetectionOutcome::Unknown(UnknownReason::OwnershipUnverified)
    );
}
