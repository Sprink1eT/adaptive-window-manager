"""多窗口自动排布纯几何工具模块。

本模块严格不依赖任何 Windows API 或 Qt 模块，所有函数均为确定性纯函数，
可在任意平台上直接运行单元测试，并被求解器、代价函数、场景记忆与评估指标复用。
"""

from __future__ import annotations

import math
from bisect import bisect_left
from collections.abc import Sequence

from wm.types import Rect


def inset_rect(rect: Rect, margin: int) -> Rect:
    """将矩形四边向内收缩指定像素（宽高下限截断为 0）。

    用于从显示器工作区扣除四周外边距，确保窗口贴边时留出统一视觉呼吸感。
    """
    return Rect(
        x=rect.x + margin,
        y=rect.y + margin,
        width=max(0, rect.width - 2 * margin),
        height=max(0, rect.height - 2 * margin),
    )


def rects_overlap(a: Rect, b: Rect) -> bool:
    """判断两个矩形是否存在正面积重叠（仅边界贴合不算重叠）。"""
    if a.width <= 0 or a.height <= 0 or b.width <= 0 or b.height <= 0:
        return False
    return (
        a.x < b.x + b.width
        and b.x < a.x + a.width
        and a.y < b.y + b.height
        and b.y < a.y + a.height
    )


def intersection_area(a: Rect, b: Rect) -> int:
    """计算两个矩形的交集面积（物理像素平方）；不重叠或退化矩形返回 0。"""
    if a.width <= 0 or a.height <= 0 or b.width <= 0 or b.height <= 0:
        return 0
    left = max(a.x, b.x)
    top = max(a.y, b.y)
    right = min(a.x + a.width, b.x + b.width)
    bottom = min(a.y + a.height, b.y + b.height)
    if right <= left or bottom <= top:
        return 0
    return (right - left) * (bottom - top)


def rect_contains(outer: Rect, inner: Rect) -> bool:
    """判断 ``inner`` 是否完全落在 ``outer`` 内部（允许边界重合）。"""
    if outer.width < 0 or outer.height < 0 or inner.width < 0 or inner.height < 0:
        return False
    return (
        inner.x >= outer.x
        and inner.y >= outer.y
        and inner.x + inner.width <= outer.x + outer.width
        and inner.y + inner.height <= outer.y + outer.height
    )


def rect_center(rect: Rect) -> tuple[float, float]:
    """返回矩形的几何中心坐标 ``(cx, cy)``。"""
    return (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)


def center_distance(a: Rect, b: Rect) -> float:
    """返回两个矩形几何中心点之间的欧氏距离（单位：物理像素）。"""
    ax, ay = rect_center(a)
    bx, by = rect_center(b)
    return math.hypot(ax - bx, ay - by)


def round8(value: int | float) -> int:
    """将像素数值对齐到最近的 8 像素网格倍数。"""
    return int(round(value / 8.0)) * 8


def clamp(value: float, lo: float, hi: float) -> float:
    """将数值限制在闭区间 ``[lo, hi]`` 内。

    Raises:
        ValueError: 当 ``lo > hi`` 时抛出。
    """
    if lo > hi:
        raise ValueError(f"clamp 下界不能大于上界: lo={lo}, hi={hi}")
    if value < lo:
        return lo
    if value > hi:
        return hi
    return value


def _single_obstacle_stats(bounds: Rect, obstacle: tuple[int, int, int, int]) -> tuple[Rect, int]:
    # 只有一个障碍时，任一空闲矩形都包含在其四侧的某条带中，不必建网格。
    x1, y1, x2, y2 = obstacle
    x, y, width, height = bounds.x, bounds.y, bounds.width, bounds.height
    strips = (
        (x, y, width, y1 - y),
        (x, y, x1 - x, height),
        (x2, y, x + width - x2, height),
        (x, y2, width, y + height - y2),
    )
    # 保持直方图算法的平局顺序：靠上、靠左、较宽。
    area, neg_y, neg_x, w, h = max((w * h, -sy, -sx, w, h) for sx, sy, w, h in strips)
    if not area:
        return Rect(x, y, 0, 0), 0
    return Rect(-neg_x, -neg_y, w, h), width * height - (x2 - x1) * (y2 - y1)


