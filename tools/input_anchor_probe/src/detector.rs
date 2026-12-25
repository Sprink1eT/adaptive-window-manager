//! 纯非文本输入区锚定识别器：
//! - 严格只在快照完整（`SnapshotStatus::Ok`）时输出候选，截断、过期、超时或归属不明一律返回未知。
//! - 仅依据可见编辑控件（`Edit`）的类型、层次、边界及与相邻面板的几何关系判断，
//!   绝不读取文本/标题/名称/DOM，也不使用固定左右、最大面积或唯一滚动条作为答案。
//! - 严格区分“能定位输入区”“能定位对话面板候选”“能看见最新回复（始终为 false）”。

use std::collections::BTreeMap;

use crate::model::{
    DetectionOutcome, EditAnchorKind, InputAnchorSignals, PanelSource, Rect, SnapshotStatus,
    StructuralNode, TreeSnapshot, TreeStats, UnknownReason, WalkerView, UIA_CONTROL_DOCUMENT,
    UIA_CONTROL_EDIT,
};

/// 视口与容器边界容差（像素），吸收高 DPI 取整与 1px 边框误差。
const EDGE_TOLERANCE_PX: i32 = 8;
/// 编辑控件最小可见尺寸，过滤极小装饰或零面积占位。
const MIN_EDIT_WIDTH_PX: i32 = 40;
const MIN_EDIT_HEIGHT_PX: i32 = 16;
/// 全视口面积阈值：编辑控件本身不得几乎占满整个视口。
const MAX_EDIT_AREA_PCT: i64 = 80;
/// 面板容器最小尺寸阈值，过滤按钮、滚动条与行内小容器。
const MIN_SUBPANE_WIDTH_PX: i32 = 120;
const MIN_SUBPANE_HEIGHT_PX: i32 = 200;
const MIN_ANCESTOR_HEIGHT_PX: i32 = 240;
/// 非全幅子面板阈值：宽度不超过 92% 或面积不超过 88%，避免把根文档自身误当作单侧面板。
const MAX_SUBPANE_WIDTH_PCT: i64 = 92;
const MAX_SUBPANE_AREA_PCT: i64 = 88;
/// 兄弟补集面板的最小高度占比与最小宽度。
const MIN_COMPLEMENT_SIBLING_HEIGHT_PCT: i64 = 75;
const MIN_COMPLEMENT_WIDTH_PX: i32 = 160;
/// 面板纵向锚定分类阈值。
const TOP_ANCHOR_MAX_ABOVE_PX: i32 = 80;
const TOP_ANCHOR_MAX_CENTER_Y_PCT: i64 = 30;
const TOP_ANCHOR_MIN_BELOW_PX: i32 = 160;
const BOTTOM_ANCHOR_MAX_BELOW_PX: i32 = 96;
const BOTTOM_ANCHOR_MIN_CENTER_Y_PCT: i64 = 65;
const BOTTOM_ANCHOR_MIN_ABOVE_PX: i32 = 160;
/// 嵌套包裹层折叠与面板去重阈值。
const WRAPPER_OVERLAP_RATIO: f64 = 0.80;
const WRAPPER_MIN_INNER_AREA_PCT: i64 = 65;
const PANEL_DEDUP_IOU: f64 = 0.85;

#[derive(Clone)]
struct IndexedNode {
    enter: usize,
    exit: usize,
    depth: usize,
    control_type: i32,
    bounds: Rect,
    vertically_scrollable: bool,
}

#[derive(Clone)]
struct ResolvedEdit {
    bounds: Rect,
    control_type: i32,
    panel: Option<(Rect, PanelSource)>,
    anchor: EditAnchorKind,
    center_y_pct: u32,
    above_height_px: i32,
    below_height_px: i32,
}

/// 统计严格位于 `Document (50030)` 节点内部的后代节点数量（不含 `Document` 自身及宿主壳节点）。
pub fn count_document_descendants(root: &StructuralNode) -> usize {
    count_in_document(root, false, false)
}

/// 统计严格位于 `Document (50030)` 节点内部且类型为 `Edit (50004)` 的节点数量。
pub fn count_document_edit_nodes(root: &StructuralNode) -> usize {
    count_in_document(root, false, true)
}

