"""排布候选的快速评分、硬约束检查与解释。"""

from __future__ import annotations

import math
from collections.abc import Sequence

from wm.arrange._search_slots import (
    TreeNode,
    _SlotSpec,
)
from wm.arrange.cost import (
    STABILITY_DIAG_FRACTION,
    harmonious_ratio,
)
from wm.arrange.geom import rect_contains, rects_overlap
from wm.types import (
    ArrangeRequest,
    ArrangeWindowInput,
    HeightRule,
    Rect,
    SizeEnvelope,
    WindowPlacement,
    WindowRole,
)

_ROLE_SORT_ORDER: dict[WindowRole, int] = {
    WindowRole.PRIMARY: 0,
    WindowRole.COMPANION: 1,
    WindowRole.REFERENCE: 2,
    WindowRole.AMBIENT: 3,
    WindowRole.EXCLUDED: 4,
}


def _fast_score_tuples(
    slot_rects: Sequence[tuple[int, int, int, int]],
    slots: Sequence[_SlotSpec],
    request: ArrangeRequest,
    usable_rect: Rect,
    work_cx: float,
    half_work_w: float,
    diag: float,
) -> float:
    """热点预筛评分器：纯元组与标量运算，零对象分配，用于大规模可行树快速初筛与束搜索引导。"""
    n = len(slots)
    if n == 0:
        return 0.0
    w = request.weights
    bx, by, bw, bh = usable_rect.x, usable_rect.y, usable_rect.width, usable_rect.height

    shortfall_num = 0.0
    shortfall_den = 0.0
    growth_num = 0.0
    growth_den = 0.0
    aspect_sum = 0.0
    ecc_sum = 0.0
    ecc_cnt = 0
    dock_sum = 0.0
    dock_cnt = 0
    pri_area = -1
    max_other_area = 0
    total_area = 0
    log2 = 0.6931471805599453

    for i in range(n):
        rx, ry, rw, rh = slot_rects[i]
        sl = slots[i]
        area = rw * rh
        total_area += area
        eff_area = area / float(len(sl.members)) if sl.is_stack else float(area)

        pref_area = float(max(1, sl.pref_w * sl.pref_h))
        deficit = 0.0 if eff_area >= pref_area else (pref_area - eff_area) / pref_area
        shortfall_num += sl.weight * (deficit * deficit)
        shortfall_den += sl.weight

        if sl.role in (WindowRole.PRIMARY, WindowRole.COMPANION):
            sat_area = float(max(1, min(bw, sl.sat_w) * min(bh, sl.sat_h)))
            g_gap = 0.0 if eff_area >= sat_area else (1.0 - eff_area / sat_area)
            growth_num += sl.weight * g_gap
            growth_den += sl.weight

        if sl.role is WindowRole.PRIMARY:
            if area > pri_area:
                pri_area = area
            cx = rx + rw * 0.5
            ecc_sum += min(1.0, abs(cx - work_cx) / half_work_w)
            ecc_cnt += 1
        elif sl.role is not WindowRole.AMBIENT and area > max_other_area:
            max_other_area = area

        if sl.height_rule in (HeightRule.ASPECT, HeightRule.BOUND) or sl.aspect_ratio is not None:
            r_target = (
                sl.aspect_ratio
                if (sl.aspect_ratio is not None and sl.aspect_ratio > 0.0)
                else harmonious_ratio(rw * 96.0 / max(sl.dpi, 1))
            )
            if rh > 0 and r_target > 0.0:
                aspect_sum += min(1.0, abs(math.log((rw / float(rh)) / r_target)) / log2)

        if sl.role is WindowRole.AMBIENT:
            d_lr = min(abs(rx - bx), abs((bx + bw) - (rx + rw)))
            d_tb = min(abs(ry - by), abs((by + bh) - (ry + rh)))
            hp = 0.0 if d_lr <= 8 else min(1.0, d_lr / max(1.0, bw * 0.5))
            vp = 0.0 if d_tb <= 8 else min(1.0, d_tb / max(1.0, bh * 0.5))
            dock_sum += 0.7 * hp + 0.3 * vp
            dock_cnt += 1

    c_shortfall = shortfall_num / shortfall_den if shortfall_den > 0.0 else 0.0
    c_growth = growth_num / growth_den if growth_den > 0.0 else 0.0
    if pri_area >= 0 and max_other_area > pri_area and max_other_area > 0:
        c_role = min(1.0, 0.25 + 0.75 * (max_other_area - pri_area) / float(max_other_area))
    else:
        c_role = 0.0
    c_aspect = aspect_sum / n
    c_ecc = ecc_sum / ecc_cnt if ecc_cnt > 0 else 0.0
    c_dock = dock_sum / dock_cnt if dock_cnt > 0 else 0.0

    # 轻量估算关联度、稳定性与偏好
    c_adj = 0.0
    if request.associations and n >= 2:
        adj_num = 0.0
        adj_den = 0.0
        for i in range(n):
            ai = slots[i].members[0].app_id
            rxi, ryi, rwi, rhi = slot_rects[i]
            cxi, cyi = rxi + rwi * 0.5, ryi + rhi * 0.5
            for j in range(i + 1, n):
                aj = slots[j].members[0].app_id
                av = max(
                    request.associations.get((ai, aj), 0.0),
                    request.associations.get((aj, ai), 0.0),
                )
                if av > 0.0:
                    rxj, ryj, rwj, rhj = slot_rects[j]
                    dist = math.hypot(cxi - (rxj + rwj * 0.5), cyi - (ryj + rhj * 0.5))
                    adj_num += av * min(1.0, dist / diag)
                    adj_den += av
        if adj_den > 0.0:
            c_adj = adj_num / adj_den

    c_stab = 0.0
    if request.previous_rects or any(m.recently_moved for s in slots for m in s.members):
        stab_sum = 0.0
        for i in range(n):
            rx, ry, rw, rh = slot_rects[i]
            lead = slots[i].members[0]
            ref = request.previous_rects.get(lead.hwnd)
            mult = 10.0 if lead.recently_moved else 1.0
            if ref is None and lead.recently_moved:
                ref = lead.current_rect
                mult = 10.0
            if ref is not None:
                cs = math.hypot(
                    (rx + rw * 0.5) - (ref.x + ref.width * 0.5),
                    (ry + rh * 0.5) - (ref.y + ref.height * 0.5),
                )
                ss = 0.5 * (abs(rw - ref.width) + abs(rh - ref.height))
                stab_sum += min(1.0, mult * (cs + ss) / (diag * STABILITY_DIAG_FRACTION))
        c_stab = stab_sum / n

    c_pref = 0.0
    if (request.preferred_sides or request.scene_rects) and bw > 0:
        ps_hits = 0.0
        ps_cnt = 0
        sc_hits = 0.0
        sc_cnt = 0
        for i in range(n):
            app_id_i = slots[i].members[0].app_id
            rx, ry, rw, rh = slot_rects[i]
            side = request.preferred_sides.get(app_id_i)
            if side is not None:
                ps_cnt += 1
                rel = ((rx + rw * 0.5) - bx) / float(bw)
                sk = side.strip().lower()
                if (
                    (sk == "left" and rel <= 0.42)
                    or (sk == "right" and rel >= 0.58)
                    or (sk == "center" and abs(rel - 0.5) <= 0.12)
                ):
                    ps_hits += 1.0
            srect = request.scene_rects.get(app_id_i)
            if srect is not None and srect.width > 0 and srect.height > 0:
                sc_cnt += 1
                dist_s = math.hypot(
                    (rx + rw * 0.5) - (srect.x + srect.width * 0.5),
                    (ry + rh * 0.5) - (srect.y + srect.height * 0.5),
                )
                sc_hits += max(0.0, 1.0 - dist_s / max(1.0, 0.30 * diag))
        if ps_cnt > 0 and sc_cnt > 0:
            c_pref = -(0.4 * (ps_hits / ps_cnt) + 0.6 * (sc_hits / sc_cnt))
        elif ps_cnt > 0:
            c_pref = -(ps_hits / ps_cnt)
        elif sc_cnt > 0:
            c_pref = -(sc_hits / sc_cnt)

    # 快速整数共边对齐与包围盒空白估算
    adj_pairs = 0
    aligned_pairs = 0
    max_d = max(0, request.gap) + 4
    for i in range(n):
        ax, ay, aw, ah = slot_rects[i]
        ar, ab = ax + aw, ay + ah
        for j in range(i + 1, n):
            bx_j, by_j, bw_j, bh_j = slot_rects[j]
            br, bb = bx_j + bw_j, by_j + bh_j
            if min(ab, bb) - max(ay, by_j) > 0 and 0 <= max(bx_j - ar, ax - br) <= max_d:
                adj_pairs += 1
                if abs(ay - by_j) <= 4 or abs(ab - bb) <= 4:
                    aligned_pairs += 1
            elif min(ar, br) - max(ax, bx_j) > 0 and 0 <= max(by_j - ab, ay - bb) <= max_d:
                adj_pairs += 1
                if abs(ax - bx_j) <= 4 or abs(ar - br) <= 4:
                    aligned_pairs += 1
    c_align = 0.0 if adj_pairs == 0 else (1.0 - aligned_pairs / float(adj_pairs))

    min_x = min(r[0] for r in slot_rects)
    max_r = max(r[0] + r[2] for r in slot_rects)
    left_free = max(0, min_x - bx) * bh
    right_free = max(0, (bx + bw) - max_r) * bh
    tot_free = max(0, bw * bh - total_area)
    c_free = 0.0 if tot_free <= 0 else max(0.0, 1.0 - max(left_free, right_free) / float(tot_free))

    return (
        w.shortfall * c_shortfall
        + w.growth * c_growth
        + w.role_order * c_role
        + w.aspect * c_aspect
        + w.eccentricity * c_ecc
        + w.adjacency * c_adj
        + w.free_space * c_free
        + w.edge_dock * c_dock
        + w.alignment * c_align
        + w.stability * c_stab
        + w.preference * c_pref
    )


