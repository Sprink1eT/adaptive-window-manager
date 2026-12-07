"""沿切分树自顶向下分配矩形、处理尺寸取整和高度吸附。"""

from __future__ import annotations

from collections.abc import Sequence
from typing import NamedTuple

from wm.arrange._search_slots import (
    ParetoCurve,
    TreeNode,
    _aspect_target_h,
    _round8_bounded,
    _SlotSpec,
)
from wm.arrange.geom import clamp
from wm.types import (
    HeightRule,
    Rect,
    SlackStrategy,
    WindowRole,
)

_SNAP_FRACTIONS: tuple[float, ...] = (2.0 / 3.0, 1.0 / 2.0, 1.0 / 3.0)
_SNAP_TOLERANCE = 0.03


def _waterfill_1d(
    avail: int,
    mins: Sequence[int],
    prefs: Sequence[int],
    caps: Sequence[int],
    weights: Sequence[float],
    has_primary: Sequence[bool],
    *,
    align8: bool,
) -> list[int]:
    """一维三阶段倒水分配器（主角先达偏好 -> 其余按权重达偏好 -> 按权重达饱和）。

    保证每个分项结果严格落在 ``[mins[i], caps[i]]`` 内，且总和不超过 ``avail``。
    """
    k = len(mins)
    alloc = [float(m) for m in mins]
    rem = float(max(0, avail - sum(mins)))

    def pour_towards(targets: Sequence[int], mask_indices: Sequence[int]) -> None:
        nonlocal rem
        active = [i for i in mask_indices if targets[i] > alloc[i] + 1e-6]
        while rem > 1e-6 and active:
            w_sum = sum(weights[i] for i in active)
            if w_sum <= 0.0:
                break
            capped_any = False
            consumed = 0.0
            still_active: list[int] = []
            for i in active:
                share = rem * (weights[i] / w_sum)
                room = float(targets[i]) - alloc[i]
                if share >= room - 1e-6:
                    alloc[i] = float(targets[i])
                    consumed += room
                    capped_any = True
                else:
                    still_active.append(i)
            if capped_any:
                rem = max(0.0, rem - consumed)
                active = still_active
            else:
                for i in active:
                    alloc[i] += rem * (weights[i] / w_sum)
                rem = 0.0
                break

    all_idx = list(range(k))
    pri_idx = [i for i in all_idx if has_primary[i]]
    non_pri_idx = [i for i in all_idx if not has_primary[i]]

    # 阶段 1a：主角所在子树优先涨到偏好尺寸
    if pri_idx and rem > 0.0:
        pour_towards(prefs, pri_idx)
    # 阶段 1b：其余子树按权重涨到偏好尺寸
    if non_pri_idx and rem > 0.0:
        pour_towards(prefs, non_pri_idx)
    # 阶段 2：所有子树按权重涨向饱和上限
    if rem > 0.0:
        pour_towards(caps, all_idx)

    if align8:
        int_alloc = [_round8_bounded(alloc[i], mins[i], max(mins[i], caps[i])) for i in range(k)]
    else:
        int_alloc = [
            int(clamp(float(round(alloc[i])), float(mins[i]), float(max(mins[i], caps[i]))))
            for i in range(k)
        ]

    # 修剪取整可能带来的总和溢出，再按权重顺序补齐可分配的 8px/1px 余量
    overflow = sum(int_alloc) - avail
    if overflow > 0:
        order_trim = sorted(all_idx, key=lambda i: (has_primary[i], weights[i], i))
        for i in order_trim:
            if overflow <= 0:
                break
            reducible = int_alloc[i] - mins[i]
            if reducible <= 0:
                continue
            cut = min(reducible, overflow)
            int_alloc[i] -= cut
            overflow -= cut

    leftover = avail - sum(int_alloc)
    step = 8 if align8 else 1
    if leftover >= step:
        order_grow = sorted(all_idx, key=lambda i: (not has_primary[i], -weights[i], i))
        for i in order_grow:
            if leftover < step:
                break
            cap_i = max(mins[i], caps[i])
            room_steps = (cap_i - int_alloc[i]) // step
            if room_steps <= 0:
                continue
            give = min(leftover // step, room_steps) * step
            int_alloc[i] += give
            leftover -= give

    return int_alloc


class _NodeStats(NamedTuple):
    """切分树节点的聚合权重与偏好/饱和尺寸统计（基于 C 层元组实现以消除热循环分配开销）。"""

    weight: float
    has_primary: bool
    pref_w: int
    sat_w: int
    pref_h: int
    sat_h: int


def _gather_node_stats(
    node: TreeNode,
    slots: Sequence[_SlotSpec],
    bw: int,
    bh: int,
    gap: int,
    fill_mode: bool,
    memo: dict[TreeNode, _NodeStats],
) -> _NodeStats:
    """自底向上汇总每个切分树节点的权重、主角标记及偏好/饱和宽高上限。"""
    cached = memo.get(node)
    if cached is not None:
        return cached

    if isinstance(node, int):
        s = slots[node]
        has_pri = s.role is WindowRole.PRIMARY
        if fill_mode and not s.fixed_size:
            res = _NodeStats(
                weight=s.weight,
                has_primary=has_pri,
                pref_w=min(bw, max(s.hard_min_w, s.pref_w)),
                sat_w=bw,
                pref_h=min(bh, max(s.hard_min_h, s.pref_h)),
                sat_h=bh,
            )
        else:
            res = _NodeStats(
                weight=s.weight,
                has_primary=has_pri,
                pref_w=min(bw, max(s.hard_min_w, s.pref_w)),
                sat_w=min(bw, max(s.hard_min_w, s.sat_w)),
                pref_h=min(bh, max(s.hard_min_h, s.pref_h)),
                sat_h=min(bh, max(s.hard_min_h, s.sat_h)),
            )
        memo[node] = res
        return res

    op, children = node
    c_stats = [_gather_node_stats(c, slots, bw, bh, gap, fill_mode, memo) for c in children]
    m = len(children)
    has_pri = any(cs.has_primary for cs in c_stats)
    # 节点竞争权重取最大子权重与总权重的折中，避免多背景窗口合并后压倒单栏主角
    max_w = max(cs.weight for cs in c_stats)
    sum_w = sum(cs.weight for cs in c_stats)
    agg_weight = 0.7 * max_w + 0.3 * (sum_w / m)

    if op == "LR":
        pref_w = min(bw, sum(cs.pref_w for cs in c_stats) + gap * (m - 1))
        sat_w = min(bw, sum(cs.sat_w for cs in c_stats) + gap * (m - 1))
        pref_h = min(bh, max(cs.pref_h for cs in c_stats))
        sat_h = min(bh, max(cs.sat_h for cs in c_stats))
    else:
        pref_w = min(bw, max(cs.pref_w for cs in c_stats))
        sat_w = min(bw, max(cs.sat_w for cs in c_stats))
        pref_h = min(bh, sum(cs.pref_h for cs in c_stats) + gap * (m - 1))
        sat_h = min(bh, sum(cs.sat_h for cs in c_stats) + gap * (m - 1))

    res = _NodeStats(
        weight=agg_weight,
        has_primary=has_pri,
        pref_w=pref_w,
        sat_w=sat_w,
        pref_h=pref_h,
        sat_h=sat_h,
    )
    memo[node] = res
    return res


def _snap_leaf_height(h: int, lo_h: int, hi_h: int, work_area_h: int) -> int:
    """将独立窗口高度优先吸附到工作区高度的 2/3、1/2、1/3（±3% 误差内且不越界）。"""
    if work_area_h <= 0 or lo_h > hi_h:
        return h
    for frac in _SNAP_FRACTIONS:
        target = round(work_area_h * frac)
        if lo_h <= target <= hi_h and abs(h - target) <= _SNAP_TOLERANCE * max(1, target):
            return target
    return h


def _allocate_rects_tuples(
    root: TreeNode,
    root_pt: tuple[int, int],
    slots: Sequence[_SlotSpec],
    curve_map: dict[TreeNode, ParetoCurve],
    stats_map: dict[TreeNode, _NodeStats],
    usable_rect: Rect,
    work_area_h: int,
    gap: int,
    slack_strategy: SlackStrategy,
) -> list[tuple[int, int, int, int]]:
    """自顶向下为每个槽位分配物理像素矩形 ``(x, y, w, h)``（纯元组无 dataclass 开销）。"""
    n_slots = len(slots)
    out: list[tuple[int, int, int, int]] = [(0, 0, 0, 0)] * n_slots
    bx, by, bw, bh = usable_rect.x, usable_rect.y, usable_rect.width, usable_rect.height
    root_min_w, root_min_h = root_pt
    root_stats = stats_map[root]
    fill_mode = slack_strategy is SlackStrategy.FILL

    if fill_mode:
        target_w = (
            bw
            if not (isinstance(root, int) and slots[root].fixed_size)
            else min(bw, max(root_min_w, root_stats.sat_w))
        )
        target_h = (
            bh
            if not (isinstance(root, int) and slots[root].fixed_size)
            else min(bh, max(root_min_h, root_stats.sat_h))
        )
    else:
        raw_w = min(bw, max(root_min_w, root_stats.sat_w))
        target_w = _round8_bounded(raw_w, root_min_w, raw_w)
        target_h = min(bh, max(root_min_h, root_stats.sat_h))
        if isinstance(root, int) and target_h < bh:
            target_h = _snap_leaf_height(
                target_h, root_min_h, min(bh, slots[root].max_h), work_area_h
            )

    tree_left = bx
    tree_top = by
    tree_right = bx + target_w
    tree_bottom = by + target_h

    def assign(node: TreeNode, cx: int, cy: int, cw: int, ch: int) -> None:
        if isinstance(node, int):
            s = slots[node]
            # 在当前分配格子 (cw, ch) 内查找能放入高度的最窄硬门槛宽度
            leaf_min_w = s.hard_min_w
            leaf_min_h = s.hard_min_h
            for pw, ph in s.curve:
                if pw <= cw and ph <= ch:
                    leaf_min_w = pw
                    leaf_min_h = ph
                    break

            cap_w = cw if (fill_mode and not s.fixed_size) else min(cw, max(leaf_min_w, s.sat_w))
            win_w = _round8_bounded(cap_w, min(leaf_min_w, cw), cap_w)

            # 已知实际宽度 win_w 后精确求理想高度上限
            if s.fixed_size:
                cap_h = min(ch, max(leaf_min_h, s.max_h))
            elif fill_mode:
                cap_h = ch
            elif (
                s.height_rule in (HeightRule.ASPECT, HeightRule.BOUND) or s.aspect_ratio is not None
            ):
                asp_h = _aspect_target_h(win_w, s.dpi, s.aspect_ratio)
                # 若处于多行/分栏内部且相差不大，允许最多上浮 15% 以贴合整列高度消除碎空白
                stretch_h = round(asp_h * 1.15) if (cw < target_w or ch < target_h) else asp_h
                cap_h = min(
                    ch, max(leaf_min_h, min(s.max_h, stretch_h if ch <= stretch_h else asp_h))
                )
            else:
                cap_h = min(ch, max(leaf_min_h, s.max_h))

            win_h = max(min(leaf_min_h, ch), cap_h)
            if win_h < ch:
                win_h = _snap_leaf_height(
                    win_h,
                    min(leaf_min_h, ch),
                    min(ch, max(leaf_min_h, s.max_h)),
                    work_area_h,
                )

            # 格子内部定位：多窗口树内贴靠外侧边缘以同时满足共边对齐（M7）与角落吸附（edge_dock）
            if win_w >= cw:
                wx = cx
            elif n_slots == 1:
                wx = cx + (cw - win_w) // 2
            elif cx == tree_left and cx + cw < tree_right:
                wx = cx
            elif cx + cw == tree_right and cx > tree_left:
                wx = cx + cw - win_w
            elif s.role is WindowRole.PRIMARY and cw == target_w:
                wx = cx + (cw - win_w) // 2
            else:
                wx = cx

            if win_h >= ch:
                wy = cy
            elif n_slots == 1:
                wy = cy + (ch - win_h) // 2
            elif cy == tree_top and cy + ch < tree_bottom:
                wy = cy
            elif (cy + ch == tree_bottom and cy > tree_top) or s.role is WindowRole.AMBIENT:
                wy = cy + ch - win_h
            else:
                wy = cy

            out[node] = (wx, wy, win_w, win_h)
            return

        op, children = node
        m = len(children)
        if op == "LR":
            avail_w = max(0, cw - gap * (m - 1))
            mins_w: list[int] = []
            for c in children:
                cc = curve_map[c]
                chosen_w = cc[0][0]
                for pw, ph in cc:
                    if ph <= ch:
                        chosen_w = pw
                        break
                mins_w.append(chosen_w)

            c_st = [stats_map[c] for c in children]
            prefs_w = [max(mins_w[i], min(avail_w, c_st[i].pref_w)) for i in range(m)]
            caps_w: list[int] = []
            for i in range(m):
                child_i = children[i]
                is_fixed_leaf = isinstance(child_i, int) and slots[child_i].fixed_size
                if fill_mode and not is_fixed_leaf:
                    caps_w.append(avail_w)
                else:
                    caps_w.append(max(prefs_w[i], min(avail_w, c_st[i].sat_w)))
            widths = _waterfill_1d(
                avail_w,
                mins_w,
                prefs_w,
                caps_w,
                [cs.weight for cs in c_st],
                [cs.has_primary for cs in c_st],
                align8=True,
            )
            cur_x = cx
            for i, c in enumerate(children):
                assign(c, cur_x, cy, widths[i], ch)
                cur_x += widths[i] + gap
        else:
            avail_h = max(0, ch - gap * (m - 1))
            mins_h: list[int] = []
            for c in children:
                cc = curve_map[c]
                chosen_h = cc[-1][1]
                for pw, ph in reversed(cc):
                    if pw <= cw:
                        chosen_h = ph
                        break
                mins_h.append(chosen_h)

            prefs_h: list[int] = []
            caps_h: list[int] = []
            c_st = [stats_map[c] for c in children]
            for i, c in enumerate(children):
                if isinstance(c, int):
                    sl = slots[c]
                    eff_w = min(cw, sl.sat_w) if not fill_mode else cw
                    if sl.fixed_size:
                        ph_i = mins_h[i]
                        ch_i = max(mins_h[i], min(avail_h, sl.max_h))
                    elif (
                        sl.height_rule in (HeightRule.ASPECT, HeightRule.BOUND)
                        or sl.aspect_ratio is not None
                    ):
                        asp_h = _aspect_target_h(eff_w, sl.dpi, sl.aspect_ratio)
                        ph_i = int(
                            clamp(float(asp_h), float(mins_h[i]), float(min(avail_h, sl.max_h)))
                        )
                        ch_i = (
                            avail_h
                            if fill_mode
                            else int(
                                clamp(
                                    float(max(ph_i, round(asp_h * 1.15))),
                                    float(ph_i),
                                    float(min(avail_h, sl.max_h)),
                                )
                            )
                        )
                    else:
                        comfort = round(eff_w / 1.5)
                        ph_i = int(
                            clamp(float(comfort), float(mins_h[i]), float(min(avail_h, sl.max_h)))
                        )
                        ch_i = max(ph_i, min(avail_h, sl.max_h))
                else:
                    ph_i = max(mins_h[i], min(avail_h, c_st[i].pref_h))
                    ch_i = avail_h if fill_mode else max(ph_i, min(avail_h, c_st[i].sat_h))
                prefs_h.append(ph_i)
                caps_h.append(ch_i)

            heights = _waterfill_1d(
                avail_h,
                mins_h,
                prefs_h,
                caps_h,
                [cs.weight for cs in c_st],
                [cs.has_primary for cs in c_st],
                align8=False,
            )

            # 两行堆叠且铺满列高时，优先吸附到 2/3、1/2、1/3 分割线（±3% 误差内）
            if m == 2 and heights[0] + heights[1] == avail_h and avail_h > 0:
                for frac in _SNAP_FRACTIONS:
                    snap0 = round(avail_h * frac)
                    snap1 = avail_h - snap0
                    if (
                        mins_h[0] <= snap0 <= caps_h[0]
                        and mins_h[1] <= snap1 <= caps_h[1]
                        and abs(heights[0] - snap0) <= _SNAP_TOLERANCE * max(1, snap0)
                    ):
                        heights = [snap0, snap1]
                        break

            cur_y = cy
            for i, c in enumerate(children):
                assign(c, cx, cur_y, cw, heights[i])
                cur_y += heights[i] + gap

    assign(root, bx, by, target_w, target_h)

    # COMPACT_CENTER 策略：将整组窗口的实际外接包围盒在可用区内精确居中，两侧留白均分
    if not fill_mode and out:
        min_x = min(r[0] for r in out)
        min_y = min(r[1] for r in out)
        max_r = max(r[0] + r[2] for r in out)
        max_b = max(r[1] + r[3] for r in out)
        used_w = max_r - min_x
        used_h = max_b - min_y
        dx = (bx + (bw - used_w) // 2) - min_x
        dy = (by + (bh - used_h) // 2) - min_y
        if dx != 0 or dy != 0:
            out = [(rx + dx, ry + dy, rw, rh) for rx, ry, rw, rh in out]

    return out


def _allocate_partial_tree(
    root: TreeNode,
    root_pt: tuple[int, int],
    all_slots: Sequence[_SlotSpec],
    active_count: int,
    curve_map: dict[TreeNode, ParetoCurve],
    stats_map: dict[TreeNode, _NodeStats],
    usable_rect: Rect,
    work_area_h: int,
    gap: int,
    slack_strategy: SlackStrategy,
) -> list[tuple[int, int, int, int]]:
    """束搜索中间步对前 ``active_count`` 个槽位的分配包装。"""
    return _allocate_rects_tuples(
        root,
        root_pt,
        all_slots[:active_count],
        curve_map,
        stats_map,
        usable_rect,
        work_area_h,
        gap,
        slack_strategy,
    )