fn count_in_document(node: &StructuralNode, inside_doc: bool, edits_only: bool) -> usize {
    let self_count = if inside_doc && (!edits_only || node.control_type == UIA_CONTROL_EDIT) {
        1
    } else {
        0
    };
    let child_inside = inside_doc || node.control_type == UIA_CONTROL_DOCUMENT;
    self_count
        + node
            .children
            .iter()
            .map(|c| count_in_document(c, child_inside, edits_only))
            .sum::<usize>()
}

/// 在 `ControlViewWalker` 与可选 `RawViewWalker` 快照之间进行保守选择：
/// - 任何一方归属失败、超时或过期，立即传播该状态，绝不掩盖异常。
/// - 仅接受状态为 `SnapshotStatus::Ok` 的快照进入识别；若任一补充读取发生截断，不得退回不完整结果。
/// - 若 `Raw` 视图完整且在 `Document` 下暴露了更多节点或编辑控件，切换到 `RawFallback`
///   （WebView2 默认隐藏非语义 `<div>` 面板容器，仅 `RawViewWalker` 能看到兄弟容器几何）。
pub fn select_walker_snapshot(
    control: TreeSnapshot,
    raw: Option<TreeSnapshot>,
) -> (TreeSnapshot, WalkerView, usize, usize, usize, usize) {
    let ctrl_doc_desc = control.root.as_ref().map_or(0, count_document_descendants);
    let ctrl_edits = control.root.as_ref().map_or(0, count_document_edit_nodes);

    if matches!(
        control.status,
        SnapshotStatus::OwnershipUnverified | SnapshotStatus::QueryTimeout | SnapshotStatus::Stale
    ) {
        return (
            control,
            WalkerView::Control,
            ctrl_doc_desc,
            0,
            ctrl_edits,
            0,
        );
    }

    let Some(raw_snap) = raw else {
        return (
            control,
            WalkerView::Control,
            ctrl_doc_desc,
            0,
            ctrl_edits,
            0,
        );
    };

    let raw_doc_desc = raw_snap.root.as_ref().map_or(0, count_document_descendants);
    let raw_edits = raw_snap.root.as_ref().map_or(0, count_document_edit_nodes);

    if matches!(
        raw_snap.status,
        SnapshotStatus::OwnershipUnverified | SnapshotStatus::QueryTimeout | SnapshotStatus::Stale
    ) {
        return (
            raw_snap,
            WalkerView::RawFallback,
            ctrl_doc_desc,
            raw_doc_desc,
            ctrl_edits,
            raw_edits,
        );
    }

    if control.status == SnapshotStatus::Truncated {
        if raw_snap.status == SnapshotStatus::Ok
            && (raw_doc_desc > ctrl_doc_desc || raw_edits > ctrl_edits)
        {
            return (
                raw_snap,
                WalkerView::RawFallback,
                ctrl_doc_desc,
                raw_doc_desc,
                ctrl_edits,
                raw_edits,
            );
        }
        return (
            control,
            WalkerView::Control,
            ctrl_doc_desc,
            raw_doc_desc,
            ctrl_edits,
            raw_edits,
        );
    }

    if control.status == SnapshotStatus::Ok && raw_snap.status == SnapshotStatus::Truncated {
        // 补充读取已截断，无法排除漏掉的对侧候选，宁可保守报截断。
        return (
            raw_snap,
            WalkerView::RawFallback,
            ctrl_doc_desc,
            raw_doc_desc,
            ctrl_edits,
            raw_edits,
        );
    }

    let raw_adds_context = raw_snap.status == SnapshotStatus::Ok
        && (raw_doc_desc > ctrl_doc_desc || raw_edits > ctrl_edits);
    if raw_adds_context {
        (
            raw_snap,
            WalkerView::RawFallback,
            ctrl_doc_desc,
            raw_doc_desc,
            ctrl_edits,
            raw_edits,
        )
    } else {
        (
            control,
            WalkerView::Control,
            ctrl_doc_desc,
            raw_doc_desc,
            ctrl_edits,
            raw_edits,
        )
    }
}

