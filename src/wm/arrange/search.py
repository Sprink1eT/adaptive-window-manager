"""多窗口自动排布确定性切分树求解器（对应方案 §9）。

核心流程：
1. **障碍物扣除**：合并 ``request.obstacles`` 与 ``pinned=True`` 窗口矩形，
   调用 ``geom.largest_free_rect`` 取得最大可用空闲矩形。
2. **松弛阶梯（0 -> 1 -> 2 -> 3 级）**：
   - 0 级：严格档位与协调长宽比软下限；
   - 1 级：放宽软门槛（解锁浏览器 compact 档、``ASPECT`` 改自由高度、终端 40 行退至 30 行），
     绝不放宽多栏不塌缩宽度与终端 120 列硬最小档；
   - 2 级：将低权重非主角窗口合并进“叠放格”（共享矩形，``stacked=True``）；
   - 3 级：将放不下的最低权重窗口留在原位不排布（``unplaced=True``）。
3. **Stockmeyer 形状曲线 + 交替多叉规范切分树**：
   - ``n <= 5``：按子集位掩码自底向上完整枚举规范切分树（消除同向结合律冗余并即时剪枝不可行子树）；
   - ``6 <= n <= 8``：按窗口权重降序逐个插入，执行宽度为 64 的确定性束搜索（Beam Search）；
   - ``n > 8``：超出 8 个的低权重窗口预先并入第 8 槽位的叠放格。
4. **自顶向下三阶段倒水分配与吸附**：
   主角优先涨至偏好档 -> 其余窗口按权重涨至偏好档 -> 按权重涨至饱和上限，
   宽度按 8px 对齐，高度优先吸附工作区高度的 1/2、2/3、1/3（±3%），紧凑策略整体居中。

本模块严格保持纯 Python，不依赖任何 Windows API 或 PySide6，且完全不使用随机数（M9 确定性 100%）。
"""

from __future__ import annotations

from wm.arrange._search_relaxation import (
    _attempt_up_to_level2,
    _centered_stacked_candidate,
)
from wm.arrange._search_relaxation import _stack_cascade_rect as _stack_cascade_rect
from wm.arrange._search_scoring import (
    _ROLE_SORT_ORDER,
    _build_explanation,
    _select_tier_index,
)
from wm.arrange._search_slots import STACK_OFFSET_MAX_PX as STACK_OFFSET_MAX_PX
from wm.arrange._search_slots import STACK_OFFSET_MIN_PX as STACK_OFFSET_MIN_PX
from wm.arrange._search_slots import ParetoCurve as ParetoCurve
from wm.arrange._search_slots import TreeNode as TreeNode
from wm.arrange._search_slots import _build_single_slot
from wm.arrange._search_slots import optimal_window_size as optimal_window_size
from wm.arrange._search_slots import select_default_layout_mode as select_default_layout_mode
from wm.arrange._search_slots import stack_offset_px as stack_offset_px
from wm.arrange.cost import evaluate_candidate
from wm.arrange.geom import inset_rect, largest_free_rect
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWindowInput,
    LayoutCandidate,
    LayoutMode,
    SlackStrategy,
    WindowPlacement,
)


