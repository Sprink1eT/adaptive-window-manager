"""多窗口排布量化评估指标模块（对应方案 §12 M1–M10）。

本模块严格保持纯 Python，不依赖任何 Windows API 或 PySide6，
用于在跨平台 CI 与离线基准脚本中对候选布局进行可复现的量化评测。
"""

from __future__ import annotations

import math
from collections.abc import Collection, Sequence
from dataclasses import dataclass

from wm.arrange.geom import (
    center_distance,
    clamp,
    rect_contains,
    rects_overlap,
    shared_edge_alignment_rate,
)
from wm.arrange.geom import (
    free_space_continuity as geom_free_space_continuity,
)
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWindowInput,
    HeightRule,
    LayoutCandidate,
    Rect,
    SizeEnvelope,
    WindowPlacement,
    WindowRole,
)


@dataclass(frozen=True)
class ScenarioMetrics:
    """单个排布场景的量化评估指标（对应方案 §12 M1–M10）。

    Attributes:
        hard_violations: M1 硬约束违例数（低于最小档、非法重叠或超出工作区）。
        preferred_tier_rate: M2 按权重加权的偏好档满足率（0.0–1.0）。
        space_utilization: M3 窗口覆盖总面积占工作区面积比例（0.0–1.0）。
        free_space_continuity: M4 空白连续度（最大空闲矩形面积 / 总空闲面积）。
        primary_area_share: M5 主角面积占所有非背景窗口总面积的比例。
        aspect_deviation: M6 所有窗口对数长宽比偏差的均值。
        edge_alignment_rate: M7 相邻窗口共边对齐率（误差 ≤ 4 px）。
        stability_shift_px: M8 相比参考布局的平均中心位移（物理像素）。
        solve_ms: M10 求解器单次耗时（毫秒）。
    """

    hard_violations: int = 0
    preferred_tier_rate: float = 0.0
    space_utilization: float = 0.0
    free_space_continuity: float = 1.0
    primary_area_share: float = 0.0
    aspect_deviation: float = 0.0
    edge_alignment_rate: float = 1.0
    stability_shift_px: float = 0.0
    solve_ms: float = 0.0


@dataclass(frozen=True)
class ScenarioReport:
    """单个基准场景的完整评测记录。"""

    name: str
    title: str
    window_count: int
    candidate_count: int
    relaxation_level: int | None
    metrics: ScenarioMetrics
    deterministic: bool
    p95_solve_ms: float
    passed_expectations: bool = True
    expectation_notes: tuple[str, ...] = ()


@dataclass(frozen=True)
class BenchmarkReport:
    """跨多个场景的基准聚合报告（覆盖 M1–M10 汇总）。"""

    scenarios: tuple[ScenarioReport, ...]
    total_scenarios: int
    solved_scenarios: int
    total_hard_violations: int
    mean_preferred_tier_rate: float
    mean_space_utilization: float
    mean_free_space_continuity: float
    mean_primary_area_share: float
    mean_aspect_deviation: float
    mean_edge_alignment_rate: float
    stability_shift_px: float | None
    determinism_rate: float
    p95_solve_ms: float


def _placed_windows(candidate: LayoutCandidate) -> list[WindowPlacement]:
    """筛选出已实际参与排布（未标记 unplaced）的窗口放置项。"""
    return [p for p in candidate.placements if not p.unplaced]


def _allowed_overlap_pairs(candidate: LayoutCandidate) -> set[tuple[int, int]]:
    """收集叠放格内允许有意重叠的窗口句柄对（有序二元组）。"""
    allowed: set[tuple[int, int]] = set()
    for group in candidate.stack_groups:
        for i in range(len(group)):
            for j in range(i + 1, len(group)):
                a, b = group[i], group[j]
                allowed.add((min(a, b), max(a, b)))

    # 兜底：若求解器标记了 stacked=True 且给出完全相同矩形，也视为合法叠放
    stacked = [p for p in candidate.placements if p.stacked and not p.unplaced]
    for i in range(len(stacked)):
        for j in range(i + 1, len(stacked)):
            if stacked[i].rect == stacked[j].rect:
                a, b = stacked[i].hwnd, stacked[j].hwnd
                allowed.add((min(a, b), max(a, b)))
    return allowed


def _min_allowed_size(
    win_input: ArrangeWindowInput,
    relaxation_level: int,
) -> tuple[int, int]:
    """计算窗口在当前松弛等级下的最小合法宽高（物理像素）。

    方案 §9.4 约定：不塌缩的最小宽度档永不放宽；第 1 级松弛允许放宽高度软门槛，
    但仍不得低于包络/系统声明的绝对最小高度。
    """
    env = win_input.envelope
    sys_min_w = win_input.window.min_size[0] if win_input.window.min_size is not None else 0
    sys_min_h = win_input.window.min_size[1] if win_input.window.min_size is not None else 0

    tier_min_w = env.tiers[0].width if env.tiers else 0
    tier_min_h = env.tiers[0].min_height if env.tiers else 0

    min_w = max(tier_min_w, env.min_size[0], sys_min_w)
    if relaxation_level >= 1:
        min_h = max(env.min_size[1], sys_min_h)
    else:
        min_h = max(tier_min_h, env.min_size[1], sys_min_h)
    return min_w, min_h


