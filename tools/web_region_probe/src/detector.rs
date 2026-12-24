//! 纯非文本结构识别器：只基于树层次、控件类型、几何边界与纵向滚动能力判断唯一候选子面板。
//! 本模块不接收真值、不接收任何文本或字符串，也不对左右方位做任何假设。

use std::collections::BTreeMap;

use crate::model::{
    CandidateSignals, DetectionOutcome, Rect, SnapshotStatus, StructuralNode, TreeSnapshot,
    TreeStats, UnknownReason, WalkerView, UIA_CONTROL_DOCUMENT,
};

/// 视口边缘容差（像素），吸收高 DPI 取整与 1px 容器边框误差。
const VIEWPORT_EDGE_TOLERANCE_PX: i32 = 8;
/// 子面板最小宽高阈值，过滤滚动条、小按钮等非主区域控件。
const MIN_SUBPANE_DIMENSION_PX: i32 = 80;
/// 纵向可见比例上限：接近 100% 说明并无实质可滚动溢出内容。
const MAX_VERTICAL_VIEW_SIZE_PCT: f64 = 99.0;
/// 全视口判定阈值：宽度不超过 92% 或面积不超过 88% 才视为“子面板”，避免把根文档自身误当子区域。
const MAX_SUBPANE_WIDTH_PCT: i64 = 92;
const MAX_SUBPANE_AREA_PCT: i64 = 88;
/// 嵌套包裹层折叠阈值：若内层候选落在祖先候选内部且面积占比足够接近，则折叠外层包裹节点。
const WRAPPER_OVERLAP_RATIO: f64 = 0.80;
const WRAPPER_MIN_INNER_AREA_PCT: i64 = 65;

/// 识别期间的内部候选记录，携带树上入栈/出栈区间以实现与兄弟顺序无关的祖先判定。
struct RawCandidate {
    enter: usize,
    exit: usize,
    bounds: Rect,
    signals: CandidateSignals,
}

/// 统计严格位于 `Document (50030)` 节点内部的后代节点数量（不含 `Document` 自身及宿主外壳节点）。
pub fn count_document_descendants(root: &StructuralNode) -> usize {
    count_in_document(root, false, false)
}

/// 统计严格位于 `Document (50030)` 节点内部且具备纵向滚动能力的节点数量。
pub fn count_document_scrollable_nodes(root: &StructuralNode) -> usize {
    count_in_document(root, false, true)
}

fn count_in_document(node: &StructuralNode, inside_doc: bool, scrollable_only: bool) -> usize {
    let self_count = if inside_doc && (!scrollable_only || node.vertically_scrollable) {
        1
    } else {
        0
    };
    let child_inside = inside_doc || node.control_type == UIA_CONTROL_DOCUMENT;
    self_count
        + node
            .children
            .iter()
            .map(|c| count_in_document(c, child_inside, scrollable_only))
            .sum::<usize>()
}

/// 在 `ControlViewWalker` 与可选 `RawViewWalker` 快照之间选择用于检测的匿名树：
/// - 任何一方归属校验失败都立即保留 `OwnershipUnverified`，绝不掩盖越界节点。
/// - 若 `Control` 视图在 `Document` 下已有后代且存在可滚动节点，优先保持 `Control`。
/// - 否则若 `Raw` 视图有效且在 `Document` 下暴露了更多后代或可滚动节点，切换到 `RawFallback`。
pub fn select_walker_snapshot(
    control: TreeSnapshot,
    raw: Option<TreeSnapshot>,
) -> (TreeSnapshot, WalkerView, usize, usize) {
    let ctrl_doc_desc = control.root.as_ref().map_or(0, count_document_descendants);
    let ctrl_doc_scroll = control
        .root
        .as_ref()
        .map_or(0, count_document_scrollable_nodes);

    if control.status == SnapshotStatus::OwnershipUnverified {
        return (control, WalkerView::Control, ctrl_doc_desc, 0);
    }

    let Some(raw_snap) = raw else {
        return (control, WalkerView::Control, ctrl_doc_desc, 0);
    };

    if raw_snap.status == SnapshotStatus::OwnershipUnverified {
        return (raw_snap, WalkerView::RawFallback, ctrl_doc_desc, 0);
    }

    let raw_doc_desc = raw_snap.root.as_ref().map_or(0, count_document_descendants);
    let raw_doc_scroll = raw_snap
        .root
        .as_ref()
        .map_or(0, count_document_scrollable_nodes);

    let ctrl_has_doc_scroll = ctrl_doc_desc > 0 && ctrl_doc_scroll > 0;
    let raw_is_usable = matches!(
        raw_snap.status,
        SnapshotStatus::Ok | SnapshotStatus::Truncated
    );
    let raw_adds_doc_info = raw_doc_desc > ctrl_doc_desc || raw_doc_scroll > ctrl_doc_scroll;

    if !ctrl_has_doc_scroll && raw_is_usable && raw_adds_doc_info {
        (
            raw_snap,
            WalkerView::RawFallback,
            ctrl_doc_desc,
            raw_doc_desc,
        )
    } else {
        (control, WalkerView::Control, ctrl_doc_desc, raw_doc_desc)
    }
}