/// 组合 `Control` 与可选 `Raw` 视图快照执行检测，并补齐视图来源及文档子树统计。
pub fn detect_from_walker_pair(
    control: TreeSnapshot,
    raw: Option<TreeSnapshot>,
) -> (DetectionOutcome, TreeStats, SnapshotStatus) {
    let (chosen, walker_view, ctrl_doc_desc, raw_doc_desc, ctrl_edits, raw_edits) =
        select_walker_snapshot(control, raw);
    let chosen_status = chosen.status;
    let (outcome, mut stats) = detect_from_snapshot(&chosen);
    stats.walker_view = walker_view;
    stats.control_view_document_descendants = ctrl_doc_desc;
    stats.raw_view_document_descendants = raw_doc_desc;
    stats.control_view_edit_nodes = ctrl_edits;
    stats.raw_view_edit_nodes = raw_edits;
    (outcome, stats, chosen_status)
}

/// 根据快照状态执行检测：严格修复 #349 的截断缺陷，只有 `SnapshotStatus::Ok` 才允许产生候选。
pub fn detect_from_snapshot(snapshot: &TreeSnapshot) -> (DetectionOutcome, TreeStats) {
    match snapshot.status {
        SnapshotStatus::OwnershipUnverified => (
            unknown_only(UnknownReason::OwnershipUnverified),
            TreeStats::default(),
        ),
        SnapshotStatus::QueryTimeout => (
            unknown_only(UnknownReason::QueryTimeout),
            TreeStats::default(),
        ),
        SnapshotStatus::Stale => (
            unknown_only(UnknownReason::EvidenceStale),
            TreeStats::default(),
        ),
        SnapshotStatus::HostUnavailable => (
            unknown_only(UnknownReason::HostUnavailable),
            TreeStats::default(),
        ),
        SnapshotStatus::EmptyTree => (unknown_only(UnknownReason::EmptyTree), TreeStats::default()),
        SnapshotStatus::Truncated => {
            let mut stats = snapshot
                .root
                .as_ref()
                .map_or_else(TreeStats::default, |root| {
                    collect_stats_only(snapshot.viewport, root)
                });
            stats.truncated = true;
            (unknown_only(UnknownReason::TreeTruncated), stats)
        }
        SnapshotStatus::Ok => match &snapshot.root {
            Some(root) => detect_input_anchored_pane(snapshot.viewport, root),
            None => (unknown_only(UnknownReason::EmptyTree), TreeStats::default()),
        },
    }
}

fn collect_stats_only(viewport: Rect, root: &StructuralNode) -> TreeStats {
    let mut stats = TreeStats::default();
    let mut histogram = BTreeMap::new();
    let mut clock = 0usize;
    let mut nodes = Vec::new();
    collect_nodes(
        viewport,
        root,
        0,
        false,
        &mut clock,
        &mut stats,
        &mut histogram,
        &mut nodes,
        &mut false,
    );
    stats.control_type_histogram = histogram.into_iter().collect();
    stats.document_descendants = count_document_descendants(root);
    stats.control_view_document_descendants = stats.document_descendants;
    stats.edit_nodes = count_document_edit_nodes(root);
    stats.control_view_edit_nodes = stats.edit_nodes;
    stats
}