def _union_area_in_bounds(bounds: Rect, rects: Sequence[Rect]) -> int:
    """使用坐标离散化精确计算多个矩形在 ``bounds`` 内的并集面积。

    用于 M3 空间利用率计算：即使存在叠放格重叠矩形，也不会重复计入面积。
    """
    if bounds.width <= 0 or bounds.height <= 0 or not rects:
        return 0

    b_left = bounds.x
    b_top = bounds.y
    b_right = bounds.x + bounds.width
    b_bottom = bounds.y + bounds.height

    clipped: list[tuple[int, int, int, int]] = []
    xs_set: set[int] = set()
    ys_set: set[int] = set()
    for rect in rects:
        if rect.width <= 0 or rect.height <= 0:
            continue
        x1 = max(b_left, rect.x)
        y1 = max(b_top, rect.y)
        x2 = min(b_right, rect.x + rect.width)
        y2 = min(b_bottom, rect.y + rect.height)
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
    total = 0
    for r in range(len(ys) - 1):
        y1, y2 = ys[r], ys[r + 1]
        row_h = y2 - y1
        for c in range(len(xs) - 1):
            x1, x2 = xs[c], xs[c + 1]
            # 只要单元格被任意矩形覆盖即累加一次
            if any(
                rx1 <= x1 and x2 <= rx2 and ry1 <= y1 and y2 <= ry2
                for rx1, ry1, rx2, ry2 in clipped
            ):
                total += (x2 - x1) * row_h
    return total


def _preferred_tier_index(win_input: ArrangeWindowInput) -> int:
    """确定窗口的偏好档位索引。

    背景角色只需最小可用档（索引 0）；其余角色取质量最高档位中的最窄档位，
    以便在方案 §12 M2 中衡量是否满足角色舒适度目标。
    """
    tiers = win_input.envelope.tiers
    if not tiers or win_input.role is WindowRole.AMBIENT:
        return 0
    max_quality = max(t.quality for t in tiers)
    for idx, tier in enumerate(tiers):
        if tier.quality >= max_quality - 1e-9:
            return idx
    return 0


def _target_aspect_ratio(
    envelope: SizeEnvelope,
    tier_index: int,
) -> float | None:
    """推导窗口用于 M6 评估的目标长宽比 ``width / height``。"""
    if envelope.aspect_ratio is not None and envelope.aspect_ratio > 0:
        return envelope.aspect_ratio
    if envelope.height_rule is HeightRule.FREE or not envelope.tiers:
        return None
    idx = min(max(tier_index, 0), len(envelope.tiers) - 1)
    tier = envelope.tiers[idx]
    mid_h = (tier.min_height + tier.max_height) / 2.0
    if tier.width <= 0 or mid_h <= 0:
        return None
    return tier.width / mid_h


def hard_violations(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
) -> int:
    """计算 M1 硬约束违例数。

    统计四类硬违例之和：
    1. 已放置窗口超出工作区或宽高非正；
    2. 已放置窗口尺寸低于最小可用档（不塌缩硬门槛）或系统最小尺寸；
    3. 已放置窗口与障碍物矩形发生正面积重叠；
    4. 非叠放格内的两个已放置窗口发生正面积重叠。
    """
    input_by_hwnd = {w.hwnd: w for w in request.windows}
    placed = _placed_windows(candidate)
    allowed_pairs = _allowed_overlap_pairs(candidate)
    violations = 0

    for p in placed:
        if p.rect.width <= 0 or p.rect.height <= 0 or not rect_contains(request.work_area, p.rect):
            violations += 1

        win_input = input_by_hwnd.get(p.hwnd)
        if win_input is not None:
            min_w, min_h = _min_allowed_size(win_input, candidate.relaxation_level)
            if p.rect.width < min_w or p.rect.height < min_h:
                violations += 1

        for obs in request.obstacles:
            if rects_overlap(p.rect, obs):
                violations += 1

    for i in range(len(placed)):
        for j in range(i + 1, len(placed)):
            a, b = placed[i], placed[j]
            pair = (min(a.hwnd, b.hwnd), max(a.hwnd, b.hwnd))
            if pair in allowed_pairs:
                continue
            if rects_overlap(a.rect, b.rect):
                violations += 1

    return violations


