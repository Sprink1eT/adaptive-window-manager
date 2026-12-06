"""叠放组窗口轮换纯逻辑模块（任务 42）。

严格保持纯 Python，不依赖任何 Windows API 或 PySide6，支持：
1. 记录 ``apply_plan`` 最近一次应用的叠放组（``stack_groups``）及各窗口最佳尺寸；
2. 若尚未显式应用叠放方案，自动按当前桌面可见窗口的几何重叠连通分量推断当前叠放组；
3. 按固定环序轮换组内下一个窗口，并计算其在工作区内恢复最佳尺寸后的目标矩形，
   绝不修改系统原生 ``Alt+Tab`` MRU 行为。
"""

from __future__ import annotations

from collections.abc import Callable, Sequence
from dataclasses import dataclass

from wm.arrange.geom import intersection_area, rects_overlap
from wm.types import LayoutCandidate, Rect, WindowInfo

# 自动推断桌面重叠叠放组时的最小重叠面积比例（占较小窗口面积的比例）
DEFAULT_MIN_OVERLAP_RATIO: float = 0.20


@dataclass(frozen=True)
class StackCycleTarget:
    """一次叠放组轮换解析出的目标窗口与目标矩形。

    Attributes:
        hwnd: 即将被置前激活的目标窗口句柄。
        rect: 恢复最佳尺寸并钳制进工作区后的目标可见边框矩形（物理像素）。
        group: 本次参与轮换的叠放组有效窗口句柄元组（固定环序）。
        index: ``hwnd`` 在 ``group`` 中的索引位置。
    """

    hwnd: int
    rect: Rect
    group: tuple[int, ...]
    index: int


def clamp_rect_to_work_area(rect: Rect, work_area: Rect) -> Rect:
    """保持目标宽高（超限时钳制），将矩形平移钳制在显示器工作区内部。"""
    if work_area.width <= 0 or work_area.height <= 0:
        return rect
    w = min(max(1, rect.width), work_area.width)
    h = min(max(1, rect.height), work_area.height)
    max_x = work_area.x + work_area.width - w
    max_y = work_area.y + work_area.height - h
    x = min(max(rect.x, work_area.x), max_x)
    y = min(max(rect.y, work_area.y), max_y)
    return Rect(x=x, y=y, width=w, height=h)


def _significantly_overlaps(a: Rect, b: Rect, min_ratio: float) -> bool:
    """判断两个窗口矩形是否存在足以构成叠放关系的实质性面积重叠。"""
    if not rects_overlap(a, b):
        return False
    smaller_area = min(a.width * a.height, b.width * b.height)
    if smaller_area <= 0:
        return False
    return (intersection_area(a, b) / float(smaller_area)) >= min_ratio


def find_overlapping_stack_group(
    foreground_hwnd: int,
    windows: Sequence[WindowInfo],
    *,
    min_overlap_ratio: float = DEFAULT_MIN_OVERLAP_RATIO,
) -> tuple[int, ...]:
    """围绕当前前台窗口检索同显示器上互相重叠的窗口连通分量，返回稳定排序的句柄元组。

    为什么要按 ``hwnd`` 稳定排序而不是直接沿用 ``EnumWindows`` 顺序：
    ``EnumWindows`` 按实时 Z 序返回窗口，每次把一个窗口置前都会改变 Z 序；
    若不固定环序，连续按快捷键只会在前两个窗口之间来回乒乓，永远切不到第 3 个窗口。
    """
    by_hwnd = {w.hwnd: w for w in windows if w.rect.width > 0 and w.rect.height > 0}
    seed = by_hwnd.get(foreground_hwnd)
    if seed is None:
        return ()

    same_monitor = [w for w in by_hwnd.values() if w.monitor.handle == seed.monitor.handle]
    if len(same_monitor) < 2:
        return ()

    visited: set[int] = {foreground_hwnd}
    queue: list[WindowInfo] = [seed]
    while queue:
        cur = queue.pop()
        for other in same_monitor:
            if other.hwnd in visited:
                continue
            if _significantly_overlaps(cur.rect, other.rect, min_overlap_ratio):
                visited.add(other.hwnd)
                queue.append(other)

    if len(visited) < 2:
        return ()
    return tuple(sorted(visited))