/// 在给定完整结构树内，仅依据 `Document` 下可见编辑控件与相邻面板几何关系寻找唯一候选。
pub fn detect_input_anchored_pane(
    viewport: Rect,
    root: &StructuralNode,
) -> (DetectionOutcome, TreeStats) {
    if !viewport.is_valid() {
        return (
            unknown_only(UnknownReason::InvalidViewport),
            TreeStats::default(),
        );
    }

    let mut stats = TreeStats::default();
    let mut histogram: BTreeMap<i32, usize> = BTreeMap::new();
    let mut doc_nodes: Vec<IndexedNode> = Vec::new();
    let mut clock = 0usize;
    let mut has_document = false;

    collect_nodes(
        viewport,
        root,
        0,
        false,
        &mut clock,
        &mut stats,
        &mut histogram,
        &mut doc_nodes,
        &mut has_document,
    );

    stats.control_type_histogram = histogram.into_iter().collect();
    stats.document_descendants = count_document_descendants(root);
    stats.control_view_document_descendants = stats.document_descendants;
    stats.edit_nodes = count_document_edit_nodes(root);
    stats.control_view_edit_nodes = stats.edit_nodes;

    if stats.total_nodes == 0 || !has_document {
        return (unknown_only(UnknownReason::EmptyTree), stats);
    }

    let raw_edits: Vec<IndexedNode> = doc_nodes
        .iter()
        .filter(|n| is_valid_edit(viewport, n))
        .cloned()
        .collect();
    let edits = collapse_nested_wrappers(raw_edits);
    if edits.is_empty() {
        return (unknown_only(UnknownReason::NoInputControl), stats);
    }

    let raw_subpanes: Vec<IndexedNode> = doc_nodes
        .iter()
        .filter(|n| n.control_type != UIA_CONTROL_EDIT && is_valid_subpane(viewport, n))
        .cloned()
        .collect();
    let subpanes = collapse_nested_wrappers(raw_subpanes);
    stats.subpane_nodes = subpanes.len();

    let resolved_edits: Vec<ResolvedEdit> = edits
        .iter()
        .map(|edit| resolve_edit(viewport, edit, &subpanes))
        .collect();

    let scrollable_sibling_count = subpanes.iter().filter(|s| s.vertically_scrollable).count();

    // 当页面上存在多个未解析出独立父面板、但各自位于视口底部且横向分离的输入控件时
    // （如 Blink 剪枝了非滚动包裹层），绝不能选边或退回“仅单输入框”。
    let unresolved_bottom_edits: Vec<&ResolvedEdit> = resolved_edits
        .iter()
        .filter(|e| e.panel.is_none() && is_bottom_in_rect(viewport, e.bounds))
        .collect();
    if unresolved_bottom_edits.len() >= 2
        && has_horizontally_disjoint_pair(&unresolved_bottom_edits)
    {
        return (
            unknown_only(UnknownReason::AmbiguousInputPanels {
                count: unresolved_bottom_edits.len(),
            }),
            stats,
        );
    }

    let bottom_resolved: Vec<&ResolvedEdit> = resolved_edits
        .iter()
        .filter(|e| e.panel.is_some() && e.anchor == EditAnchorKind::BottomAnchored)
        .collect();
    let mut distinct_bottom_panels: Vec<Rect> = Vec::new();
    for edit in &bottom_resolved {
        let panel_rect = edit.panel.expect("checked is_some").0;
        if !distinct_bottom_panels
            .iter()
            .any(|existing| existing.iou(panel_rect) >= PANEL_DEDUP_IOU)
        {
            distinct_bottom_panels.push(panel_rect);
        }
    }

    if distinct_bottom_panels.len() >= 2 {
        return (
            unknown_only(UnknownReason::AmbiguousInputPanels {
                count: distinct_bottom_panels.len(),
            }),
            stats,
        );
    }

    if distinct_bottom_panels.len() == 1 {
        let panel = distinct_bottom_panels[0];
        // 若另一独立区域或横向分离的未归属区域仍存在位置不明的输入控件，保守放弃选边。
        let has_conflicting_unclear = resolved_edits.iter().any(|e| {
            if e.anchor != EditAnchorKind::UnclearPosition {
                return false;
            }
            match e.panel {
                Some((other_panel, _)) => other_panel.iou(panel) < PANEL_DEDUP_IOU,
                None => is_horizontally_disjoint(panel, e.bounds),
            }
        });
        if has_conflicting_unclear {
            return (
                unknown_only(UnknownReason::AmbiguousInputPanels { count: 2 }),
                stats,
            );
        }

        // 选取最靠近面板底部且与兄弟顺序无关的输入控件代表（若同面板内有多个底部框，按 y 最大、宽最大稳定选择）。
        let chosen = bottom_resolved
            .iter()
            .copied()
            .max_by_key(|e| (e.bounds.y, e.bounds.width, e.bounds.x))
            .expect("checked distinct_bottom_panels == 1");
        let panel_source = chosen.panel.expect("checked is_some").1;
        let top_edit_count = resolved_edits
            .iter()
            .filter(|e| e.anchor == EditAnchorKind::TopAnchored)
            .count();
        let upper_adjacent_bounds = Rect {
            x: panel.x,
            y: panel.y,
            width: panel.width,
            height: (chosen.bounds.y - panel.y).max(0),
        };

        return (
            DetectionOutcome::Candidate {
                panel_bounds: panel,
                input_bounds: chosen.bounds,
                upper_adjacent_bounds,
                signals: InputAnchorSignals {
                    edit_control_type: chosen.control_type,
                    panel_source,
                    edit_center_y_pct: chosen.center_y_pct,
                    above_height_px: chosen.above_height_px,
                    below_height_px: chosen.below_height_px,
                    total_edit_count: resolved_edits.len(),
                    bottom_edit_count: bottom_resolved.len(),
                    top_edit_count,
                    scrollable_sibling_count,
                },
            },
            stats,
        );
    }

    let single_input = (resolved_edits.len() == 1).then_some(resolved_edits[0].bounds);
    let top_count = resolved_edits
        .iter()
        .filter(|e| e.anchor == EditAnchorKind::TopAnchored)
        .count();
    if top_count == resolved_edits.len() {
        return (
            DetectionOutcome::Unknown {
                reason: UnknownReason::TopOnlyInputPossibleSearch {
                    top_edit_count: top_count,
                },
                located_input_bounds: single_input,
            },
            stats,
        );
    }
    if resolved_edits.iter().any(|e| e.panel.is_none()) {
        return (
            DetectionOutcome::Unknown {
                reason: UnknownReason::NoDistinctHostPanel {
                    edit_count: resolved_edits.len(),
                },
                located_input_bounds: single_input,
            },
            stats,
        );
    }

    (
        DetectionOutcome::Unknown {
            reason: UnknownReason::NoAnchoredInputPane {
                edit_count: resolved_edits.len(),
            },
            located_input_bounds: single_input,
        },
        stats,
    )
}