def preferred_tier_rate(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
) -> float:
    """计算 M2 按权重加权的偏好档满足率，范围 ``[0.0, 1.0]``。"""
    if not request.windows:
        return 1.0

    placement_by_hwnd = {p.hwnd: p for p in candidate.placements}
    total_weight = sum(max(0.0, w.weight) for w in request.windows)
    use_equal_weight = total_weight <= 0.0

    satisfied_weight = 0.0
    denom = float(len(request.windows)) if use_equal_weight else total_weight

    for win_input in request.windows:
        weight = 1.0 if use_equal_weight else max(0.0, win_input.weight)
        placement = placement_by_hwnd.get(win_input.hwnd)
        if placement is None or placement.unplaced:
            continue

        tiers = win_input.envelope.tiers
        if not tiers:
            satisfied_weight += weight
            continue

        pref_idx = _preferred_tier_index(win_input)
        pref_tier = tiers[pref_idx]
        min_h = (
            win_input.envelope.min_size[1]
            if candidate.relaxation_level >= 1
            else pref_tier.min_height
        )
        if (
            placement.tier_index >= pref_idx
            and placement.rect.width >= pref_tier.width
            and placement.rect.height >= min_h
        ):
            satisfied_weight += weight

    return clamp(satisfied_weight / denom, 0.0, 1.0)


def space_utilization(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
) -> float:
    """计算 M3 空间利用率：已放置窗口并集覆盖面积 ÷ 工作区面积，范围 ``[0.0, 1.0]``。"""
    work_area = request.work_area
    total_area = work_area.width * work_area.height
    if total_area <= 0:
        return 0.0
    placed_rects = [p.rect for p in _placed_windows(candidate)]
    covered = _union_area_in_bounds(work_area, placed_rects)
    return clamp(covered / total_area, 0.0, 1.0)


def free_space_continuity(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
) -> float:
    """计算 M4 空白连续度：最大空闲矩形面积 ÷ 总空闲面积，范围 ``[0.0, 1.0]``。"""
    occupied = [p.rect for p in _placed_windows(candidate)]
    occupied.extend(request.obstacles)
    return geom_free_space_continuity(request.work_area, occupied)


def primary_area_share(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
) -> float:
    """计算 M5 主角面积占比：主角面积 ÷ 非背景已放置窗口总面积，范围 ``[0.0, 1.0]``。"""
    _ = request
    primary_area = 0
    non_ambient_area = 0

    for p in _placed_windows(candidate):
        if p.role in (WindowRole.AMBIENT, WindowRole.EXCLUDED):
            continue
        area = max(0, p.rect.width) * max(0, p.rect.height)
        non_ambient_area += area
        if p.role is WindowRole.PRIMARY:
            primary_area += area

    if non_ambient_area <= 0:
        return 0.0
    return clamp(primary_area / non_ambient_area, 0.0, 1.0)


def aspect_deviation(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
) -> float:
    """计算 M6 长宽比偏差：所有带目标长宽比窗口 ``|ln(实际 / 目标)|`` 的均值。"""
    input_by_hwnd = {w.hwnd: w for w in request.windows}
    deviations: list[float] = []

    for p in _placed_windows(candidate):
        if p.rect.width <= 0 or p.rect.height <= 0:
            continue
        win_input = input_by_hwnd.get(p.hwnd)
        if win_input is None:
            continue
        target_ar = _target_aspect_ratio(win_input.envelope, p.tier_index)
        if target_ar is None or target_ar <= 0:
            continue
        actual_ar = p.rect.width / p.rect.height
        deviations.append(abs(math.log(actual_ar / target_ar)))

    if not deviations:
        return 0.0
    return sum(deviations) / len(deviations)


def edge_alignment_rate(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
    *,
    tolerance: int = 4,
) -> float:
    """计算 M7 边缘对齐率：相邻窗口共边对齐（误差 ≤ 4 px）的比例，范围 ``[0.0, 1.0]``。"""
    # 叠放格共享相同矩形，去重后再计算相邻共边对齐率，避免同位置窗口干扰统计
    unique_rects = list(dict.fromkeys(p.rect for p in _placed_windows(candidate)))
    return shared_edge_alignment_rate(unique_rects, gap=request.gap, tolerance=tolerance)


def irrelevant_change_displacement(
    before: Sequence[WindowPlacement],
    after: Sequence[WindowPlacement],
    *,
    ignored_hwnds: Collection[int] = (),
) -> float:
    """计算 M8 无关变化位移：两次排布间未变化窗口的平均中心位移（物理像素）。

    典型场景为增删一个背景窗口前后，比较其余窗口的中心点位移。
    """
    ignored = set(ignored_hwnds)
    before_map = {p.hwnd: p.rect for p in before if not p.unplaced and p.hwnd not in ignored}
    after_map = {p.hwnd: p.rect for p in after if not p.unplaced and p.hwnd not in ignored}

    common = sorted(before_map.keys() & after_map.keys())
    if not common:
        return 0.0

    shifts = [center_distance(before_map[hwnd], after_map[hwnd]) for hwnd in common]
    return sum(shifts) / len(shifts)


