"""采集桌面和用户最近移动的窗口，并构建不可变的求解请求。"""

from __future__ import annotations

import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, replace
from typing import TYPE_CHECKING, Any

from wm.arrange.pipeline import LearnerSlot
from wm.classify import (
    compute_weight,
    refine_roles,
)
from wm.types import (
    ArrangeRequest,
    ArrangeWindowInput,
    Rect,
    SlackStrategy,
    WindowInfo,
    WindowRole,
    WindowTraits,
)

if TYPE_CHECKING:
    from wm.envelope import EnvelopeProvider

# 用户手动移动/吸附后的保护窗口期（秒），对应方案原则 4
RECENT_MOVE_WINDOW_S: float = 30.0
# 矩形差异超过该像素视为用户手动调整过
_MOVE_DETECT_THRESHOLD_PX: int = 8


class RecentMoveTracker:
    """追踪用户近 30 秒内手动移动或 Win+方向键吸附过的窗口。

    对比本次快照与上一次记录的矩形：若某窗口既非本程序刚刚排布移动、位置/尺寸又发生
    明显变化，则记为手动调整并赋予 30 秒保护期（``recently_moved=True``）。
    """

    def __init__(
        self,
        *,
        window_s: float = RECENT_MOVE_WINDOW_S,
        clock: Callable[[], float] = time.time,
    ) -> None:
        self._window_s = window_s
        self._clock = clock
        self._last_rects: dict[int, Rect] = {}
        self._moved_at: dict[int, float] = {}

    def mark_moved(self, hwnd: int, now: float | None = None) -> None:
        """显式标记某窗口刚被用户手动移动/吸附。"""
        self._moved_at[hwnd] = self._clock() if now is None else now

    def record_applied(self, rects: Mapping[int, Rect]) -> None:
        """记录本程序刚刚应用的新矩形，避免把自动排布误判为用户手动移动。"""
        self._last_rects.update(rects)

    def observe(self, windows: Sequence[WindowInfo], now: float | None = None) -> set[int]:
        """更新当前窗口快照，返回处于近 30 秒保护期内的 ``hwnd`` 集合。"""
        ts = self._clock() if now is None else now
        recent: set[int] = set()
        for win in windows:
            prev = self._last_rects.get(win.hwnd)
            if prev is not None and _rect_changed(prev, win.rect):
                self._moved_at[win.hwnd] = ts
            self._last_rects[win.hwnd] = win.rect
            moved_ts = self._moved_at.get(win.hwnd)
            if moved_ts is not None and 0.0 <= ts - moved_ts <= self._window_s:
                recent.add(win.hwnd)
        return recent


def _rect_changed(a: Rect, b: Rect, tol: int = _MOVE_DETECT_THRESHOLD_PX) -> bool:
    """两个矩形四项中任意一项变化超过阈值视为已移动/缩放。"""
    return (
        abs(a.x - b.x) > tol
        or abs(a.y - b.y) > tol
        or abs(a.width - b.width) > tol
        or abs(a.height - b.height) > tol
    )


def is_fullscreen_window(win: WindowInfo, *, is_maximized: bool = False) -> bool:
    """判断窗口是否全屏覆盖整个显示器（排除普通最大化窗口）。"""
    if is_maximized:
        return False
    res_w, res_h = win.monitor.resolution
    if res_w <= 0 or res_h <= 0:
        return False
    return win.rect.width >= res_w and win.rect.height >= res_h


@dataclass(frozen=True)
class CollectedDesktop:
    """过滤与最大化还原预处理后的桌面窗口集合。"""

    work_area: Rect
    windows: tuple[WindowInfo, ...]
    obstacles: tuple[Rect, ...]
    foreground_hwnd: int | None
    maximized_hwnds: tuple[int, ...] = ()


def _pid_cached(
    check: Callable[[int], bool], get_pid: Callable[[int], int] | None
) -> Callable[[int], bool]:
    """同一次请求里按 pid 缓存判定：同进程的多个窗口只查一次令牌。

    缓存随请求丢弃，避免 pid 被系统复用后沿用过期结论。
    """
    if get_pid is None:
        return check
    seen: dict[int, bool] = {}

    def cached(hwnd: int) -> bool:
        pid = get_pid(hwnd)
        if pid not in seen:
            seen[pid] = check(hwnd)
        return seen[pid]

    return cached