#[allow(clippy::too_many_arguments)]
fn collect_nodes(
    viewport: Rect,
    node: &StructuralNode,
    depth: usize,
    inside_doc: bool,
    clock: &mut usize,
    stats: &mut TreeStats,
    histogram: &mut BTreeMap<i32, usize>,
    doc_nodes: &mut Vec<IndexedNode>,
    has_document: &mut bool,
) {
    let enter = *clock;
    *clock += 1;

    stats.total_nodes += 1;
    if depth > stats.max_depth {
        stats.max_depth = depth;
    }
    *histogram.entry(node.control_type).or_insert(0) += 1;

    let visible = !node.is_offscreen && node.bounds.is_valid();
    if visible {
        stats.visible_nodes += 1;
    }
    if node.vertically_scrollable {
        stats.scrollable_nodes += 1;
    }

    let is_doc = node.control_type == UIA_CONTROL_DOCUMENT;
    if is_doc {
        *has_document = true;
    }
    let child_inside_doc = inside_doc || is_doc;

    for child in &node.children {
        collect_nodes(
            viewport,
            child,
            depth + 1,
            child_inside_doc,
            clock,
            stats,
            histogram,
            doc_nodes,
            has_document,
        );
    }

    let exit = *clock;
    *clock += 1;

    if inside_doc && visible {
        if let Some(clipped) = viewport.intersection(node.bounds) {
            if viewport.contains_with_tolerance(node.bounds, EDGE_TOLERANCE_PX) {
                doc_nodes.push(IndexedNode {
                    enter,
                    exit,
                    depth,
                    control_type: node.control_type,
                    bounds: clipped,
                    vertically_scrollable: node.vertically_scrollable,
                });
            }
        }
    }
}

fn is_valid_edit(viewport: Rect, node: &IndexedNode) -> bool {
    if node.control_type != UIA_CONTROL_EDIT {
        return false;
    }
    if node.bounds.width < MIN_EDIT_WIDTH_PX || node.bounds.height < MIN_EDIT_HEIGHT_PX {
        return false;
    }
    node.bounds.area() * 100 <= viewport.area() * MAX_EDIT_AREA_PCT
}

fn is_valid_subpane(viewport: Rect, node: &IndexedNode) -> bool {
    if node.bounds.width < MIN_SUBPANE_WIDTH_PX || node.bounds.height < MIN_SUBPANE_HEIGHT_PX {
        return false;
    }
    let width_is_subpane =
        node.bounds.width as i64 * 100 <= viewport.width as i64 * MAX_SUBPANE_WIDTH_PCT;
    let area_is_subpane = node.bounds.area() * 100 <= viewport.area() * MAX_SUBPANE_AREA_PCT;
    width_is_subpane || area_is_subpane
}