def _free_grid_stats(bounds: Rect, obstacles: Sequence[Rect]) -> tuple[Rect, int]:
    """在 ``bounds`` 内扣除 ``obstacles``，精确计算最大空闲矩形和总空闲面积。

    采用坐标离散化 + 逐行单调栈直方图最大矩形算法：
    因为桌面障碍物与窗口数量很少（通常 ≤ 20），离散网格规模极小，
    可在微秒级得到全局精确解，且天然支持重叠或越界障碍物。
    """
    if bounds.width <= 0 or bounds.height <= 0:
        return Rect(bounds.x, bounds.y, 0, 0), 0

    b_left = bounds.x
    b_top = bounds.y
    b_right = bounds.x + bounds.width
    b_bottom = bounds.y + bounds.height

    # 先将所有与 bounds 有交集的障碍物裁剪到 bounds 内部
    clipped: list[tuple[int, int, int, int]] = []
    xs_set = {b_left, b_right}
    ys_set = {b_top, b_bottom}
    for obs in obstacles:
        if obs.width <= 0 or obs.height <= 0:
            continue
        x1 = max(b_left, obs.x)
        y1 = max(b_top, obs.y)
        x2 = min(b_right, obs.x + obs.width)
        y2 = min(b_bottom, obs.y + obs.height)
        if x1 < x2 and y1 < y2:
            clipped.append((x1, y1, x2, y2))
            xs_set.add(x1)
            xs_set.add(x2)
            ys_set.add(y1)
            ys_set.add(y2)

    if not clipped:
        return bounds, bounds.width * bounds.height

    if len(clipped) == 1:
        return _single_obstacle_stats(bounds, clipped[0])

    xs = sorted(xs_set)
    ys = sorted(ys_set)
    n_cols = len(xs) - 1
    n_rows = len(ys) - 1

    # 裁剪后的边界一定在坐标轴上，直接定位网格范围，避免逐个障碍扫描无关单元格。
    blocked = [[False] * n_cols for _ in range(n_rows)]
    for x1, y1, x2, y2 in clipped:
        left, right = bisect_left(xs, x1), bisect_left(xs, x2)
        top, bottom = bisect_left(ys, y1), bisect_left(ys, y2)
        covered = [True] * (right - left)
        for row in blocked[top:bottom]:
            row[left:right] = covered

    col_widths = [right - left for left, right in zip(xs, xs[1:], strict=False)]
    heights = [0] * n_cols
    total_free = 0
    best_area = 0
    best_rect = Rect(b_left, b_top, 0, 0)

    for r in range(n_rows):
        row_h = ys[r + 1] - ys[r]
        for c in range(n_cols):
            if blocked[r][c]:
                heights[c] = 0
            else:
                heights[c] += row_h
                total_free += col_widths[c] * row_h

        # 非均匀列宽上的单调递增栈：末尾追加 0 强制清空栈
        stack: list[int] = []
        for c in range(n_cols + 1):
            cur_h = heights[c] if c < n_cols else 0
            while stack and heights[stack[-1]] > cur_h:
                h = heights[stack.pop()]
                left_col = stack[-1] + 1 if stack else 0
                rx = xs[left_col]
                rw = xs[c] - rx
                ry = ys[r + 1] - h
                area = rw * h
                # 确定性平局打破：面积最大优先，其次选更靠左上、更宽的矩形
                if area > best_area or (
                    area == best_area
                    and area > 0
                    and (ry, rx, -rw, -h)
                    < (best_rect.y, best_rect.x, -best_rect.width, -best_rect.height)
                ):
                    best_area = area
                    best_rect = Rect(x=rx, y=ry, width=rw, height=h)
            stack.append(c)

    return best_rect, total_free


def largest_free_rect(
    work_area: Rect,
    obstacles: Sequence[Rect],
    margin: int = 8,
) -> Rect:
    """在扣除工作区外边距与障碍物后，求面积最大的连续空闲矩形。

    用于方案 §9.5 的障碍物绕避以及 M4 空白连续度指标计算。
    """
    bounds = inset_rect(work_area, margin) if margin != 0 else work_area
    best_rect, _ = _free_grid_stats(bounds, obstacles)
    return best_rect