def _structure_signature_memo(
    node: TreeNode,
    slots: Sequence[_SlotSpec],
    memo: dict[TreeNode, str],
) -> str:
    """带记忆化的结构签名生成（树形 + 切分方向 + 槽位角色顺序）。"""
    cached = memo.get(node)
    if cached is not None:
        return cached
    if isinstance(node, int):
        s = slots[node]
        if s.is_stack:
            roles = "+".join(m.role.value for m in s.members)
            res = f"stack({roles})"
        else:
            res = s.role.value
    else:
        op, children = node
        res = f"{op}({','.join(_structure_signature_memo(c, slots, memo) for c in children)})"
    memo[node] = res
    return res


def _app_order_key_memo(
    node: TreeNode,
    slots: Sequence[_SlotSpec],
    memo: dict[TreeNode, tuple[str, ...]],
) -> tuple[str, ...]:
    """带记忆化的切分树先序 ``app_id`` 元组提取。"""
    cached = memo.get(node)
    if cached is not None:
        return cached
    if isinstance(node, int):
        res: tuple[str, ...] = (slots[node].app_key,)
    else:
        out: list[str] = []
        for c in node[1]:
            out.extend(_app_order_key_memo(c, slots, memo))
        res = tuple(out)
    memo[node] = res
    return res