def _previous_rects_shift(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
) -> float:
    """计算当前候选相对 ``request.previous_rects`` 的平均中心位移（物理像素）。"""
    if not request.previous_rects:
        return 0.0
    shifts: list[float] = []
    for p in _placed_windows(candidate):
        prev = request.previous_rects.get(p.hwnd)
        if prev is not None:
            shifts.append(center_distance(prev, p.rect))
    if not shifts:
        return 0.0
    return sum(shifts) / len(shifts)


def evaluate_candidate_metrics(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
    *,
    solve_ms: float = 0.0,
) -> ScenarioMetrics:
    """对单个候选布局完整计算 M1–M8 及求解耗时指标。"""
    return ScenarioMetrics(
        hard_violations=hard_violations(request, candidate),
        preferred_tier_rate=preferred_tier_rate(request, candidate),
        space_utilization=space_utilization(request, candidate),
        free_space_continuity=free_space_continuity(request, candidate),
        primary_area_share=primary_area_share(request, candidate),
        aspect_deviation=aspect_deviation(request, candidate),
        edge_alignment_rate=edge_alignment_rate(request, candidate),
        stability_shift_px=_previous_rects_shift(request, candidate),
        solve_ms=solve_ms,
    )


def evaluate_plan(
    request: ArrangeRequest,
    plan: ArrangePlan,
    *,
    solve_ms: float = 0.0,
) -> ScenarioMetrics:
    """评估排布方案首候选在给定请求下的各项量化指标。

    Args:
        request: 原始排布请求。
        plan: 求解器返回的排布方案。
        solve_ms: 本次求解耗时（毫秒）。

    Returns:
        场景指标对象 ``ScenarioMetrics``；当方案无候选时返回零值默认对象并保留 ``solve_ms``。
    """
    if not plan.candidates:
        return ScenarioMetrics(solve_ms=solve_ms)
    return evaluate_candidate_metrics(request, plan.candidates[0], solve_ms=solve_ms)


def percentile(values: Sequence[float], pct: float) -> float:
    """计算有序样本的百分位数（线性插值法，``pct`` 取值 0–100）。"""
    if not values:
        return 0.0
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    rank = (clamp(pct, 0.0, 100.0) / 100.0) * (len(ordered) - 1)
    lo = math.floor(rank)
    hi = math.ceil(rank)
    if lo == hi:
        return ordered[lo]
    frac = rank - lo
    return ordered[lo] + (ordered[hi] - ordered[lo]) * frac


def aggregate_reports(
    reports: Sequence[ScenarioReport],
    *,
    stability_shift_px: float | None = None,
) -> BenchmarkReport:
    """将多个场景的评测结果汇总为基准聚合报告。"""
    items = tuple(reports)
    total = len(items)
    solved = [r for r in items if r.candidate_count > 0]
    solved_count = len(solved)

    def _mean(vals: Sequence[float]) -> float:
        return sum(vals) / len(vals) if vals else 0.0

    # 稳定性位移优先使用显式传入的增删序列 M8 结果，否则回退到各场景中非零参考位移均值
    if stability_shift_px is None:
        non_zero_shifts = [
            r.metrics.stability_shift_px for r in solved if r.metrics.stability_shift_px > 0
        ]
        resolved_shift = _mean(non_zero_shifts) if non_zero_shifts else None
    else:
        resolved_shift = stability_shift_px

    det_rate = sum(1 for r in items if r.deterministic) / total if total > 0 else 1.0
    all_p95 = [r.p95_solve_ms for r in items]

    return BenchmarkReport(
        scenarios=items,
        total_scenarios=total,
        solved_scenarios=solved_count,
        total_hard_violations=sum(r.metrics.hard_violations for r in solved),
        mean_preferred_tier_rate=_mean([r.metrics.preferred_tier_rate for r in solved]),
        mean_space_utilization=_mean([r.metrics.space_utilization for r in solved]),
        mean_free_space_continuity=_mean([r.metrics.free_space_continuity for r in solved]),
        mean_primary_area_share=_mean([r.metrics.primary_area_share for r in solved]),
        mean_aspect_deviation=_mean([r.metrics.aspect_deviation for r in solved]),
        mean_edge_alignment_rate=_mean([r.metrics.edge_alignment_rate for r in solved]),
        stability_shift_px=resolved_shift,
        determinism_rate=det_rate,
        p95_solve_ms=percentile(all_p95, 95.0),
    )
