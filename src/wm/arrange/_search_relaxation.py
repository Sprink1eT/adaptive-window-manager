"""排布求解的松弛阶梯、增量候选和居中叠放。"""

from __future__ import annotations

from collections.abc import Sequence

from wm.arrange._search_candidates import _solve_for_slots
from wm.arrange._search_scoring import (
    _has_hard_violation,
    _select_tier_index,
)
from wm.arrange._search_slots import (
    ParetoCurve,
    _build_single_slot,
    _build_stack_slot,
    _SlotSpec,
    optimal_window_size,
    stack_offset_px,
)
from wm.arrange.cost import evaluate_candidate
from wm.arrange.geom import rect_contains, rects_overlap
from wm.types import (
    ArrangeRequest,
    ArrangeWindowInput,
    LayoutCandidate,
    Rect,
    WindowPlacement,
    WindowRole,
)


def _build_slots_with_stacking(
    ordered_movable: Sequence[ArrangeWindowInput],
    target_slot_count: int,
    usable_rect: Rect,
    soft_relax: bool,
) -> list[_SlotSpec]:
    """将可移动窗口压缩为 ``target_slot_count`` 个槽位（末尾低权重合并为叠放格）。"""
    m = len(ordered_movable)
    if target_slot_count >= m:
        return [_build_single_slot(w, usable_rect, soft_relax=soft_relax) for w in ordered_movable]

    # 合并数量 = m - target_slot_count + 1 个窗口共享最后 1 个叠放格
    # 优先仅合并非主角窗口；仅当槽位数压到极致（非主角数量不足以凑够合并数）时才允许从末尾合并
    merge_count = m - target_slot_count + 1
    non_primaries = [w for w in ordered_movable if w.role is not WindowRole.PRIMARY]
    if len(non_primaries) >= merge_count:
        stacked_set = {w.hwnd for w in non_primaries[-merge_count:]}
    elif target_slot_count >= 1:
        stacked_set = {w.hwnd for w in ordered_movable[-merge_count:]}
    else:
        return []
    stacked_members = [w for w in ordered_movable if w.hwnd in stacked_set]
    individual_members = [w for w in ordered_movable if w.hwnd not in stacked_set]

    slots = [_build_single_slot(w, usable_rect, soft_relax=soft_relax) for w in individual_members]
    slots.append(_build_stack_slot(stacked_members, usable_rect, soft_relax=soft_relax))
    return slots