/// 组合 `Control` 与可选 `Raw` 视图快照执行检测，并补齐视图来源与文档子树计数。
pub fn detect_from_walker_pair(
    control: TreeSnapshot,
    raw: Option<TreeSnapshot>,
) -> (DetectionOutcome, TreeStats, SnapshotStatus) {
    let (chosen, walker_view, ctrl_doc_desc, raw_doc_desc) = select_walker_snapshot(control, raw);
    let chosen_status = chosen.status;
    let (outcome, mut stats) = detect_from_snapshot(&chosen);
    stats.walker_view = walker_view;
    stats.control_view_document_descendants = ctrl_doc_desc;
    stats.raw_view_document_descendants = raw_doc_desc;
    (outcome, stats, chosen_status)
}

/// 根据快照状态与结构树执行检测。归属未验证、超时、空树或宿主不可用时一律直接返回未知。
pub fn detect_from_snapshot(snapshot: &TreeSnapshot) -> (DetectionOutcome, TreeStats) {
    match snapshot.status {
        SnapshotStatus::OwnershipUnverified => (
            DetectionOutcome::Unknown(UnknownReason::OwnershipUnverified),
            TreeStats::default(),
        ),
        SnapshotStatus::QueryTimeout => (
            DetectionOutcome::Unknown(UnknownReason::QueryTimeout),
            TreeStats::default(),
        ),
        SnapshotStatus::HostUnavailable => (
            DetectionOutcome::Unknown(UnknownReason::HostUnavailable),
            TreeStats::default(),
        ),
        SnapshotStatus::EmptyTree => (
            DetectionOutcome::Unknown(UnknownReason::EmptyTree),
            TreeStats::default(),
        ),
        SnapshotStatus::Ok | SnapshotStatus::Truncated => match &snapshot.root {
            Some(root) => {
                let (outcome, mut stats) = detect_primary_scrollable_pane(snapshot.viewport, root);
                if snapshot.status == SnapshotStatus::Truncated {
                    stats.truncated = true;
                }
                (outcome, stats)
            }
            None => (
                DetectionOutcome::Unknown(UnknownReason::EmptyTree),
                TreeStats::default(),
            ),
        },
    }
}

/// 在给定固定外框视口内，从纯非文本结构树中寻找唯一纵向可滚动子面板。
pub fn detect_primary_scrollable_pane(
    viewport: Rect,
    root: &StructuralNode,
) -> (DetectionOutcome, TreeStats) {
    if !viewport.is_valid() {
        return (
            DetectionOutcome::Unknown(UnknownReason::InvalidViewport),
            TreeStats::default(),
        );
    }

    let mut stats = TreeStats::default();
    let mut histogram: BTreeMap<i32, usize> = BTreeMap::new();
    let mut raw_candidates: Vec<RawCandidate> = Vec::new();
    let mut clock = 0usize;

    visit_node(
        viewport,
        root,
        0,
        &mut clock,
        &mut stats,
        &mut histogram,
        &mut raw_candidates,
    );

    stats.control_type_histogram = histogram.into_iter().collect();
    stats.document_descendants = count_document_descendants(root);
    stats.control_view_document_descendants = stats.document_descendants;

    if stats.total_nodes == 0 {
        return (DetectionOutcome::Unknown(UnknownReason::EmptyTree), stats);
    }

    let collapsed = collapse_nested_wrappers(raw_candidates);
    stats.scrollable_subpanes = collapsed.len();

    let outcome = match collapsed.len() {
        0 => DetectionOutcome::Unknown(UnknownReason::NoScrollablePane),
        1 => {
            let only = collapsed
                .into_iter()
                .next()
                .expect("checked length equals 1");
            DetectionOutcome::Candidate {
                bounds: only.bounds,
                signals: only.signals,
            }
        }
        count => DetectionOutcome::Unknown(UnknownReason::AmbiguousCandidates { count }),
    };

    (outcome, stats)
}

fn visit_node(
    viewport: Rect,
    node: &StructuralNode,
    depth: usize,
    clock: &mut usize,
    stats: &mut TreeStats,
    histogram: &mut BTreeMap<i32, usize>,
    candidates: &mut Vec<RawCandidate>,
) {
    let enter = *clock;
    *clock += 1;

    stats.total_nodes += 1;
    if depth > stats.max_depth {
        stats.max_depth = depth;
    }
    *histogram.entry(node.control_type).or_insert(0) += 1;

    if !node.is_offscreen && node.bounds.is_valid() {
        stats.visible_nodes += 1;
    }
    if node.vertically_scrollable {
        stats.scrollable_nodes += 1;
    }

    // 即使当前祖先（例如含标题栏的宿主窗口）外框略超出客户区视口，也必须继续遍历其子树。
    for child in &node.children {
        visit_node(
            viewport,
            child,
            depth + 1,
            clock,
            stats,
            histogram,
            candidates,
        );
    }

    let exit = *clock;
    *clock += 1;

    if let Some((clipped_bounds, signals)) = evaluate_subpane_candidate(viewport, node) {
        candidates.push(RawCandidate {
            enter,
            exit,
            bounds: clipped_bounds,
            signals,
        });
    }
}