def collect_arrange_windows(
    raw_windows: Sequence[WindowInfo],
    *,
    foreground_hwnd: int | None = None,
    is_minimized_fn: Callable[[int], bool] | None = None,
    is_maximized_fn: Callable[[int], bool] | None = None,
    is_topmost_fn: Callable[[int], bool] | None = None,
    is_noactivate_fn: Callable[[int], bool] | None = None,
    is_elevated_fn: Callable[[int], bool] | None = None,
    get_pid_fn: Callable[[int], int] | None = None,
    get_normal_rect_fn: Callable[[int], Rect | None] | None = None,
) -> CollectedDesktop | None:
    """按任务 39 规则过滤可见窗口，并把最大化窗口替换为还原态矩形。

    过滤规则：
    - 最小化、置顶悬浮、不可激活、全屏窗口不参与排布；
    - 提权窗口（``is_elevated_fn``，可配 ``get_pid_fn`` 按 pid 缓存）不参与移动，
      但作为 ``obstacles`` 传入求解器；
    - 仅排布目标显示器（前台窗口所在屏，缺省取第一个合格窗口所在屏）上的窗口；
    - 最大化窗口通过 ``get_normal_rect_fn``（``GetWindowPlacement.rcNormalPosition``）
      还原尺寸后再建请求，避免被求解器跳过。
    """
    is_min = is_minimized_fn or (lambda _h: False)
    is_max = is_maximized_fn or (lambda _h: False)
    is_top = is_topmost_fn or (lambda _h: False)
    is_noact = is_noactivate_fn or (lambda _h: False)
    is_elev = _pid_cached(is_elevated_fn or (lambda _h: False), get_pid_fn)
    get_normal = get_normal_rect_fn or (lambda _h: None)

    target_monitor_handle: int | None = None
    target_work_area: Rect | None = None
    if foreground_hwnd is not None:
        for win in raw_windows:
            if win.hwnd == foreground_hwnd and win.monitor.work_area.width > 0:
                target_monitor_handle = win.monitor.handle
                target_work_area = win.monitor.work_area
                break

    eligible: list[WindowInfo] = []
    obstacles: list[Rect] = []
    maximized_hwnds: list[int] = []

    for win in raw_windows:
        if win.rect.width <= 0 or win.rect.height <= 0:
            continue
        if is_min(win.hwnd) or is_top(win.hwnd) or is_noact(win.hwnd):
            continue
        maximized = is_max(win.hwnd)
        if is_fullscreen_window(win, is_maximized=maximized):
            continue

        if target_monitor_handle is None:
            if win.monitor.work_area.width <= 0 or win.monitor.work_area.height <= 0:
                continue
            target_monitor_handle = win.monitor.handle
            target_work_area = win.monitor.work_area
        elif win.monitor.handle != target_monitor_handle:
            continue

        if is_elev(win.hwnd):
            obstacles.append(win.rect)
            continue

        prepared = win
        if maximized:
            maximized_hwnds.append(win.hwnd)
            normal_rect = get_normal(win.hwnd)
            if normal_rect is not None and normal_rect.width > 0 and normal_rect.height > 0:
                prepared = replace(win, rect=normal_rect)
        eligible.append(prepared)

    if target_work_area is None:
        return None

    return CollectedDesktop(
        work_area=target_work_area,
        windows=tuple(eligible),
        obstacles=tuple(obstacles),
        foreground_hwnd=foreground_hwnd,
        maximized_hwnds=tuple(maximized_hwnds),
    )


def build_arrange_request(
    desktop: CollectedDesktop,
    *,
    classifier: Any,
    envelope_provider: EnvelopeProvider,
    learner: LearnerSlot,
    slack_strategy: SlackStrategy = SlackStrategy.COMPACT_CENTER,
    previous_rects: Mapping[int, Rect] | None = None,
    recently_moved: set[int] | None = None,
    previous_primary_hwnd: int | None = None,
    foreground_duration_s: float = 0.0,
) -> ArrangeRequest:
    """根据预处理后的桌面窗口快照组装求解器 ``ArrangeRequest``。"""
    traits_by_hwnd: dict[int, WindowTraits] = {}
    active_windows: list[WindowInfo] = []
    merged_obstacles: list[Rect] = list(desktop.obstacles)

    for win in desktop.windows:
        traits = classifier.classify(win)
        if traits.role_hint is WindowRole.EXCLUDED:
            merged_obstacles.append(win.rect)
            continue
        traits_by_hwnd[win.hwnd] = traits
        active_windows.append(win)

    roles = refine_roles(
        traits_by_hwnd,
        foreground_hwnd=desktop.foreground_hwnd,
        foreground_duration_s=foreground_duration_s,
        previous_primary_hwnd=previous_primary_hwnd,
    )

    recent_set = recently_moved or set()
    window_inputs: list[ArrangeWindowInput] = []
    total = max(1, len(active_windows))
    for idx, win in enumerate(active_windows):
        traits = traits_by_hwnd[win.hwnd]
        role = roles.get(win.hwnd, traits.role_hint)
        envelope = envelope_provider.get_envelope(win, traits)
        # 按 Z 序靠前程度估算近度（Z 序第一接近 1.0，末尾接近 0.0）
        recency = 1.0 - (idx / total)
        weight = compute_weight(role, focus_share=0.0, recency=recency)
        window_inputs.append(
            ArrangeWindowInput(
                window=win,
                traits=traits,
                envelope=envelope,
                role=role,
                weight=weight,
                current_rect=win.rect,
                recently_moved=win.hwnd in recent_set,
            )
        )

    app_ids = [item.app_id for item in window_inputs]
    dpi = active_windows[0].monitor.dpi if active_windows else 96
    weights = learner.get_weights()
    associations = learner.get_associations(app_ids)
    preferred_sides = learner.get_preferred_sides(app_ids)
    scene_rects = learner.get_scene_rects(app_ids, desktop.work_area, dpi)

    return ArrangeRequest(
        work_area=desktop.work_area,
        windows=tuple(window_inputs),
        obstacles=tuple(merged_obstacles),
        associations=associations,
        weights=weights,
        slack_strategy=slack_strategy,
        previous_rects=dict(previous_rects) if previous_rects is not None else {},
        preferred_sides=preferred_sides,
        scene_rects=scene_rects,
    )


class _SnapshotEnvelopeStore:
    """线程安全的只读包络缓存快照（避免在工作线程直接访问主线程的 SQLite 连接）。"""

    def __init__(self, items: Mapping[str, Any]) -> None:
        self._items = dict(items)

    def get_envelope(self, app_id: str) -> Any | None:
        return self._items.get(app_id)


def _snapshot_envelope_store(store: Any | None) -> Any | None:
    """在主线程把 ``ProfileStore`` 中的包络缓存拍成只读内存快照。"""
    if store is None:
        return None
    list_fn = getattr(store, "list_envelopes", None)
    if callable(list_fn):
        return _SnapshotEnvelopeStore({env.app_id: env for env in list_fn()})
    return store