def solve(request: ArrangeRequest) -> ArrangePlan:
    """根据排布请求求解多样化、确定性的候选布局方案。

    Args:
        request: 包含工作区、待排布窗口、包络、障碍物与权重的纯数据请求。

    Returns:
        按总代价升序排列且结构签名互异的 ``ArrangePlan``。
    """
    summary = (
        f"windows={len(request.windows)}, obstacles={len(request.obstacles)}, "
        f"strategy={request.slack_strategy.value}"
    )
    if not request.windows or request.max_candidates <= 0:
        return ArrangePlan(candidates=(), request_summary=summary)

    eff_margin = max(0, request.margin)
    eff_gap = max(0, request.gap)

    pinned_inputs = [w for w in request.windows if w.pinned]
    movable_raw = [w for w in request.windows if not w.pinned]

    all_obstacles = (*request.obstacles, *(w.current_rect for w in pinned_inputs))
    if all_obstacles:
        usable_rect = largest_free_rect(request.work_area, all_obstacles, margin=eff_margin)
    else:
        usable_rect = inset_rect(request.work_area, eff_margin)

    # 所有窗口均被锁定时直接返回原位方案
    if not movable_raw:
        placements = tuple(
            WindowPlacement(
                hwnd=w.hwnd,
                app_id=w.app_id,
                rect=w.current_rect,
                role=w.role,
                tier_index=_select_tier_index(w.envelope, w.current_rect.width),
                stacked=False,
                unplaced=False,
                reason="已锁定原位",
            )
            for w in request.windows
        )
        total_cost, breakdown = evaluate_candidate(placements, request, effective_area=usable_rect)
        cand = LayoutCandidate(
            placements=placements,
            total_cost=total_cost,
            cost_breakdown=breakdown,
            relaxation_level=0,
            structure_signature="pinned",
            explanation="所有窗口均已锁定位置，保持原位（松弛 0 级）。",
        )
        return ArrangePlan(candidates=(cand,), request_summary=summary)

    # 按权重降序、角色优先级、app_id 字典序、hwnd 确定性排序
    ordered_movable = sorted(
        movable_raw,
        key=lambda w: (-w.weight, _ROLE_SORT_ORDER.get(w.role, 9), w.app_id, w.hwnd),
    )

    stacked_cand: LayoutCandidate | None = None
    if (
        request.layout_mode is not LayoutMode.TILED
        and request.slack_strategy is not SlackStrategy.FILL
        and len(ordered_movable) >= 2
        and usable_rect.width > 0
        and usable_rect.height > 0
    ):
        stacked_cand = _centered_stacked_candidate(
            ordered_movable,
            pinned_inputs,
            (),
            request,
            usable_rect,
        )

    # 先尝试 0 -> 1 -> 2 级松弛（全员放置）
    if usable_rect.width > 0 and usable_rect.height > 0:
        candidates = _attempt_up_to_level2(
            ordered_movable,
            pinned_inputs,
            (),
            request,
            usable_rect,
            all_obstacles,
            eff_gap,
        )
        if stacked_cand is not None:
            max_k = max(1, request.max_candidates)
            if request.layout_mode is LayoutMode.STACKED:
                merged = [stacked_cand, *candidates][:max_k]
                return ArrangePlan(candidates=tuple(merged), request_summary=summary)
            # LayoutMode.AUTO：若 previous_rects 已处于平铺会话，增量候选凭低 stability 代价排第 1；
            # 否则按含 overlap 权重的总代价统一排序，并在 max_k >= 2 时保留两种模式供切换学习。
            combined = sorted(
                [stacked_cand, *candidates],
                key=lambda c: (round(c.total_cost, 12), c.structure_signature),
            )
            top = combined[:max_k]
            if max_k >= 2 and candidates and stacked_cand not in top:
                top = sorted(
                    [*top[: max_k - 1], stacked_cand],
                    key=lambda c: (round(c.total_cost, 12), c.structure_signature),
                )
            return ArrangePlan(candidates=tuple(top), request_summary=summary)
        if candidates:
            return ArrangePlan(candidates=tuple(candidates), request_summary=summary)

    # 第 3 级松弛：先剥离单独放进可用区都超限的窗口，再从最低权重起逐个标记为 unplaced
    individually_fit: list[ArrangeWindowInput] = []
    individually_unfit: list[ArrangeWindowInput] = []
    for w in ordered_movable:
        probe = _build_single_slot(w, usable_rect, soft_relax=True)
        if probe.curve:
            individually_fit.append(w)
        else:
            individually_unfit.append(w)

    if individually_fit and usable_rect.width > 0 and usable_rect.height > 0:
        start_drop = 0 if individually_unfit else 1
        for drop_k in range(start_drop, len(individually_fit)):
            kept = individually_fit[: len(individually_fit) - drop_k]
            dropped = [*individually_fit[len(individually_fit) - drop_k :], *individually_unfit]
            cands_l3 = _attempt_up_to_level2(
                kept,
                pinned_inputs,
                dropped,
                request,
                usable_rect,
                all_obstacles,
                eff_gap,
                force_min_level=3,
            )
            if cands_l3:
                return ArrangePlan(candidates=tuple(cands_l3), request_summary=summary)

    # 极端兜底：可用区连单个窗口都放不下时，所有可移动窗口均保持原位标记为 unplaced=True
    by_hwnd: dict[int, WindowPlacement] = {}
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
    for u_inp in ordered_movable:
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
    fallback_placements = tuple(by_hwnd[w.hwnd] for w in request.windows)
    total_cost, breakdown = evaluate_candidate(
        fallback_placements, request, effective_area=usable_rect
    )
    fallback_cand = LayoutCandidate(
        placements=fallback_placements,
        total_cost=total_cost,
        cost_breakdown=breakdown,
        relaxation_level=3,
        structure_signature="unplaced",
        explanation=_build_explanation(None, (), fallback_placements, usable_rect, 3, ()),
    )
    return ArrangePlan(candidates=(fallback_cand,), request_summary=summary)