def _role_order_key(node: TreeNode, slots: Sequence[_SlotSpec]) -> tuple[int, ...]:
    """按切分树先序提取角色优先级元组，平局时将主角自然排在阅读顺序左上方。"""
    if isinstance(node, int):
        return (_ROLE_SORT_ORDER.get(slots[node].role, 9),)
    out: list[int] = []
    for c in node[1]:
        out.extend(_role_order_key(c, slots))
    return tuple(out)


def _select_tier_index(env: SizeEnvelope, allocated_width: int) -> int:
    """根据分配到的实际宽度选择已满足的最高档位索引。"""
    if not env.tiers:
        return 0
    chosen = 0
    for idx, tier in enumerate(env.tiers):
        if allocated_width >= tier.width:
            chosen = idx
        else:
            break
    return chosen


def _describe_tree_shape(node: TreeNode, slots: Sequence[_SlotSpec]) -> str:
    """将规范切分树结构翻译为直观的中文版式名称。"""
    if isinstance(node, int):
        return "单栏叠放布局" if slots[node].is_stack else "单窗口居中布局"
    op, children = node
    m = len(children)
    if op == "LR":
        if (
            m == 2
            and isinstance(children[0], tuple)
            and children[0][0] == "TB"
            and len(children[0][1]) == 2
            and isinstance(children[1], tuple)
            and children[1][0] == "TB"
            and len(children[1][1]) == 2
        ):
            return "田字四宫格布局"
        if m == 2:
            left_sub = isinstance(children[0], tuple)
            right_sub = isinstance(children[1], tuple)
            if not left_sub and right_sub:
                return "左主右叠分栏布局"
            if left_sub and not right_sub:
                return "左叠右主分栏布局"
            if not left_sub and not right_sub:
                return "左右双栏并排布局"
            return "左右双列复合布局"
        if m == 3:
            return "左中右三栏布局"
        return f"横向 {m} 栏并排布局"
    if m == 2 and all(isinstance(c, int) for c in children):
        return "上下双行堆叠布局"
    return f"纵向 {m} 行切分布局"


