"""按槽位评估切分树，筛选和排序可行的排布候选。"""

from __future__ import annotations

import math
from collections.abc import Sequence

from wm.arrange._search_allocate import (
    _allocate_rects_tuples,
    _gather_node_stats,
    _NodeStats,
)
from wm.arrange._search_scoring import (
    _app_order_key_memo,
    _build_explanation,
    _fast_score_tuples,
    _has_hard_violation,
    _role_order_key,
    _select_tier_index,
    _structure_signature_memo,
)
from wm.arrange._search_slots import (
    TreeNode,
    _SlotSpec,
)
from wm.arrange._search_trees import (
    _beam_search_trees,
    _enumerate_exhaustive_trees,
)
from wm.arrange.cost import (
    evaluate_candidate,
    preferred_tier_index,
)
from wm.types import (
    ArrangeRequest,
    ArrangeWindowInput,
    LayoutCandidate,
    Rect,
    SlackStrategy,
    WindowPlacement,
    WindowRole,
)

_QUICK_FILTER_THRESHOLD = 120
_FAST_FILTER_THRESHOLD = 24
_EXACT_RESCORE_LIMIT = 24


def _solve_for_slots(
    slots: Sequence[_SlotSpec],
    pinned_inputs: Sequence[ArrangeWindowInput],
    unplaced_inputs: Sequence[ArrangeWindowInput],
    request: ArrangeRequest,
    usable_rect: Rect,
    all_obstacles: Sequence[Rect],
    relaxation_level: int,
    eff_gap: int,
) -> list[LayoutCandidate]:
    """在固定槽位集合与松弛等级下求取结构互异的最优候选列表。"""
    bw, bh = usable_rect.width, usable_rect.height
    if bw <= 0 or bh <= 0 or not slots:
        return []

    n = len(slots)
    if n <= 5:
        feasible, curve_map = _enumerate_exhaustive_trees(slots, bw, bh, eff_gap)
    else:
        feasible, curve_map = _beam_search_trees(slots, request, usable_rect, eff_gap)

    if not feasible:
        return []

    fill_mode = request.slack_strategy is SlackStrategy.FILL
    stats_map: dict[TreeNode, _NodeStats] = {}
    for i in range(n):
        _gather_node_stats(i, slots, bw, bh, eff_gap, fill_mode, stats_map)
    for tree, _ in feasible:
        if isinstance(tree, tuple):
            for child in tree[1]:
                _gather_node_stats(child, slots, bw, bh, eff_gap, fill_mode, stats_map)

    # 展开每个可行树的根帕累托点（通常每棵树仅 1–2 个点）
    tree_points: list[tuple[TreeNode, tuple[int, int]]] = []
    for tree, curve in feasible:
        for pt in curve:
            tree_points.append((tree, pt))

    work_cx = request.work_area.x + request.work_area.width * 0.5
    half_work_w = max(1.0, request.work_area.width * 0.5)
    diag = max(1.0, math.hypot(request.work_area.width, request.work_area.height))

    sig_memo: dict[TreeNode, str] = {}
    app_memo: dict[TreeNode, tuple[str, ...]] = {}

    # 若可行树极多（如 5 个小窗口全枚举达上万棵），先用纯数值启发式削减到前 320 棵再算签名与倒水
    if len(tree_points) > _QUICK_FILTER_THRESHOLD:
        q_raw: list[tuple[float, TreeNode, tuple[int, int]]] = []
        for tree, pt in tree_points:
            if isinstance(tree, int):
                st_root = stats_map[tree]
                sat_w_r, sat_h_r = st_root.sat_w, st_root.sat_h
            else:
                op_r, ch_r = tree
                m_r = len(ch_r)
                if op_r == "LR":
                    sat_w_r = min(bw, sum(stats_map[c].sat_w for c in ch_r) + eff_gap * (m_r - 1))
                    sat_h_r = min(bh, max(stats_map[c].sat_h for c in ch_r))
                else:
                    sat_w_r = min(bw, max(stats_map[c].sat_w for c in ch_r))
                    sat_h_r = min(bh, sum(stats_map[c].sat_h for c in ch_r) + eff_gap * (m_r - 1))
            min_w_r, min_h_r = pt
            cov_w = sat_w_r / float(max(1, bw))
            cov_h = sat_h_r / float(max(1, bh))
            slack_m = ((bw - min_w_r) / float(max(1, bw))) + ((bh - min_h_r) / float(max(1, bh)))
            depth_p = 0.0
            role_p = 0.0
            if isinstance(tree, tuple):
                for c in tree[1]:
                    if isinstance(c, tuple):
                        for gc in c[1]:
                            if isinstance(gc, tuple):
                                depth_p += 0.15
                if tree[0] == "LR" and len(tree[1]) >= 3:
                    for mc in tree[1][1:-1]:
                        if isinstance(mc, int) and slots[mc].role is WindowRole.AMBIENT:
                            role_p += 0.25
            qh = -(0.6 * cov_w + 0.4 * cov_h + 0.25 * slack_m) + depth_p + role_p
            q_raw.append((round(qh, 9), tree, pt))
        if len(q_raw) > 320:
            q_scores = sorted(it[0] for it in q_raw)
            q_cut = q_scores[319]
            q_raw = [it for it in q_raw if it[0] <= q_cut + 1e-12]

        q_by_sig: dict[str, list[tuple[float, tuple[str, ...], TreeNode, tuple[int, int]]]] = {}
        for qh, tree, pt in q_raw:
            sig = _structure_signature_memo(tree, slots, sig_memo)
            app_k = _app_order_key_memo(tree, slots, app_memo)
            q_by_sig.setdefault(sig, []).append((qh, app_k, tree, pt))
        reduced_pts: list[tuple[TreeNode, tuple[int, int]]] = []
        scored_sigs: list[
            tuple[float, str, list[tuple[float, tuple[str, ...], TreeNode, tuple[int, int]]]]
        ] = []
        for sig, q_items in q_by_sig.items():
            q_items.sort(key=lambda it: (it[0], it[1]))
            scored_sigs.append((q_items[0][0], sig, q_items))
        scored_sigs.sort(key=lambda it: (it[0], it[1]))
        for _, _, q_items in scored_sigs[:40]:
            for _, _, tree, pt in q_items[:2]:
                reduced_pts.append((tree, pt))
        tree_points = reduced_pts

    # 仅为通过初筛的少量根节点补齐根级聚合统计
    for tree, _ in tree_points:
        _gather_node_stats(tree, slots, bw, bh, eff_gap, fill_mode, stats_map)

    rescore_cap = max(_EXACT_RESCORE_LIMIT, request.max_candidates * 6)
    allocated_pool: list[
        tuple[TreeNode, list[tuple[int, int, int, int]], str, tuple[str, ...]]
    ] = []
    if len(tree_points) > _FAST_FILTER_THRESHOLD:
        by_sig: dict[
            str,
            list[tuple[float, tuple[str, ...], TreeNode, list[tuple[int, int, int, int]]]],
        ] = {}
        for tree, pt in tree_points:
            rect_tuples = _allocate_rects_tuples(
                tree,
                pt,
                slots,
                curve_map,
                stats_map,
                usable_rect,
                request.work_area.height,
                eff_gap,
                request.slack_strategy,
            )
            f_cost = _fast_score_tuples(
                rect_tuples, slots, request, usable_rect, work_cx, half_work_w, diag
            )
            sig = _structure_signature_memo(tree, slots, sig_memo)
            app_key = _app_order_key_memo(tree, slots, app_memo)
            bucket = by_sig.setdefault(sig, [])
            bucket.append((round(f_cost, 9), app_key, tree, rect_tuples))

        shortlisted: list[
            tuple[float, str, tuple[str, ...], TreeNode, list[tuple[int, int, int, int]]]
        ] = []
        for sig, items in by_sig.items():
            items.sort(key=lambda it: (it[0], it[1]))
            for f_cost, app_key, tree, rect_tuples in items[:2]:
                shortlisted.append((f_cost, sig, app_key, tree, rect_tuples))
        shortlisted.sort(key=lambda it: (it[0], it[1], it[2]))
        for _, sig, app_key, tree, rect_tuples in shortlisted[:rescore_cap]:
            allocated_pool.append((tree, rect_tuples, sig, app_key))
    else:
        for tree, pt in tree_points:
            rect_tuples = _allocate_rects_tuples(
                tree,
                pt,
                slots,
                curve_map,
                stats_map,
                usable_rect,
                request.work_area.height,
                eff_gap,
                request.slack_strategy,
            )
            sig = _structure_signature_memo(tree, slots, sig_memo)
            app_key = _app_order_key_memo(tree, slots, app_memo)
            allocated_pool.append((tree, rect_tuples, sig, app_key))

    win_map = {w.hwnd: w for w in request.windows}
    slot_min_map: dict[int, tuple[int, int]] = {}
    for s in slots:
        for m in s.members:
            slot_min_map[m.hwnd] = (s.hard_min_w, s.hard_min_h)

    stack_groups = tuple(tuple(m.hwnd for m in s.members) for s in slots if s.is_stack)

    best_by_sig: dict[
        str, tuple[tuple[float, tuple[int, ...], tuple[str, ...], str], LayoutCandidate]
    ] = {}

    for tree, rect_tuples, sig, app_key in allocated_pool:
        by_hwnd: dict[int, WindowPlacement] = {}
        for idx, s in enumerate(slots):
            rx, ry, rw, rh = rect_tuples[idx]
            r = Rect(x=rx, y=ry, width=rw, height=rh)
            for m in s.members:
                t_idx = _select_tier_index(m.envelope, rw)
                pref_idx = preferred_tier_index(m.envelope, m.role)
                if s.is_stack:
                    reason = "空间不足，并入叠放格共享区域"
                elif relaxation_level == 1 and s.soft_relaxed:
                    reason = "放宽软门槛适配工作区"
                elif t_idx >= pref_idx:
                    reason = "满足偏好档"
                else:
                    reason = "采用次优档位"
                by_hwnd[m.hwnd] = WindowPlacement(
                    hwnd=m.hwnd,
                    app_id=m.app_id,
                    rect=r,
                    role=m.role,
                    tier_index=t_idx,
                    stacked=s.is_stack,
                    unplaced=False,
                    reason=reason,
                )

        for p_inp in pinned_inputs:
            by_hwnd[p_inp.hwnd] = WindowPlacement(
                hwnd=p_inp.hwnd,
                app_id=p_inp.app_id,
                rect=p_inp.current_rect,
                role=p_inp.role,
                tier_index=_select_tier_index(p_inp.envelope, p_inp.current_rect.width),
                stacked=False,
                unplaced=False,
                reason="已锁定原位",
            )

        for u_inp in unplaced_inputs:
            by_hwnd[u_inp.hwnd] = WindowPlacement(
                hwnd=u_inp.hwnd,
                app_id=u_inp.app_id,
                rect=u_inp.current_rect,
                role=u_inp.role,
                tier_index=-1,
                stacked=False,
                unplaced=True,
                reason="空间不足，保持原位不参与排布",
            )

        ordered_placements = tuple(by_hwnd[w.hwnd] for w in request.windows)
        if _has_hard_violation(
            ordered_placements,
            win_map,
            slot_min_map,
            request.work_area,
            request.obstacles,
            stack_groups,
        ):
            continue

        total_cost, breakdown = evaluate_candidate(
            ordered_placements,
            request,
            effective_area=usable_rect,
        )
        explanation = _build_explanation(
            tree,
            slots,
            ordered_placements,
            usable_rect,
            relaxation_level,
            stack_groups,
        )
        cand = LayoutCandidate(
            placements=ordered_placements,
            total_cost=total_cost,
            cost_breakdown=breakdown,
            relaxation_level=relaxation_level,
            structure_signature=sig,
            explanation=explanation,
            stack_groups=stack_groups,
        )
        role_k = _role_order_key(tree, slots)
        sort_key = (round(total_cost, 12), role_k, app_key, sig)
        prev = best_by_sig.get(sig)
        if prev is None or sort_key < prev[0]:
            best_by_sig[sig] = (sort_key, cand)

    ranked = sorted(
        best_by_sig.values(),
        key=lambda item: (item[0][0], item[0][1], item[0][3], item[0][2]),
    )
    return [cand for _, cand in ranked[: max(1, request.max_candidates)]]