class StackCycler:
    """叠放组状态跟踪与窗口轮换计算器（纯逻辑）。"""

    def __init__(self) -> None:
        self._groups: tuple[tuple[int, ...], ...] = ()
        self._optimal_sizes: dict[int, tuple[int, int]] = {}
        self._cached_ad_hoc_group: tuple[int, ...] = ()
        self._last_hwnd: int | None = None

    @property
    def groups(self) -> tuple[tuple[int, ...], ...]:
        """当前已登记的叠放组元组。"""
        return self._groups

    def register_candidate(self, candidate: LayoutCandidate) -> None:
        """登记一次已应用的候选布局中的叠放组与各窗口目标最佳尺寸。"""
        valid_groups = tuple(tuple(dict.fromkeys(g)) for g in candidate.stack_groups if len(g) >= 2)
        self._groups = valid_groups
        self._cached_ad_hoc_group = ()
        self._last_hwnd = valid_groups[0][0] if valid_groups else None
        for p in candidate.placements:
            if not p.unplaced and p.rect.width > 0 and p.rect.height > 0:
                self._optimal_sizes[p.hwnd] = (p.rect.width, p.rect.height)

    def clear(self) -> None:
        """清空已登记的叠放组记录。"""
        self._groups = ()
        self._optimal_sizes.clear()
        self._cached_ad_hoc_group = ()
        self._last_hwnd = None

    def registered_optimal_size(self, hwnd: int) -> tuple[int, int] | None:
        """查询已登记的指定窗口最佳宽高；未登记时返回 ``None``。"""
        return self._optimal_sizes.get(hwnd)

    def _select_group(
        self,
        foreground_hwnd: int | None,
        by_hwnd: dict[int, WindowInfo],
        windows: Sequence[WindowInfo],
    ) -> tuple[int, ...]:
        """优先命中已登记叠放组；未命中时回退到桌面几何重叠推断并缓存环序。"""
        live_registered = [tuple(h for h in grp if h in by_hwnd) for grp in self._groups]
        live_registered = [grp for grp in live_registered if len(grp) >= 2]

        if foreground_hwnd is not None:
            for grp in live_registered:
                if foreground_hwnd in grp:
                    return grp

        if foreground_hwnd is not None and foreground_hwnd in by_hwnd:
            inferred = find_overlapping_stack_group(foreground_hwnd, windows)
            if len(inferred) >= 2:
                # 若与上次推断集合相同则保持原环序；否则保存新推断的稳定环序
                if set(inferred) == set(self._cached_ad_hoc_group):
                    kept = tuple(h for h in self._cached_ad_hoc_group if h in by_hwnd)
                    if len(kept) >= 2:
                        return kept
                self._cached_ad_hoc_group = inferred
                return inferred

        if live_registered:
            return live_registered[0]
        return ()

    def resolve_next(
        self,
        foreground_hwnd: int | None,
        windows: Sequence[WindowInfo],
        *,
        optimal_size_lookup: Callable[[WindowInfo], tuple[int, int] | None] | None = None,
        reverse: bool = False,
    ) -> StackCycleTarget | None:
        """解析当前叠放组内下一个要切到前台并恢复最佳尺寸的目标窗口。

        Args:
            foreground_hwnd: 当前前台活动窗口句柄；无前台窗口时可传 ``None``。
            windows: 当前桌面上可参与轮换的可见顶层窗口快照序列。
            optimal_size_lookup: 可选最佳尺寸查询回调（如读取能力 A ``ProfileStore`` 缓存）；
                返回 ``None`` 时回退使用已登记尺寸或窗口当前尺寸。
            reverse: ``True`` 表示反向轮换上一个窗口，默认正向轮换下一个窗口。

        Returns:
            ``StackCycleTarget``；当不存在至少 2 个窗口的叠放组时返回 ``None``。
        """
        by_hwnd = {w.hwnd: w for w in windows if w.rect.width > 0 and w.rect.height > 0}
        if len(by_hwnd) < 2:
            return None

        group = self._select_group(foreground_hwnd, by_hwnd, windows)
        if len(group) < 2:
            return None

        step = -1 if reverse else 1
        if foreground_hwnd is not None and foreground_hwnd in group:
            anchor_hwnd: int | None = foreground_hwnd
        elif self._last_hwnd is not None and self._last_hwnd in group:
            anchor_hwnd = self._last_hwnd
        else:
            anchor_hwnd = None

        if anchor_hwnd is not None:
            cur_idx = group.index(anchor_hwnd)
            next_idx = (cur_idx + step) % len(group)
        else:
            next_idx = 0

        return self._build_target(group, next_idx, by_hwnd, optimal_size_lookup)

    def peek_group(
        self,
        foreground_hwnd: int | None,
        windows: Sequence[WindowInfo],
    ) -> tuple[tuple[int, ...], int]:
        """只读查询当前叠放组及前台窗口在其中的位置（切换坞用来画 chip 与高亮）。

        不会移动轮换指针；不存在叠放组时返回 ``((), -1)``。
        """
        by_hwnd = {w.hwnd: w for w in windows if w.rect.width > 0 and w.rect.height > 0}
        group = self._select_group(foreground_hwnd, by_hwnd, windows)
        if len(group) < 2:
            return (), -1
        if foreground_hwnd in group:
            return group, group.index(foreground_hwnd)
        if self._last_hwnd in group:
            return group, group.index(self._last_hwnd)
        return group, 0

    def resolve_hwnd(
        self,
        target_hwnd: int,
        foreground_hwnd: int | None,
        windows: Sequence[WindowInfo],
        *,
        optimal_size_lookup: Callable[[WindowInfo], tuple[int, int] | None] | None = None,
    ) -> StackCycleTarget | None:
        """直接跳到叠放组里指定窗口（点击切换坞 chip 时用）；不在组内返回 ``None``。"""
        by_hwnd = {w.hwnd: w for w in windows if w.rect.width > 0 and w.rect.height > 0}
        group = self._select_group(foreground_hwnd, by_hwnd, windows)
        if target_hwnd not in group:
            return None
        return self._build_target(group, group.index(target_hwnd), by_hwnd, optimal_size_lookup)

    def _build_target(
        self,
        group: tuple[int, ...],
        index: int,
        by_hwnd: dict[int, WindowInfo],
        optimal_size_lookup: Callable[[WindowInfo], tuple[int, int] | None] | None,
    ) -> StackCycleTarget:
        """把组内第 ``index`` 个窗口解析成“置前 + 恢复最佳尺寸”的目标。"""
        target_hwnd = group[index]
        self._last_hwnd = target_hwnd
        target_win = by_hwnd[target_hwnd]

        opt_size: tuple[int, int] | None = None
        if optimal_size_lookup is not None:
            opt_size = optimal_size_lookup(target_win)
        if opt_size is None:
            opt_size = self._optimal_sizes.get(target_hwnd)
        if opt_size is None or opt_size[0] <= 0 or opt_size[1] <= 0:
            opt_w, opt_h = target_win.rect.width, target_win.rect.height
        else:
            opt_w, opt_h = opt_size

        raw_rect = Rect(
            x=target_win.rect.x,
            y=target_win.rect.y,
            width=opt_w,
            height=opt_h,
        )
        target_rect = clamp_rect_to_work_area(raw_rect, target_win.monitor.work_area)
        return StackCycleTarget(
            hwnd=target_hwnd,
            rect=target_rect,
            group=group,
            index=index,
        )