def _position_label(rect: Rect, usable_rect: Rect) -> str:
    """描述窗口相对可用工作区的方位（如左上、左侧、居中、右侧等）。"""
    if usable_rect.width <= 0 or usable_rect.height <= 0:
        return "原位"
    cx = (rect.x + rect.width * 0.5 - usable_rect.x) / float(usable_rect.width)
    cy = (rect.y + rect.height * 0.5 - usable_rect.y) / float(usable_rect.height)
    h_tag = "左" if cx < 0.42 else ("右" if cx > 0.58 else "中")
    v_tag = "上" if cy < 0.42 else ("下" if cy > 0.58 else "中")
    if h_tag == "中" and v_tag == "中":
        return "居中"
    if v_tag == "中":
        return f"{h_tag}侧"
    if h_tag == "中":
        return f"{v_tag}方"
    return f"{h_tag}{v_tag}"


def _build_explanation(
    node: TreeNode | None,
    slots: Sequence[_SlotSpec],
    placements: Sequence[WindowPlacement],
    usable_rect: Rect,
    relaxation_level: int,
    stack_groups: Sequence[tuple[int, ...]],
) -> str:
    """生成面向用户的中文排布解释（涵盖版式结构、主角方位与松弛等级）。"""
    shape_desc = "原位保留布局" if node is None else _describe_tree_shape(node, slots)

    primaries = [p for p in placements if p.role is WindowRole.PRIMARY and not p.unplaced]
    if primaries:
        pri = primaries[0]
        pos = _position_label(pri.rect, usable_rect)
        pri_desc = f"主角 {pri.app_id} 位于{pos}（{pri.rect.width}×{pri.rect.height}）"
    else:
        placed_list = [p for p in placements if not p.unplaced]
        if placed_list:
            lead = placed_list[0]
            pri_desc = f"主窗口 {lead.app_id} 尺寸 {lead.rect.width}×{lead.rect.height}"
        else:
            pri_desc = "无窗口被移动"

    hwnd_to_app = {p.hwnd: p.app_id for p in placements}
    if relaxation_level == 0:
        relax_desc = "满足常规档位约束（松弛 0 级）"
    elif relaxation_level == 1:
        relax_desc = "已放宽软门槛适配工作区（松弛 1 级）"
    elif relaxation_level == 2:
        grouped_names = ["/".join(hwnd_to_app.get(h, str(h)) for h in grp) for grp in stack_groups]
        joined = "、".join(grouped_names) if grouped_names else "低权重窗口"
        relax_desc = f"空间不足，已将 {joined} 并入叠放格（松弛 2 级）"
    else:
        unplaced_names = [p.app_id for p in placements if p.unplaced]
        joined = "、".join(unplaced_names) if unplaced_names else "部分窗口"
        relax_desc = f"空间受限，{joined} 保持原位未排布（松弛 3 级）"

    return f"{shape_desc}；{pri_desc}；{relax_desc}。"


def _has_hard_violation(
    placements: Sequence[WindowPlacement],
    win_map: dict[int, ArrangeWindowInput],
    slot_min_map: dict[int, tuple[int, int]],
    work_area: Rect,
    obstacles: Sequence[Rect],
    stack_groups: Sequence[tuple[int, ...]],
) -> bool:
    """内部安全网断言：检查候选方案是否存在任何 M1 硬约束违例。"""
    stack_peer_map: dict[int, set[int]] = {}
    for grp in stack_groups:
        grp_set = set(grp)
        for h in grp:
            stack_peer_map[h] = grp_set

    active = [p for p in placements if not p.unplaced]
    for p in active:
        inp = win_map[p.hwnd]
        if inp.pinned:
            continue
        if not rect_contains(work_area, p.rect):
            return True
        req_w, req_h = slot_min_map.get(p.hwnd, inp.envelope.min_size)
        if p.rect.width < req_w or p.rect.height < req_h:
            return True
        for obs in obstacles:
            if rects_overlap(p.rect, obs):
                return True

    for i in range(len(active)):
        pa = active[i]
        for j in range(i + 1, len(active)):
            pb = active[j]
            if win_map[pa.hwnd].pinned and win_map[pb.hwnd].pinned:
                continue
            if pb.hwnd in stack_peer_map.get(pa.hwnd, set()):
                continue
            if rects_overlap(pa.rect, pb.rect):
                return True
    return False