fn resolve_edit(viewport: Rect, edit: &IndexedNode, subpanes: &[IndexedNode]) -> ResolvedEdit {
    let panel = resolve_host_panel(viewport, edit, subpanes);
    let reference = panel.map_or(viewport, |(rect, _)| rect);
    let (anchor, center_y_pct, above_height_px, below_height_px) =
        classify_anchor(reference, edit.bounds);

    ResolvedEdit {
        bounds: edit.bounds,
        control_type: edit.control_type,
        panel,
        anchor,
        center_y_pct,
        above_height_px,
        below_height_px,
    }
}

/// 仅凭树层次与横向/纵向几何关系确定编辑控件所属面板，不偏向左右、面积或滚动属性。
fn resolve_host_panel(
    viewport: Rect,
    edit: &IndexedNode,
    subpanes: &[IndexedNode],
) -> Option<(Rect, PanelSource)> {
    // 优先级 1：最紧贴的可见非全幅祖先面板容器。
    let ancestor = subpanes
        .iter()
        .filter(|p| {
            p.enter < edit.enter
                && edit.exit < p.exit
                && p.bounds.height >= MIN_ANCESTOR_HEIGHT_PX
                && p.bounds.width as i64 * 100 <= viewport.width as i64 * MAX_SUBPANE_WIDTH_PCT
                && p.bounds
                    .contains_with_tolerance(edit.bounds, EDGE_TOLERANCE_PX)
        })
        .min_by_key(|p| (p.bounds.area(), std::cmp::Reverse(p.depth)));
    if let Some(p) = ancestor {
        return Some((p.bounds, PanelSource::AncestorContainer));
    }

    // 优先级 2：与编辑控件处于同一纵向列、纵向分离的兄弟子面板（适应非滚动包裹层被剪枝）。
    let same_col_candidates: Vec<&IndexedNode> = subpanes
        .iter()
        .filter(|s| {
            s.bounds.width as i64 * 100 <= viewport.width as i64 * MAX_SUBPANE_WIDTH_PCT
                && (edit.bounds.x as i64) >= (s.bounds.x as i64) - EDGE_TOLERANCE_PX as i64
                && edit.bounds.right() <= s.bounds.right() + EDGE_TOLERANCE_PX as i64
                && is_vertically_disjoint(s.bounds, edit.bounds)
        })
        .collect();
    if let Some(first_col) = same_col_candidates.first() {
        let col_x = first_col.bounds.x;
        let col_w = first_col.bounds.width;
        let consistent_column = same_col_candidates.iter().all(|s| {
            (s.bounds.x - col_x).abs() <= EDGE_TOLERANCE_PX
                && (s.bounds.width - col_w).abs() <= EDGE_TOLERANCE_PX
        });
        let no_wider_overlapping_sibling = !subpanes.iter().any(|s| {
            s.bounds.width > col_w + EDGE_TOLERANCE_PX
                && !is_horizontally_disjoint(s.bounds, edit.bounds)
                && is_vertically_disjoint(s.bounds, edit.bounds)
        });
        if consistent_column && no_wider_overlapping_sibling {
            return Some((
                Rect {
                    x: col_x,
                    y: viewport.y,
                    width: col_w,
                    height: viewport.height,
                },
                PanelSource::VerticalColumnWithSibling,
            ));
        }
    }

    // 优先级 3：高且与编辑控件横向分离的唯一侧边兄弟面板所留出的互补半平面。
    let mut complements: Vec<Rect> = Vec::new();
    for s in subpanes {
        if s.bounds.height as i64 * 100 < viewport.height as i64 * MIN_COMPLEMENT_SIBLING_HEIGHT_PCT
        {
            continue;
        }
        if s.bounds.width as i64 * 100 > viewport.width as i64 * MAX_SUBPANE_WIDTH_PCT {
            continue;
        }
        if !is_horizontally_disjoint(s.bounds, edit.bounds) {
            continue;
        }
        let complement = if s.bounds.x as i64 >= edit.bounds.right() - EDGE_TOLERANCE_PX as i64 {
            let width = s.bounds.x - viewport.x;
            Rect {
                x: viewport.x,
                y: viewport.y,
                width,
                height: viewport.height,
            }
        } else {
            let left = s.bounds.right() as i32;
            let width = (viewport.right() as i32).saturating_sub(left);
            Rect {
                x: left,
                y: viewport.y,
                width,
                height: viewport.height,
            }
        };
        if !complement.is_valid() || complement.width < MIN_COMPLEMENT_WIDTH_PX {
            continue;
        }
        if !complement.contains_with_tolerance(edit.bounds, EDGE_TOLERANCE_PX) {
            continue;
        }
        let overlaps_other_subpane = subpanes
            .iter()
            .any(|other| !std::ptr::eq(other, s) && complement.intersect_area(other.bounds) > 0);
        if !overlaps_other_subpane
            && !complements
                .iter()
                .any(|c| c.iou(complement) >= PANEL_DEDUP_IOU)
        {
            complements.push(complement);
        }
    }

    if complements.len() == 1 {
        return Some((complements[0], PanelSource::SiblingComplement));
    }

    None
}