def free_space_continuity(work_area: Rect, rects: Sequence[Rect]) -> float:
    """计算空白连续度：``最大空闲矩形面积 / 总空闲面积``，范围 ``[0.0, 1.0]``。

    值越接近 ``1.0`` 说明剩余空白越完整；当工作区已完全铺满（总空闲面积为 0）时
    返回 ``1.0``，表示不存在碎片化空白。
    """
    if work_area.width <= 0 or work_area.height <= 0:
        return 1.0
    best_rect, total_free = _free_grid_stats(work_area, rects)
    if total_free <= 0:
        return 1.0
    max_free = best_rect.width * best_rect.height
    return clamp(max_free / total_free, 0.0, 1.0)


def shared_edge_alignment_rate(
    rects: Sequence[Rect],
    gap: int = 8,
    tolerance: int = 4,
) -> float:
    """计算相邻窗口共边上的边缘对齐率，范围 ``[0.0, 1.0]``。

    两窗口满足以下任一条件即视为相邻：
    - 左右相邻：水平间距在 ``[0, gap + tolerance]`` 内且垂直投影重叠；
      此时若顶边或底边偏差 ``≤ tolerance`` 则记为对齐。
    - 上下相邻：垂直间距在 ``[0, gap + tolerance]`` 内且水平投影重叠；
      此时若左边或右边偏差 ``≤ tolerance`` 则记为对齐。

    无相邻窗口对（例如 0 个或 1 个窗口）时返回 ``1.0``。
    """
    valid = [r for r in rects if r.width > 0 and r.height > 0]
    if len(valid) < 2:
        return 1.0

    max_dist = max(0, gap) + max(0, tolerance)
    tol = max(0, tolerance)
    adjacent_pairs = 0
    aligned_pairs = 0

    for i in range(len(valid)):
        a = valid[i]
        a_right = a.x + a.width
        a_bottom = a.y + a.height
        for j in range(i + 1, len(valid)):
            b = valid[j]
            b_right = b.x + b.width
            b_bottom = b.y + b.height

            # 检查左右相邻（垂直共边）
            v_overlap = min(a_bottom, b_bottom) - max(a.y, b.y)
            h_gap = max(b.x - a_right, a.x - b_right)
            if v_overlap > 0 and 0 <= h_gap <= max_dist:
                adjacent_pairs += 1
                if abs(a.y - b.y) <= tol or abs(a_bottom - b_bottom) <= tol:
                    aligned_pairs += 1
                continue

            # 检查上下相邻（水平共边）
            h_overlap = min(a_right, b_right) - max(a.x, b.x)
            v_gap = max(b.y - a_bottom, a.y - b_bottom)
            if h_overlap > 0 and 0 <= v_gap <= max_dist:
                adjacent_pairs += 1
                if abs(a.x - b.x) <= tol or abs(a_right - b_right) <= tol:
                    aligned_pairs += 1

    if adjacent_pairs == 0:
        return 1.0
    return aligned_pairs / adjacent_pairs


def normalize_rect(rect: Rect, work_area: Rect) -> tuple[float, float, float, float]:
    """将绝对像素矩形归一化为相对工作区的比例元组 ``(nx, ny, nw, nh)``。

    用于方案 §10 场景记忆跨分辨率存储。

    Raises:
        ValueError: 当 ``work_area`` 的宽或高不大于 0 时抛出。
    """
    if work_area.width <= 0 or work_area.height <= 0:
        raise ValueError(f"work_area 尺寸必须为正: {work_area}")
    return (
        (rect.x - work_area.x) / work_area.width,
        (rect.y - work_area.y) / work_area.height,
        rect.width / work_area.width,
        rect.height / work_area.height,
    )


def denormalize_rect(
    norm_rect: tuple[float, float, float, float],
    work_area: Rect,
) -> Rect:
    """将相对工作区的归一化比例元组还原为物理像素矩形。

    Raises:
        ValueError: 当 ``work_area`` 的宽或高不大于 0 时抛出。
    """
    if work_area.width <= 0 or work_area.height <= 0:
        raise ValueError(f"work_area 尺寸必须为正: {work_area}")
    nx, ny, nw, nh = norm_rect
    return Rect(
        x=work_area.x + round(nx * work_area.width),
        y=work_area.y + round(ny * work_area.height),
        width=max(0, round(nw * work_area.width)),
        height=max(0, round(nh * work_area.height)),
    )
