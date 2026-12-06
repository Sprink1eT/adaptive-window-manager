"""多窗口布局 12 项归一化代价函数（对应方案 §9.3 + 任务 42 可学习遮挡项）。

本模块严格保持纯 Python，不依赖任何 Windows API、OpenCV 或 PySide6，
确保跨平台确定性回归测试与偏好学习层（历史重放权重拟合）可直接复用。

设计约定：
- ``shortfall`` .. ``stability`` 与 ``overlap`` 共 11 项惩罚均归一化到闭区间 ``[0.0, 1.0]``，
  数值越小表示布局越优；
- ``preference`` 项归一化到闭区间 ``[-1.0, 0.0]``，命中历史偏好侧边或场景记忆时为负值（减分奖励）；
- ``cost_breakdown`` 保存**未乘权重**的归一化特征值 ``phi_k``，便于偏好学习层直接按
  ``w <- w + eta * (phi_skipped - phi_chosen)`` 更新权重，同时“为什么这样排”面板可直观展示。
"""

from __future__ import annotations

import math
from collections.abc import Sequence

from wm.arrange.geom import (
    center_distance,
    clamp,
    free_space_continuity,
    inset_rect,
    intersection_area,
    largest_free_rect,
    rect_center,
    shared_edge_alignment_rate,
)
from wm.types import (
    ArrangeRequest,
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    InteractionMode,
    Rect,
    SizeEnvelope,
    SizeTier,
    WindowPlacement,
    WindowRole,
)

# 对数长宽比偏差的归一化分母：ln(2) ≈ 0.693，即长宽比偏离 2 倍时惩罚达到上限 1.0
_MAX_LOG_ASPECT_ERR = math.log(2.0)

# 贴边容差（物理像素）：允许对齐取整（round8）产生的细微缝隙仍视为贴靠边缘
_EDGE_DOCK_TOLERANCE_PX = 8


def harmonious_ratio(width_96: float) -> float:
    """计算能力 A 定义的协调长宽比 ``r = width / height``（输入为 96 DPI 等效宽度）。

    为什么复刻这一纯数学公式而不从 ``wm.tier_probe`` 导入：
    ``wm.arrange`` 核心包要求零外部重依赖（不拉入 ``cv2`` 或 Windows 模块），
    保持与 ``tier_probe.harmonious_ratio`` 完全一致的分段线性公式即可。
    """
    if width_96 <= 800.0:
        return 0.707
    if width_96 >= 1440.0:
        return 1.6
    return 0.707 + (width_96 - 800.0) / 640.0 * (1.6 - 0.707)