def _incremental_candidate(
    movable: Sequence[ArrangeWindowInput],
    pinned_inputs: Sequence[ArrangeWindowInput],
    unplaced_inputs: Sequence[ArrangeWindowInput],
    request: ArrangeRequest,
    usable_rect: Rect,
    eff_gap: int,
) -> LayoutCandidate | None:
    """构造"保持上次排布、新来的窗口只占空闲区"的增量候选（原则 4：稳定优先）。

    为什么需要它：切分树求解会把整列的剩余空间重新分配（拉高到比例目标），
    产出的矩形永远不会恰好等于上次结果，于是增删一个背景窗口就会牵动全部窗口。
    这里直接沿用 ``previous_rects`` 中仍然合法的矩形，只为没有历史记录的新窗口
    在空闲区里找位置；任何一步不合法就返回 ``None``，由完整求解兜底。
    """
    prev = request.previous_rects
    if not prev:
        return None
    kept = [w for w in movable if w.hwnd in prev]
    newcomers = [w for w in movable if w.hwnd not in prev]
    # 没有可沿用的旧位置时增量没有意义；没有新窗口时只在全部沿用时才有意义
    if not kept:
        return None

    win_map = {w.hwnd: w for w in request.windows}
    slot_min_map: dict[int, tuple[int, int]] = {}
    slot_by_hwnd: dict[int, _SlotSpec] = {}
    for w in movable:
        sl = _build_single_slot(w, usable_rect, soft_relax=False)
        if not sl.curve:
            return None
        slot_min_map[w.hwnd] = (sl.hard_min_w, sl.hard_min_h)
        slot_by_hwnd[w.hwnd] = sl

    rects: dict[int, Rect] = {}
    for w in sorted(kept, key=lambda x: x.hwnd):
        r = prev[w.hwnd]
        mw, mh = slot_min_map[w.hwnd]
        if r.width < mw or r.height < mh or not rect_contains(usable_rect, r):
            return None
        rects[w.hwnd] = r

    def _free(r: Rect) -> bool:
        """r 与已占矩形（含间距）和障碍物都不相交。"""
        for o in rects.values():
            grown = Rect(
                x=o.x - eff_gap,
                y=o.y - eff_gap,
                width=o.width + 2 * eff_gap,
                height=o.height + 2 * eff_gap,
            )
            if rects_overlap(r, grown):
                return False
        return not any(rects_overlap(r, ob) for ob in request.obstacles) and not any(
            rects_overlap(r, p.current_rect) for p in pinned_inputs
        )

    # 新窗口按权重降序依次落位；候选锚点取已占矩形的右/下邻位与可用区原点
    for w in sorted(newcomers, key=lambda x: (-x.weight, x.hwnd)):
        sl = slot_by_hwnd[w.hwnd]
        xs = {usable_rect.x, *(o.x for o in rects.values())}
        ys = {usable_rect.y, *(o.y for o in rects.values())}
        for o in rects.values():
            xs.add(o.x + o.width + eff_gap)
            ys.add(o.y + o.height + eff_gap)
        best: tuple[tuple[int, int, int, int], Rect] | None = None
        for cw, ch in sl.curve:
            for ax in sorted(xs):
                for ay in sorted(ys):
                    r = Rect(x=ax, y=ay, width=cw, height=ch)
                    if not rect_contains(usable_rect, r) or not _free(r):
                        continue
                    # 偏好：面积小、再靠上靠左，保证确定性
                    key = (cw * ch, ay, ax, cw)
                    if best is None or key < best[0]:
                        best = (key, r)
        if best is None:
            return None
        rects[w.hwnd] = best[1]

    by_hwnd: dict[int, WindowPlacement] = {}
    for w in movable:
        r = rects[w.hwnd]
        by_hwnd[w.hwnd] = WindowPlacement(
            hwnd=w.hwnd,
            app_id=w.app_id,
            rect=r,
            role=w.role,
            tier_index=_select_tier_index(w.envelope, r.width),
            stacked=False,
            unplaced=False,
            reason="沿用上次位置" if w.hwnd in prev else "新窗口落入空闲区",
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
    placements = tuple(by_hwnd[w.hwnd] for w in request.windows)
    if _has_hard_violation(
        placements, win_map, slot_min_map, request.work_area, request.obstacles, ()
    ):
        return None
    total_cost, breakdown = evaluate_candidate(placements, request, effective_area=usable_rect)
    return LayoutCandidate(
        placements=placements,
        total_cost=total_cost,
        cost_breakdown=breakdown,
        relaxation_level=0,
        structure_signature="incremental",
        explanation="沿用上次排布，新窗口仅占用空闲区（松弛 0 级）。",
    )


def _attempt_up_to_level2(
    movable: Sequence[ArrangeWindowInput],
    pinned_inputs: Sequence[ArrangeWindowInput],
    unplaced_inputs: Sequence[ArrangeWindowInput],
    request: ArrangeRequest,
    usable_rect: Rect,
    all_obstacles: Sequence[Rect],
    eff_gap: int,
    *,
    force_min_level: int = 0,
) -> list[LayoutCandidate]:
    """对给定的可移动窗口集合依次尝试 0 -> 1 -> 2 级松弛求解。"""
    m = len(movable)
    if m == 0:
        return []

    slots_l0: list[_SlotSpec] | None = None
    if m <= 8 and force_min_level in (0, 3):
        slots_l0 = [_build_single_slot(w, usable_rect, soft_relax=False) for w in movable]
        cands_l0 = _solve_for_slots(
            slots_l0,
            pinned_inputs,
            unplaced_inputs,
            request,
            usable_rect,
            all_obstacles,
            relaxation_level=max(0, force_min_level),
            eff_gap=eff_gap,
        )
        # 增量候选：与完整求解的候选一起按总代价排序，稳定性代价会让它在集合只增减
        # 少量窗口时胜出；放置不合法时返回 None，不影响原有流程
        inc = (
            _incremental_candidate(
                movable, pinned_inputs, unplaced_inputs, request, usable_rect, eff_gap
            )
            if force_min_level == 0
            else None
        )
        if inc is not None:
            cands_l0 = sorted(
                [*cands_l0, inc], key=lambda c: (round(c.total_cost, 12), c.structure_signature)
            )[: max(1, request.max_candidates)]
        if cands_l0:
            return cands_l0

    if m <= 8 and force_min_level in (0, 1, 3):
        slots_l1 = [_build_single_slot(w, usable_rect, soft_relax=True) for w in movable]
        if slots_l0 is None or [s.curve for s in slots_l1] != [s.curve for s in slots_l0]:
            lvl = max(1, force_min_level)
            cands_l1 = _solve_for_slots(
                slots_l1,
                pinned_inputs,
                unplaced_inputs,
                request,
                usable_rect,
                all_obstacles,
                relaxation_level=lvl,
                eff_gap=eff_gap,
            )
            if cands_l1:
                return cands_l1

    # 第 2 级松弛：逐步将低权重窗口合并进叠放格（优先保持主角独立，万不得已再退至单叠放格）
    if m >= 2:
        max_slots = min(8, m - 1)
        lvl = max(2, force_min_level)
        for k in range(max_slots, 0, -1):
            prev_curves: list[ParetoCurve] | None = None
            for soft in (False, True):
                slots_l2 = _build_slots_with_stacking(movable, k, usable_rect, soft_relax=soft)
                if not slots_l2:
                    continue
                cur_curves = [s.curve for s in slots_l2]
                if prev_curves is not None and cur_curves == prev_curves:
                    continue
                prev_curves = cur_curves
                cands_l2 = _solve_for_slots(
                    slots_l2,
                    pinned_inputs,
                    unplaced_inputs,
                    request,
                    usable_rect,
                    all_obstacles,
                    relaxation_level=lvl,
                    eff_gap=eff_gap,
                )
                if cands_l2:
                    return cands_l2

    return []


def _stack_cascade_rect(
    lead_rect: Rect,
    step_index: int,
    win_w: int,
    win_h: int,
    step_px: int,
    usable_rect: Rect,
    min_size: tuple[int, int],
) -> Rect:
    """优先保留左上等距锚点；尺寸超出右下时只收掉超出的部分。"""
    offset = step_index * step_px
    x, y = lead_rect.x - offset, lead_rect.y - offset
    right = usable_rect.x + usable_rect.width
    bottom = usable_rect.y + usable_rect.height
    min_w, min_h = min_size
    if usable_rect.x <= x <= right - min_w and usable_rect.y <= y <= bottom - min_h:
        return Rect(x, y, min(win_w, right - x), min(win_h, bottom - y))

    # 左上放不下时延续右 / 下边缘向外露出的规则，再钳回工作区。
    x = lead_rect.x + lead_rect.width + offset - win_w
    y = lead_rect.y + lead_rect.height + offset - win_h
    return Rect(
        min(max(x, usable_rect.x), right - win_w),
        min(max(y, usable_rect.y), bottom - win_h),
        win_w,
        win_h,
    )


def _previous_rects_has_overlap(
    movable: Sequence[ArrangeWindowInput],
    previous_rects: dict[int, Rect],
) -> bool | None:
    """检查 ``previous_rects`` 中已记录的可移动窗口布局是平铺（False）还是叠放（True）。

    少于 2 个历史窗口时返回 ``None``（不构成既有模式约束）。
    """
    kept_rects = [previous_rects[w.hwnd] for w in movable if w.hwnd in previous_rects]
    if len(kept_rects) < 2:
        return None
    for i in range(len(kept_rects)):
        for j in range(i + 1, len(kept_rects)):
            if rects_overlap(kept_rects[i], kept_rects[j]):
                return True
    return False


def _centered_stacked_candidate(
    ordered_movable: Sequence[ArrangeWindowInput],
    pinned_inputs: Sequence[ArrangeWindowInput],
    unplaced_inputs: Sequence[ArrangeWindowInput],
    request: ArrangeRequest,
    usable_rect: Rect,
) -> LayoutCandidate | None:
    """构造“居中叠放”候选布局（任务 42）：

    - 主窗口按能力 A 最佳尺寸在可用工作区内水平+垂直居中；
    - 其余窗口左上角逐级错开 24–48 px，优先保留最佳尺寸与等距可点击边缘；
    - 若 ``previous_rects`` 已是一组叠放布局，则保持已有窗口原位不动（M8 = 0 位移），
      仅将新增窗口按错开步长排入后景。
    """
    if len(ordered_movable) < 2 or usable_rect.width <= 0 or usable_rect.height <= 0:
        return None

    sizes: dict[int, tuple[int, int]] = {}
    slot_min_map: dict[int, tuple[int, int]] = {}
    for w in ordered_movable:
        opt = optimal_window_size(w, usable_rect)
        if opt is None:
            return None
        sizes[w.hwnd] = opt
        sys_min_w = w.window.min_size[0] if w.window.min_size is not None else 0
        sys_min_h = w.window.min_size[1] if w.window.min_size is not None else 0
        env = w.envelope
        slot_min_map[w.hwnd] = (
            max(1, env.min_size[0], sys_min_w, env.tiers[0].width if env.tiers else 1),
            max(1, env.min_size[1], sys_min_h, env.tiers[0].min_height if env.tiers else 1),
        )

    lead = ordered_movable[0]
    lead_w, lead_h = sizes[lead.hwnd]
    lead_area = lead_w * lead_h
    # 主角存在时，自由伸缩的后景伴随/参考窗口面积不超过主角面积（保持不低于硬最小高）
    if lead.role is WindowRole.PRIMARY:
        for w in ordered_movable[1:]:
            if w.role in (WindowRole.AMBIENT, WindowRole.EXCLUDED):
                continue
            wk, hk = sizes[w.hwnd]
            if wk * hk > lead_area and wk > 0:
                _, min_hk = slot_min_map[w.hwnd]
                capped_hk = max(min_hk, lead_area // wk)
                if capped_hk < hk:
                    sizes[w.hwnd] = (wk, capped_hk)
    step = stack_offset_px(lead.envelope.dpi)

    # 若 previous_rects 已处于合法叠放态，优先沿用已有窗口矩形以保证增删背景窗口时 M8 = 0
    prev = request.previous_rects
    use_prev_stack = _previous_rects_has_overlap(ordered_movable, prev) is True
    rects: dict[int, Rect] = {}
    if use_prev_stack and lead.hwnd in prev:
        prev_lead = prev[lead.hwnd]
        mw0, mh0 = slot_min_map[lead.hwnd]
        if (
            prev_lead.width >= mw0
            and prev_lead.height >= mh0
            and rect_contains(usable_rect, prev_lead)
        ):
            lead_rect = prev_lead
        else:
            use_prev_stack = False
            lead_rect = Rect(
                x=usable_rect.x + (usable_rect.width - lead_w) // 2,
                y=usable_rect.y + (usable_rect.height - lead_h) // 2,
                width=lead_w,
                height=lead_h,
            )
    else:
        use_prev_stack = False
        lead_rect = Rect(
            x=usable_rect.x + (usable_rect.width - lead_w) // 2,
            y=usable_rect.y + (usable_rect.height - lead_h) // 2,
            width=lead_w,
            height=lead_h,
        )

    rects[lead.hwnd] = lead_rect
    for idx, w in enumerate(ordered_movable[1:], start=1):
        mw, mh = slot_min_map[w.hwnd]
        if use_prev_stack and w.hwnd in prev:
            pr = prev[w.hwnd]
            if pr.width >= mw and pr.height >= mh and rect_contains(usable_rect, pr):
                rects[w.hwnd] = pr
                continue
        wk, hk = sizes[w.hwnd]
        rects[w.hwnd] = _stack_cascade_rect(lead_rect, idx, wk, hk, step, usable_rect, (mw, mh))

    stack_group = tuple(w.hwnd for w in ordered_movable)
    stack_groups = (stack_group,)
    by_hwnd: dict[int, WindowPlacement] = {}
    for idx, w in enumerate(ordered_movable):
        r = rects[w.hwnd]
        if use_prev_stack and w.hwnd in prev and r == prev[w.hwnd]:
            reason = "沿用上次叠放位置"
        elif idx == 0:
            reason = "主角按最佳尺寸居中"
        else:
            reason = f"居中叠放（错开 {step}px 露边可点）"
        by_hwnd[w.hwnd] = WindowPlacement(
            hwnd=w.hwnd,
            app_id=w.app_id,
            rect=r,
            role=w.role,
            tier_index=_select_tier_index(w.envelope, r.width),
            stacked=True,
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

    win_map = {w.hwnd: w for w in request.windows}
    placements = tuple(by_hwnd[w.hwnd] for w in request.windows)
    if _has_hard_violation(
        placements,
        win_map,
        slot_min_map,
        request.work_area,
        request.obstacles,
        stack_groups,
    ):
        return None

    total_cost, breakdown = evaluate_candidate(placements, request, effective_area=usable_rect)
    sig = f"stacked_center({','.join(w.role.value for w in ordered_movable)})"
    explanation = (
        f"居中叠放布局；主角 {lead.app_id} 位于居中（{lead_rect.width}×{lead_rect.height}），"
        f"其余 {len(ordered_movable) - 1} 个窗口错开 {step}px 叠放在后并露边可点（松弛 0 级）。"
    )
    return LayoutCandidate(
        placements=placements,
        total_cost=total_cost,
        cost_breakdown=breakdown,
        relaxation_level=0,
        structure_signature=sig,
        explanation=explanation,
        stack_groups=stack_groups,
    )