fn classify_anchor(panel: Rect, edit: Rect) -> (EditAnchorKind, u32, i32, i32) {
    let above_height = (edit.y - panel.y).max(0);
    let below_height = ((panel.bottom() - edit.bottom()).max(0)).min(i32::MAX as i64) as i32;
    let center_y = edit.y as i64 + edit.height as i64 / 2;
    let center_y_pct = if panel.height > 0 {
        (((center_y - panel.y as i64) * 100) / panel.height as i64).clamp(0, 100)
    } else {
        50
    };

    let kind = if above_height <= TOP_ANCHOR_MAX_ABOVE_PX
        && center_y_pct <= TOP_ANCHOR_MAX_CENTER_Y_PCT
        && below_height >= TOP_ANCHOR_MIN_BELOW_PX
    {
        EditAnchorKind::TopAnchored
    } else if below_height <= BOTTOM_ANCHOR_MAX_BELOW_PX
        && center_y_pct >= BOTTOM_ANCHOR_MIN_CENTER_Y_PCT
        && above_height >= BOTTOM_ANCHOR_MIN_ABOVE_PX
    {
        EditAnchorKind::BottomAnchored
    } else {
        EditAnchorKind::UnclearPosition
    };

    (kind, center_y_pct as u32, above_height, below_height)
}

fn is_bottom_in_rect(outer: Rect, inner: Rect) -> bool {
    matches!(
        classify_anchor(outer, inner).0,
        EditAnchorKind::BottomAnchored
    )
}

fn is_horizontally_disjoint(a: Rect, b: Rect) -> bool {
    a.right() <= b.x as i64 + EDGE_TOLERANCE_PX as i64
        || b.right() <= a.x as i64 + EDGE_TOLERANCE_PX as i64
}

fn is_vertically_disjoint(a: Rect, b: Rect) -> bool {
    a.bottom() <= b.y as i64 + EDGE_TOLERANCE_PX as i64
        || b.bottom() <= a.y as i64 + EDGE_TOLERANCE_PX as i64
}

fn has_horizontally_disjoint_pair(edits: &[&ResolvedEdit]) -> bool {
    for i in 0..edits.len() {
        for j in (i + 1)..edits.len() {
            if is_horizontally_disjoint(edits[i].bounds, edits[j].bounds) {
                return true;
            }
        }
    }
    false
}

/// 折叠嵌套包裹层：严格树祖先覆盖内层至少 80% 面积且内层占外层至少 65% 时保留更紧贴的内层节点。
fn collapse_nested_wrappers(nodes: Vec<IndexedNode>) -> Vec<IndexedNode> {
    let len = nodes.len();
    if len <= 1 {
        return nodes;
    }

    let mut is_outer = vec![false; len];
    for i in 0..len {
        let outer = &nodes[i];
        let outer_area = outer.bounds.area();
        if outer_area <= 0 {
            continue;
        }
        for (j, inner) in nodes.iter().enumerate() {
            if i == j {
                continue;
            }
            if !(outer.enter < inner.enter && inner.exit < outer.exit) {
                continue;
            }
            let covers_inner =
                outer.bounds.overlap_ratio_of_inner(inner.bounds) >= WRAPPER_OVERLAP_RATIO;
            let same_scale = inner.bounds.area() * 100 >= outer_area * WRAPPER_MIN_INNER_AREA_PCT;
            if covers_inner && same_scale {
                is_outer[i] = true;
                break;
            }
        }
    }

    nodes
        .into_iter()
        .enumerate()
        .filter_map(|(idx, node)| (!is_outer[idx]).then_some(node))
        .collect()
}

const fn unknown_only(reason: UnknownReason) -> DetectionOutcome {
    DetectionOutcome::Unknown {
        reason,
        located_input_bounds: None,
    }
}