def preferred_tier_index(envelope: SizeEnvelope, role: WindowRole) -> int:
    """根据角色与档位数返回窗口的“偏好档”索引。

    - 背景窗口（``AMBIENT``）只需最小可用档（索引 0）；
    - 单档包络只能取索引 0；
    - 两档包络取第 1 档（0 为硬最小档，1 为舒适档）；
    - 三档及以上包络（如 ``1280 / 1600 / 2000`` 或 ``compact / viewport / saturation``）
      取中间标准档，最高档作为饱和上限由 ``growth`` 项温和激励。
    """
    n = len(envelope.tiers)
    if n <= 1 or role is WindowRole.AMBIENT:
        return 0
    if n == 2:
        return 1
    return min(n - 2, max(1, n // 2))


def target_aspect_ratio(envelope: SizeEnvelope, width: int, tier: SizeTier | None) -> float | None:
    """推导窗口在指定宽度下的目标长宽比 ``width / height``；无硬比例要求时返回 ``None``。"""
    if envelope.aspect_ratio is not None and envelope.aspect_ratio > 0.0:
        return envelope.aspect_ratio
    if envelope.height_rule is HeightRule.ASPECT:
        scale = max(envelope.dpi, 1) / 96.0
        return harmonious_ratio(width / scale)
    if envelope.height_rule in (HeightRule.FIXED, HeightRule.BOUND) and tier is not None:
        ref_h = tier.min_height if tier.min_height > 0 else max(1, envelope.min_size[1])
        return max(1, tier.width) / float(ref_h)
    if envelope.source is EnvelopeSource.ESTIMATED and tier is not None and tier.min_height > 0:
        return max(1, tier.width) / float(tier.min_height)
    return None


def _preferred_area(envelope: SizeEnvelope, role: WindowRole, area_height: int) -> float:
    """计算窗口达到偏好档时的参考面积（物理像素平方）。"""
    max_h_bound = max(1, area_height)
    if not envelope.tiers:
        w = max(1, envelope.min_size[0])
        h = min(max_h_bound, max(1, envelope.min_size[1]))
        return float(w * h)

    idx = preferred_tier_index(envelope, role)
    tier = envelope.tiers[idx]
    pref_w = max(1, envelope.min_size[0], tier.width)
    lo_h = max(1, envelope.min_size[1], tier.min_height)
    hi_h = max(lo_h, min(tier.max_height, max_h_bound))

    ratio = target_aspect_ratio(envelope, pref_w, tier)
    if ratio is not None and ratio > 0.0:
        ideal_h = round(pref_w / ratio)
        pref_h = int(clamp(float(ideal_h), float(lo_h), float(hi_h)))
    else:
        # 自由滚动型内容只要达到该档最小高度即视为满足偏好档
        pref_h = lo_h
    return float(max(1, pref_w * pref_h))


def _saturation_area(envelope: SizeEnvelope, area_rect: Rect) -> float:
    """计算窗口的饱和目标面积（供 ``growth`` 代价项衡量成长空间）。"""
    max_w_bound = max(1, area_rect.width)
    max_h_bound = max(1, area_rect.height)

    if envelope.saturation_width is not None and envelope.saturation_width > 0:
        sat_w = envelope.saturation_width
    elif envelope.tiers:
        sat_w = envelope.tiers[-1].width
    else:
        sat_w = envelope.min_size[0]
    sat_w = min(max_w_bound, max(1, envelope.min_size[0], sat_w))

    last_tier = envelope.tiers[-1] if envelope.tiers else None
    lo_h = max(1, envelope.min_size[1], last_tier.min_height if last_tier is not None else 1)
    tier_max_h = last_tier.max_height if last_tier is not None else max_h_bound
    hi_h = max(lo_h, min(tier_max_h, max_h_bound))

    if envelope.height_rule is HeightRule.FREE and envelope.aspect_ratio is None:
        # 终端、代码流等伴随窗口“高度越高越好”，饱和高度取工作区与档位上限的较小值
        sat_h = hi_h
    else:
        ratio = target_aspect_ratio(envelope, sat_w, last_tier)
        if ratio is not None and ratio > 0.0:
            sat_h = int(clamp(float(round(sat_w / ratio)), float(lo_h), float(hi_h)))
        else:
            sat_h = hi_h
    return float(max(1, sat_w * sat_h))


def _resolve_effective_area(request: ArrangeRequest, effective_area: Rect | None) -> Rect:
    """若调用方未显式传入可用工作区，则按障碍物与锁定窗口自动推导。"""
    if effective_area is not None:
        return effective_area
    pinned_rects = tuple(w.current_rect for w in request.windows if w.pinned)
    all_obstacles = (*request.obstacles, *pinned_rects)
    if all_obstacles:
        return largest_free_rect(request.work_area, all_obstacles, margin=request.margin)
    return inset_rect(request.work_area, request.margin)


def _stack_counts(placements: Sequence[WindowPlacement]) -> dict[tuple[int, int, int, int], int]:
    """统计每个叠放格矩形内共享的窗口数量，用于在面积评估时反映共享折损。"""
    counts: dict[tuple[int, int, int, int], int] = {}
    for p in placements:
        if p.stacked and not p.unplaced:
            key = (p.rect.x, p.rect.y, p.rect.width, p.rect.height)
            counts[key] = counts.get(key, 0) + 1
    return counts


def _compute_shortfall(
    movable_pairs: Sequence[tuple[WindowPlacement, ArrangeWindowInput | None]],
    area_rect: Rect,
    stack_map: dict[tuple[int, int, int, int], int],
) -> float:
    """1. shortfall：面积低于偏好档的加权平方惩罚。"""
    if not movable_pairs:
        return 0.0
    weighted_sum = 0.0
    total_weight = 0.0
    for p, inp in movable_pairs:
        w = max(0.05, inp.weight if inp is not None else 0.5)
        total_weight += w
        if p.unplaced or p.rect.width <= 0 or p.rect.height <= 0:
            deficit = 1.0
        elif inp is not None:
            pref = _preferred_area(inp.envelope, p.role, area_rect.height)
            actual = float(p.rect.width * p.rect.height)
            if p.stacked:
                key = (p.rect.x, p.rect.y, p.rect.width, p.rect.height)
                actual /= float(max(1, stack_map.get(key, 2)))
            deficit = clamp((pref - actual) / pref, 0.0, 1.0)
        else:
            deficit = 0.0
        weighted_sum += w * (deficit * deficit)
    return clamp(weighted_sum / total_weight, 0.0, 1.0) if total_weight > 0.0 else 0.0


def _compute_growth(
    movable_pairs: Sequence[tuple[WindowPlacement, ArrangeWindowInput | None]],
    area_rect: Rect,
    stack_map: dict[tuple[int, int, int, int], int],
) -> float:
    """2. growth：距饱和面积的差距（仅统计主角 PRIMARY 与伴随 COMPANION）。"""
    weighted_sum = 0.0
    total_weight = 0.0
    for p, inp in movable_pairs:
        if p.role not in (WindowRole.PRIMARY, WindowRole.COMPANION):
            continue
        w = max(0.05, inp.weight if inp is not None else 0.7)
        total_weight += w
        if p.unplaced or p.rect.width <= 0 or p.rect.height <= 0:
            gap_ratio = 1.0
        elif inp is not None:
            sat = _saturation_area(inp.envelope, area_rect)
            actual = float(p.rect.width * p.rect.height)
            if p.stacked:
                key = (p.rect.x, p.rect.y, p.rect.width, p.rect.height)
                actual /= float(max(1, stack_map.get(key, 2)))
            gap_ratio = clamp(1.0 - actual / sat, 0.0, 1.0)
        else:
            gap_ratio = 0.0
        weighted_sum += w * gap_ratio
    if total_weight <= 0.0:
        return 0.0
    return clamp(weighted_sum / total_weight, 0.0, 1.0)


def _compute_role_order(placements: Sequence[WindowPlacement]) -> float:
    """3. role_order：主角面积不是所有非背景窗口里最大时的惩罚。"""
    primaries = [p for p in placements if p.role is WindowRole.PRIMARY]
    if not primaries:
        return 0.0
    others = [
        p
        for p in placements
        if p.role not in (WindowRole.PRIMARY, WindowRole.AMBIENT, WindowRole.EXCLUDED)
        and not p.unplaced
        and p.rect.width > 0
        and p.rect.height > 0
    ]
    if not others:
        # 若主角本身未能放置而无其他非背景窗口，记满分惩罚
        if any(p.unplaced for p in primaries):
            return 1.0
        return 0.0

    pri_area = max(
        (0 if p.unplaced else max(0, p.rect.width) * max(0, p.rect.height)) for p in primaries
    )
    max_other_area = max(p.rect.width * p.rect.height for p in others)
    if pri_area >= max_other_area or max_other_area <= 0:
        return 0.0
    # 一旦主角严格小于伴随/参考窗口，施加基础阶跃 + 比例惩罚，确保主角优先拿到余量
    ratio_diff = (max_other_area - pri_area) / float(max_other_area)
    return clamp(0.25 + 0.75 * ratio_diff, 0.0, 1.0)


def _compute_aspect(
    movable_pairs: Sequence[tuple[WindowPlacement, ArrangeWindowInput | None]],
) -> float:
    """4. aspect：各已放置窗口实际长宽比与目标长宽比的对数偏差均值。"""
    errors: list[float] = []
    for p, inp in movable_pairs:
        if p.unplaced or p.rect.width <= 0 or p.rect.height <= 0 or inp is None:
            continue
        env = inp.envelope
        tier: SizeTier | None = None
        if env.tiers:
            idx = int(clamp(float(max(0, p.tier_index)), 0.0, float(len(env.tiers) - 1)))
            tier = env.tiers[idx]

        actual_r = p.rect.width / float(p.rect.height)
        ratio = target_aspect_ratio(env, p.rect.width, tier)
        if ratio is not None and ratio > 0.0:
            log_err = abs(math.log(actual_r / ratio))
            errors.append(clamp(log_err / _MAX_LOG_ASPECT_ERR, 0.0, 1.0))
        elif tier is not None:
            # 自由高度窗口在 [min_height, max_height] 内不计比例惩罚；越界时计算边界对数差
            if p.rect.height < tier.min_height and tier.min_height > 0:
                bound_r = p.rect.width / float(tier.min_height)
                errors.append(
                    clamp(abs(math.log(actual_r / bound_r)) / _MAX_LOG_ASPECT_ERR, 0.0, 1.0)
                )
            elif tier.max_height > 0 and p.rect.height > tier.max_height:
                bound_r = p.rect.width / float(tier.max_height)
                errors.append(
                    clamp(abs(math.log(actual_r / bound_r)) / _MAX_LOG_ASPECT_ERR, 0.0, 1.0)
                )
            else:
                errors.append(0.0)
    if not errors:
        return 0.0
    return clamp(sum(errors) / len(errors), 0.0, 1.0)


def _compute_eccentricity(placements: Sequence[WindowPlacement], work_area: Rect) -> float:
    """5. eccentricity：主角几何中心偏离屏幕中心的水平归一化距离。"""
    primaries = [p for p in placements if p.role is WindowRole.PRIMARY]
    if not primaries:
        return 0.0
    half_w = max(1.0, work_area.width / 2.0)
    work_cx, _ = rect_center(work_area)
    penalties: list[float] = []
    for p in primaries:
        if p.unplaced or p.rect.width <= 0 or p.rect.height <= 0:
            penalties.append(1.0)
        else:
            cx, _ = rect_center(p.rect)
            penalties.append(clamp(abs(cx - work_cx) / half_w, 0.0, 1.0))
    return clamp(sum(penalties) / len(penalties), 0.0, 1.0)


def _compute_adjacency(
    placements: Sequence[WindowPlacement],
    associations: dict[tuple[str, str], float],
    diag: float,
) -> float:
    """6. adjacency：高频切换关联窗口对之间的归一化中心距离加权均值。"""
    if not associations or len(placements) < 2:
        return 0.0
    weighted_dist = 0.0
    total_assoc = 0.0
    n = len(placements)
    for i in range(n):
        pa = placements[i]
        for j in range(i + 1, n):
            pb = placements[j]
            if pa.app_id == pb.app_id:
                assoc = associations.get((pa.app_id, pb.app_id), 0.0)
            else:
                assoc = max(
                    associations.get((pa.app_id, pb.app_id), 0.0),
                    associations.get((pb.app_id, pa.app_id), 0.0),
                )
            if assoc <= 0.0:
                continue
            assoc_clamped = clamp(assoc, 0.0, 1.0)
            total_assoc += assoc_clamped
            if pa.unplaced or pb.unplaced:
                dist_norm = 1.0
            else:
                dist_norm = clamp(center_distance(pa.rect, pb.rect) / diag, 0.0, 1.0)
            weighted_dist += assoc_clamped * dist_norm
    if total_assoc <= 0.0:
        return 0.0
    return clamp(weighted_dist / total_assoc, 0.0, 1.0)


def _compute_edge_dock(
    movable_pairs: Sequence[tuple[WindowPlacement, ArrangeWindowInput | None]],
    area_rect: Rect,
) -> float:
    """8. edge_dock：背景（AMBIENT）窗口未贴靠可用区边缘或角落的惩罚。

    宽屏桌面上左右侧贴边对视觉干扰最小，角落贴靠最佳（代价为 0），
    若被夹在多栏中间列则会受到显著水平偏离惩罚。
    """
    ambients = [
        p
        for p, _ in movable_pairs
        if p.role is WindowRole.AMBIENT
        and not p.unplaced
        and p.rect.width > 0
        and p.rect.height > 0
    ]
    if not ambients or area_rect.width <= 0 or area_rect.height <= 0:
        return 0.0

    half_w = max(1.0, area_rect.width / 2.0)
    half_h = max(1.0, area_rect.height / 2.0)
    area_right = area_rect.x + area_rect.width
    area_bottom = area_rect.y + area_rect.height

    total_pen = 0.0
    for p in ambients:
        d_left = abs(p.rect.x - area_rect.x)
        d_right = abs(area_right - (p.rect.x + p.rect.width))
        d_top = abs(p.rect.y - area_rect.y)
        d_bottom = abs(area_bottom - (p.rect.y + p.rect.height))

        h_dist = min(d_left, d_right)
        v_dist = min(d_top, d_bottom)
        h_pen = 0.0 if h_dist <= _EDGE_DOCK_TOLERANCE_PX else clamp(h_dist / half_w, 0.0, 1.0)
        v_pen = 0.0 if v_dist <= _EDGE_DOCK_TOLERANCE_PX else clamp(v_dist / half_h, 0.0, 1.0)
        total_pen += 0.7 * h_pen + 0.3 * v_pen
    return clamp(total_pen / len(ambients), 0.0, 1.0)


# 稳定性归一化尺度：位移只要达到屏幕对角线的 1/4 即视为"完全不稳定"（代价 1.0）。
# 原先按整条对角线归一化，几十像素的位移只贡献 0.01 量级的代价，被其他项轻易压过，
# 导致增删背景窗口时求解器为了微小的比例收益而重排整屏（原则 4 稳定优先形同虚设）。
STABILITY_DIAG_FRACTION = 0.25


def _rect_shift_norm(a: Rect, b: Rect, diag: float) -> float:
    """计算两个矩形中心位移与尺寸变化之和相对稳定性尺度的归一化比例。"""
    c_shift = center_distance(a, b)
    s_shift = 0.5 * (abs(a.width - b.width) + abs(a.height - b.height))
    return (c_shift + s_shift) / (diag * STABILITY_DIAG_FRACTION)


def _compute_stability(
    placements: Sequence[WindowPlacement],
    win_map: dict[int, ArrangeWindowInput],
    previous_rects: dict[int, Rect],
    diag: float,
) -> float:
    """10. stability：相比上次排布或近期手动调整位置的位移惩罚（recently_moved ×10）。"""
    if not placements:
        return 0.0
    total = 0.0
    for p in placements:
        if p.unplaced:
            continue
        inp = win_map.get(p.hwnd)
        if inp is not None and inp.pinned:
            continue
        recently_moved = inp.recently_moved if inp is not None else False
        if p.hwnd in previous_rects:
            ref = previous_rects[p.hwnd]
            mult = 10.0 if recently_moved else 1.0
            total += clamp(mult * _rect_shift_norm(p.rect, ref, diag), 0.0, 1.0)
        elif recently_moved and inp is not None:
            # 即使尚无上次排布记录，用户 30 秒内手动拖放过的窗口也以当前位置为基准施加 ×10 保护
            ref = inp.current_rect
            total += clamp(10.0 * _rect_shift_norm(p.rect, ref, diag), 0.0, 1.0)
    return clamp(total / len(placements), 0.0, 1.0)


def _side_match_score(rect: Rect, side: str, area_rect: Rect) -> float:
    """评估窗口水平位置与偏好侧边（left / center / right）的契合度，范围 ``[0.0, 1.0]``。"""
    if area_rect.width <= 0:
        return 0.0
    cx, _ = rect_center(rect)
    rel_x = (cx - area_rect.x) / float(area_rect.width)
    key = side.strip().lower()
    if key == "left":
        if rel_x <= 0.42:
            return 1.0
        if rel_x < 0.50:
            return clamp((0.50 - rel_x) / 0.08, 0.0, 1.0)
        return 0.0
    if key == "right":
        if rel_x >= 0.58:
            return 1.0
        if rel_x > 0.50:
            return clamp((rel_x - 0.50) / 0.08, 0.0, 1.0)
        return 0.0
    if key == "center":
        dist = abs(rel_x - 0.50)
        if dist <= 0.12:
            return 1.0
        if dist < 0.30:
            return clamp(1.0 - (dist - 0.12) / 0.18, 0.0, 1.0)
        return 0.0
    return 0.0


def _scene_match_score(actual: Rect, expected: Rect, diag: float) -> float:
    """结合交并比（IoU）与中心接近度评估与历史场景记忆矩形的一致性，范围 ``[0.0, 1.0]``。"""
    if actual.width <= 0 or actual.height <= 0 or expected.width <= 0 or expected.height <= 0:
        return 0.0
    inter = intersection_area(actual, expected)
    union = actual.width * actual.height + expected.width * expected.height - inter
    iou = inter / float(union) if union > 0 else 0.0
    prox = clamp(1.0 - center_distance(actual, expected) / max(1.0, 0.30 * diag), 0.0, 1.0)
    return clamp(0.7 * iou + 0.3 * prox, 0.0, 1.0)


def _compute_preference(
    placements: Sequence[WindowPlacement],
    preferred_sides: dict[str, str],
    scene_rects: dict[str, Rect],
    area_rect: Rect,
    diag: float,
) -> float:
    """11. preference：命中偏好侧边或场景记忆时返回负代价（减分奖励），范围 ``[-1.0, 0.0]``。"""
    if not preferred_sides and not scene_rects:
        return 0.0

    side_scores: list[float] = []
    scene_scores: list[float] = []
    for p in placements:
        if p.unplaced or p.rect.width <= 0 or p.rect.height <= 0:
            continue
        if p.app_id in preferred_sides:
            side_scores.append(_side_match_score(p.rect, preferred_sides[p.app_id], area_rect))
        if p.app_id in scene_rects:
            scene_scores.append(_scene_match_score(p.rect, scene_rects[p.app_id], diag))

    if side_scores and scene_scores:
        side_mean = sum(side_scores) / len(side_scores)
        scene_mean = sum(scene_scores) / len(scene_scores)
        bonus = 0.4 * side_mean + 0.6 * scene_mean
    elif side_scores:
        bonus = sum(side_scores) / len(side_scores)
    elif scene_scores:
        bonus = sum(scene_scores) / len(scene_scores)
    else:
        return 0.0
    return -clamp(bonus, 0.0, 1.0)


def is_simultaneous_view_task(windows: Sequence[ArrangeWindowInput]) -> bool:
    """判断当前待排布窗口集合是否属于“需要同时并行观看”的任务场景。

    规则：
    1. 可移动非排除窗口少于 2 个时无需叠放，视为常规平铺；
    2. 含有视频媒体窗口（``ContentShape.MEDIA``，如“视频 + 聊天 / 笔记”）时，
       用户需要一边看视频一边看聊天或参考资料，遮挡会直接打断任务，优先平铺；
    3. 没有主角（``PRIMARY``）窗口时（如全背景小组件），应平铺贴边展示；
    4. 没有任何持续输入（``InteractionMode.TYPING``）且主角不是多栏工作台（``MULTIPANE``）时，
       属于纯阅读/浏览对照场景，优先平铺；
    5. 其余含 ``PRIMARY`` 的编码、写作等专注工作场景返回 ``False``（适合居中叠放）。
    """
    active = [w for w in windows if not w.pinned and w.role is not WindowRole.EXCLUDED]
    if len(active) < 2:
        return True
    if any(w.traits.shape is ContentShape.MEDIA for w in active):
        return True
    primaries = [w for w in active if w.role is WindowRole.PRIMARY]
    if not primaries:
        return True
    has_typing = any(w.traits.interaction is InteractionMode.TYPING for w in active)
    has_multipane_primary = any(p.traits.shape is ContentShape.MULTIPANE for p in primaries)
    return not (has_typing or has_multipane_primary)


def _covered_area_in_rect(target: Rect, occluders: Sequence[Rect]) -> int:
    """用坐标离散化精确计算 ``target`` 内部被 ``occluders`` 并集遮挡的像素面积。"""
    if target.width <= 0 or target.height <= 0 or not occluders:
        return 0
    tx1, ty1 = target.x, target.y
    tx2, ty2 = target.x + target.width, target.y + target.height
    clipped: list[tuple[int, int, int, int]] = []
    xs_set: set[int] = set()
    ys_set: set[int] = set()
    for occ in occluders:
        if occ.width <= 0 or occ.height <= 0:
            continue
        x1 = max(tx1, occ.x)
        y1 = max(ty1, occ.y)
        x2 = min(tx2, occ.x + occ.width)
        y2 = min(ty2, occ.y + occ.height)
        if x1 < x2 and y1 < y2:
            clipped.append((x1, y1, x2, y2))
            xs_set.add(x1)
            xs_set.add(x2)
            ys_set.add(y1)
            ys_set.add(y2)
    if not clipped:
        return 0
    xs = sorted(xs_set)
    ys = sorted(ys_set)
    covered = 0
    for r in range(len(ys) - 1):
        y1, y2 = ys[r], ys[r + 1]
        row_h = y2 - y1
        for c in range(len(xs) - 1):
            x1, x2 = xs[c], xs[c + 1]
            if any(
                rx1 <= x1 and x2 <= rx2 and ry1 <= y1 and y2 <= ry2
                for rx1, ry1, rx2, ry2 in clipped
            ):
                covered += (x2 - x1) * row_h
    return covered


def _compute_overlap(
    movable_pairs: Sequence[tuple[WindowPlacement, ArrangeWindowInput | None]],
    request: ArrangeRequest,
) -> float:
    """12. overlap：叠放/重叠造成的遮挡惩罚，范围 ``[0.0, 1.0]``。

    平铺布局无任何窗口重叠，``overlap`` 恒为 ``0.0``；
    允许叠放时按前→后 Z 序（主角最前，其余按权重降序）计算后方窗口的平均被遮挡比例，
    并结合任务类型调节：
    - 并行观看场景（如视频+聊天）：全额计入遮挡比例（``1.0 * raw_occ``），使默认优先平铺；
    - 专注工作场景（如编码/写作）：露出可点击边缘的错开叠放按温和系数（``0.35 * raw_occ``）计入，
      完全同矩形覆盖按较高系数（``0.80 * raw_occ``）计入，同时保留足够梯度供 ``wm.learn`` 学习。
    """
    placed = [
        (p, inp)
        for p, inp in movable_pairs
        if not p.unplaced and p.rect.width > 0 and p.rect.height > 0
    ]
    if len(placed) < 2:
        return 0.0

    ordered = sorted(
        placed,
        key=lambda item: (
            0 if item[0].role is WindowRole.PRIMARY else 1,
            -(item[1].weight if item[1] is not None else 0.5),
            item[0].hwnd,
        ),
    )
    front_rects: list[Rect] = [ordered[0][0].rect]
    occ_ratios: list[float] = []
    for p, _ in ordered[1:]:
        area = p.rect.width * p.rect.height
        covered = _covered_area_in_rect(p.rect, front_rects)
        occ_ratios.append(clamp(covered / float(max(1, area)), 0.0, 1.0))
        front_rects.append(p.rect)

    raw_occ = sum(occ_ratios) / float(len(occ_ratios))
    if raw_occ <= 0.0:
        return 0.0

    if is_simultaneous_view_task(request.windows):
        factor = 1.0
    elif all(r < 0.995 for r in occ_ratios):
        # 居中错开叠放且每个后景窗口均露出可点击边缘
        factor = 0.20
    else:
        # 完全重合的共享叠放格（后景窗口无外露边缘）
        factor = 0.80
    return clamp(factor * raw_occ, 0.0, 1.0)


def evaluate_candidate(
    placements: Sequence[WindowPlacement],
    request: ArrangeRequest,
    effective_area: Rect | None = None,
) -> tuple[float, dict[str, float]]:
    """计算单个候选布局的总代价及 12 项归一化代价明细。

    Args:
        placements: 候选布局中所有窗口的放置结果。为空序列时返回 ``(0.0, {})``。
        request: 对应的完整排布请求（含权重、角色、关联度、工作区等）。
        effective_area: 可选的扣除边距与障碍物后的最大可用空闲矩形；
            未提供时自动按 ``request.work_area``、``request.obstacles`` 与 ``pinned`` 窗口推导。

    Returns:
        二元组 ``(total_cost, cost_breakdown)``：
        - ``total_cost``：按 ``request.weights`` 加权求和后的总代价，越小越优；
        - ``cost_breakdown``：12 项未加权的归一化代价字典，键名与 ``ArrangeWeights`` 一致。
    """
    if not placements:
        return 0.0, {}

    area_rect = _resolve_effective_area(request, effective_area)
    win_map: dict[int, ArrangeWindowInput] = {w.hwnd: w for w in request.windows}
    movable_pairs: list[tuple[WindowPlacement, ArrangeWindowInput | None]] = [
        (p, win_map.get(p.hwnd))
        for p in placements
        if not (p.hwnd in win_map and win_map[p.hwnd].pinned)
    ]
    stack_map = _stack_counts(placements)
    diag = max(1.0, math.hypot(request.work_area.width, request.work_area.height))

    # 提取非锁定已放置窗口的去重矩形（叠放格共享同一矩形只计一次）用于空白连续度计算
    seen_movable_keys: set[tuple[int, int, int, int]] = set()
    movable_placed_rects: list[Rect] = []
    for p, _ in movable_pairs:
        if p.unplaced or p.rect.width <= 0 or p.rect.height <= 0:
            continue
        rkey = (p.rect.x, p.rect.y, p.rect.width, p.rect.height)
        if rkey not in seen_movable_keys:
            seen_movable_keys.add(rkey)
            movable_placed_rects.append(p.rect)

    # 提取全部已放置窗口的去重矩形（含 pinned）用于共边对齐率评估
    seen_all_keys: set[tuple[int, int, int, int]] = set()
    all_placed_rects: list[Rect] = []
    for p in placements:
        if p.unplaced or p.rect.width <= 0 or p.rect.height <= 0:
            continue
        rkey = (p.rect.x, p.rect.y, p.rect.width, p.rect.height)
        if rkey not in seen_all_keys:
            seen_all_keys.add(rkey)
            all_placed_rects.append(p.rect)

    shortfall = _compute_shortfall(movable_pairs, area_rect, stack_map)
    growth = _compute_growth(movable_pairs, area_rect, stack_map)
    role_order = _compute_role_order(placements)
    aspect = _compute_aspect(movable_pairs)
    eccentricity = _compute_eccentricity(placements, request.work_area)
    adjacency = _compute_adjacency(placements, request.associations, diag)
    active_movable = [
        p for p, _ in movable_pairs if not p.unplaced and p.rect.width > 0 and p.rect.height > 0
    ]
    if len(active_movable) >= 2 and all(p.stacked for p in active_movable):
        # 居中叠放模式下所有可移动窗口聚合成单一中心簇，无切分碎缝，对称四周留白不计碎片惩罚
        free_space = 0.0
    else:
        free_space = clamp(1.0 - free_space_continuity(area_rect, movable_placed_rects), 0.0, 1.0)
    edge_dock = _compute_edge_dock(movable_pairs, area_rect)
    alignment = clamp(
        1.0 - shared_edge_alignment_rate(all_placed_rects, gap=request.gap, tolerance=4),
        0.0,
        1.0,
    )
    stability = _compute_stability(placements, win_map, request.previous_rects, diag)
    preference = _compute_preference(
        placements,
        request.preferred_sides,
        request.scene_rects,
        area_rect,
        diag,
    )
    overlap = _compute_overlap(movable_pairs, request)

    breakdown: dict[str, float] = {
        "shortfall": shortfall,
        "growth": growth,
        "role_order": role_order,
        "aspect": aspect,
        "eccentricity": eccentricity,
        "adjacency": adjacency,
        "free_space": free_space,
        "edge_dock": edge_dock,
        "alignment": alignment,
        "stability": stability,
        "preference": preference,
        "overlap": overlap,
    }

    w = request.weights
    total_cost = (
        w.shortfall * shortfall
        + w.growth * growth
        + w.role_order * role_order
        + w.aspect * aspect
        + w.eccentricity * eccentricity
        + w.adjacency * adjacency
        + w.free_space * free_space
        + w.edge_dock * edge_dock
        + w.alignment * alignment
        + w.stability * stability
        + w.preference * preference
        + w.overlap * overlap
    )
    return total_cost, breakdown