/// 判断单个节点是否满足“视口内非全幅的纵向可滚动子面板”条件。
fn evaluate_subpane_candidate(
    viewport: Rect,
    node: &StructuralNode,
) -> Option<(Rect, CandidateSignals)> {
    if node.is_offscreen || !node.bounds.is_valid() || !node.vertically_scrollable {
        return None;
    }

    if let Some(view_size) = node.vertical_view_size {
        if !view_size.is_finite() || view_size >= MAX_VERTICAL_VIEW_SIZE_PCT {
            return None;
        }
    }

    if !viewport.contains_with_tolerance(node.bounds, VIEWPORT_EDGE_TOLERANCE_PX) {
        return None;
    }

    let clipped = viewport.intersection(node.bounds)?;
    if clipped.width < MIN_SUBPANE_DIMENSION_PX || clipped.height < MIN_SUBPANE_DIMENSION_PX {
        return None;
    }

    let width_is_subpane =
        clipped.width as i64 * 100 <= viewport.width as i64 * MAX_SUBPANE_WIDTH_PCT;
    let area_is_subpane = clipped.area() * 100 <= viewport.area() * MAX_SUBPANE_AREA_PCT;
    if !width_is_subpane && !area_is_subpane {
        return None;
    }

    let (visible_child_count, stacked_child_rows) = summarize_child_stack(node, clipped);
    let width_ratio_pct =
        ((clipped.width as i64 * 100) / viewport.width as i64).clamp(0, 100) as u32;

    Some((
        clipped,
        CandidateSignals {
            control_type: node.control_type,
            vertically_scrollable: node.vertically_scrollable,
            vertical_view_size: node.vertical_view_size,
            visible_child_count,
            stacked_child_rows,
            width_ratio_pct,
        },
    ))
}

/// 统计候选面板内部的可见子节点数量与纵向堆叠行数，作为纯几何辅助信号（不作为硬性排他门槛，
/// 以便在浏览器省略空子块时仍如实记录信号并在上层审阅）。
fn summarize_child_stack(node: &StructuralNode, container_bounds: Rect) -> (usize, usize) {
    let mut current = node;
    let mut guard = 0usize;
    while current.children.len() == 1 && guard < 4 {
        let only = &current.children[0];
        if only.children.is_empty() {
            break;
        }
        current = only;
        guard += 1;
    }

    let mut visible_ys: Vec<i32> = Vec::new();
    for child in &current.children {
        if !child.is_offscreen
            && child.bounds.is_valid()
            && container_bounds.intersect_area(child.bounds) > 0
        {
            visible_ys.push(child.bounds.y);
        }
    }

    let visible_count = visible_ys.len();
    visible_ys.sort_unstable();
    let mut stacked_rows = 0usize;
    let mut last_y: Option<i32> = None;
    for y in visible_ys {
        if last_y.is_none_or(|prev| y - prev >= 8) {
            stacked_rows += 1;
            last_y = Some(y);
        }
    }

    (visible_count, stacked_rows)
}

/// 折叠嵌套包裹节点：若候选 A 是候选 B 的严格树祖先、覆盖 B 至少 80% 面积，且 B 占 A 面积至少 65%，
/// 说明 A 只是 B 的紧贴外包层，保留更紧凑的 B，避免单个面板被双重计数为“歧义”；
/// 空间分离的兄弟面板彼此无祖先关系，将全部保留并在上层触发 `AmbiguousCandidates`。
fn collapse_nested_wrappers(candidates: Vec<RawCandidate>) -> Vec<RawCandidate> {
    let len = candidates.len();
    if len <= 1 {
        return candidates;
    }

    let mut is_outer_wrapper = vec![false; len];
    for i in 0..len {
        let outer = &candidates[i];
        let outer_area = outer.bounds.area();
        if outer_area <= 0 {
            continue;
        }
        for (j, inner) in candidates.iter().enumerate() {
            if i == j {
                continue;
            }
            let is_strict_ancestor = outer.enter < inner.enter && inner.exit < outer.exit;
            if !is_strict_ancestor {
                continue;
            }
            let inner_area = inner.bounds.area();
            let covers_inner =
                outer.bounds.overlap_ratio_of_inner(inner.bounds) >= WRAPPER_OVERLAP_RATIO;
            let same_scale_pane = inner_area * 100 >= outer_area * WRAPPER_MIN_INNER_AREA_PCT;
            if covers_inner && same_scale_pane {
                is_outer_wrapper[i] = true;
                break;
            }
        }
    }

    candidates
        .into_iter()
        .enumerate()
        .filter_map(|(idx, cand)| (!is_outer_wrapper[idx]).then_some(cand))
        .collect()
}
