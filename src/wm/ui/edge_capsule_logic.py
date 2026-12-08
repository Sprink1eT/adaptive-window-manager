"""边缘隐藏条（Edge Capsule）的纯逻辑、几何计算与状态机控制器。

为什么与界面渲染分离：所有停靠几何、磁吸偏移、全屏避让、隐私过滤与状态流转
都不依赖 Win32 句柄绘制，在 Linux offscreen 环境下即可完整单测；前端 ``edge_capsule.py``
只消费本模块给出的阶段、矩形与信号进行绘制和动画。
"""

from __future__ import annotations

import inspect
import logging
import math
import os
import time
from collections.abc import Callable, Collection
from dataclasses import dataclass, replace
from enum import Enum
from inspect import Parameter
from pathlib import Path
from typing import Any, Final, Literal

from PySide6.QtCore import QObject, QTimer, Signal

from wm.arrange._runner_request import is_fullscreen_window
from wm.settings import (
    CAPSULE_Y_RATIO_MAX,
    CAPSULE_Y_RATIO_MIN,
    DEFAULT_CAPSULE_Y_RATIO,
    DEFAULT_LOCAL_ONLY_APPS,
)
from wm.types import Profile, ProfileSource, Rect, WindowInfo

logger = logging.getLogger(__name__)
EdgeSide = Literal["left", "right"]

DEFAULT_CAPSULE_THICKNESS: Final[int] = 8
DEFAULT_CAPSULE_LENGTH: Final[int] = 56
DEFAULT_HOVER_PROTRUSION: Final[int] = 4
DEFAULT_HOVER_FOLLOW_OFFSET: Final[int] = 8
DEFAULT_HOVER_DAMPING: Final[float] = 0.5
DEFAULT_EXPANDED_WIDTH: Final[int] = 256
DEFAULT_EXPANDED_HEIGHT: Final[int] = 160
DEFAULT_MARGIN: Final[int] = 8
DEFAULT_HIT_PADDING: Final[int] = 12
DEFAULT_LEAVE_BUFFER_PX: Final[int] = 12
DEFAULT_HOVER_DELAY_MS: Final[int] = 180
DEFAULT_LEAVE_DELAY_MS: Final[int] = 350
_DEFAULT_SCREEN: Final[Rect] = Rect(0, 0, 1920, 1080)

_FRIENDLY_NAMES: Final[dict[str, str]] = {
    "wechat.exe": "微信",
    "weixin.exe": "微信",
    "msedge.exe": "Edge",
    "chrome.exe": "Chrome",
    "windowsterminal.exe": "终端",
    "wt.exe": "终端",
    "code.exe": "VS Code",
    "antigravity.exe": "Antigravity",
    "notepad.exe": "记事本",
    "explorer.exe": "资源管理器",
}


@dataclass(frozen=True)
class DockState:
    """边缘条在工作区侧边的停靠状态。"""

    edge: EdgeSide = "right"
    y_ratio: float = DEFAULT_CAPSULE_Y_RATIO


class CapsulePhase(Enum):
    """边缘条状态机阶段；``SUPPRESSED`` 表示全屏或其它浮层避让中。"""

    HIDDEN = "hidden"
    HOVER = "hover"
    EXPANDED = "expanded"
    SUPPRESSED = "suppressed"


@dataclass(frozen=True)
class Point:
    """物理像素坐标点。"""

    x: int
    y: int


@dataclass(frozen=True)
class TargetInfo:
    """当前待操作目标窗口的只读摘要（隐私应用仅含元数据，不截图）。"""

    hwnd: int
    app_name: str
    title: str
    cached: bool = False
    manual: bool = False
    last_size: tuple[int, int] | None = None
    process_name: str = ""
    rect: Rect | None = None
    updated_at: float | None = None
    is_private: bool = False


TargetFinder = Callable[[], TargetInfo | WindowInfo | None]
FullscreenChecker = Callable[..., bool]
ProfileLookup = Callable[[WindowInfo], Profile | None]
WindowPidFinder = Callable[[int], int | None]


def _clamp_int(value: int, low: int, high: int) -> int:
    return low if high < low else min(max(value, low), high)


def clamp_y_ratio(
    y_ratio: float,
    *,
    min_ratio: float = CAPSULE_Y_RATIO_MIN,
    max_ratio: float = CAPSULE_Y_RATIO_MAX,
) -> float:
    """把纵向停靠比例夹紧到安全范围，避免撞到顶栏按钮或底栏。"""
    if not math.isfinite(y_ratio):
        return DEFAULT_CAPSULE_Y_RATIO
    return min(max(float(y_ratio), min_ratio), max_ratio)


def _normalize_dock(dock: DockState) -> DockState:
    edge: EdgeSide = "left" if dock.edge == "left" else "right"
    return DockState(edge=edge, y_ratio=clamp_y_ratio(dock.y_ratio))


def _dock_center_y(screen: Rect, dock: DockState) -> int:
    return screen.y + round(screen.height * clamp_y_ratio(dock.y_ratio))


def _safe_bottom(screen: Rect, avoid_bottom: int) -> int:
    return max(screen.y + 1, screen.y + screen.height - max(0, avoid_bottom))


def hidden_rect(
    screen: Rect,
    dock: DockState,
    *,
    thickness: int = DEFAULT_CAPSULE_THICKNESS,
    length: int = DEFAULT_CAPSULE_LENGTH,
    avoid_bottom: int = 0,
) -> Rect:
    """贴边隐藏态胶囊矩形：紧贴左/右边缘，纵向按 ``y_ratio`` 居中对齐并避让底栏。"""
    safe_bottom = _safe_bottom(screen, avoid_bottom)
    w = _clamp_int(thickness, 1, max(1, screen.width))
    h = _clamp_int(length, 1, max(1, safe_bottom - screen.y))
    x = screen.x if dock.edge == "left" else screen.x + screen.width - w
    y = _clamp_int(_dock_center_y(screen, dock) - h // 2, screen.y, safe_bottom - h)
    return Rect(x=x, y=y, width=w, height=h)


def hover_rect(
    screen: Rect,
    dock: DockState,
    cursor_y: int | None = None,
    *,
    thickness: int = DEFAULT_CAPSULE_THICKNESS,
    length: int = DEFAULT_CAPSULE_LENGTH,
    protrusion: int = DEFAULT_HOVER_PROTRUSION,
    max_follow_offset: int = DEFAULT_HOVER_FOLLOW_OFFSET,
    damping: float = DEFAULT_HOVER_DAMPING,
    avoid_bottom: int = 0,
) -> Rect:
    """悬停态胶囊矩形：朝屏幕内侧鼓出，带阻尼吸附光标纵坐标并避让底栏。"""
    base = hidden_rect(screen, dock, thickness=thickness, length=length, avoid_bottom=avoid_bottom)
    w = _clamp_int(base.width + max(0, protrusion), 1, max(1, screen.width))
    x = screen.x if dock.edge == "left" else screen.x + screen.width - w
    dy = 0
    if cursor_y is not None and max_follow_offset > 0:
        offset = round((cursor_y - (base.y + base.height // 2)) * max(0.0, damping))
        dy = _clamp_int(offset, -max_follow_offset, max_follow_offset)
    y = _clamp_int(base.y + dy, screen.y, _safe_bottom(screen, avoid_bottom) - base.height)
    return Rect(x=x, y=y, width=w, height=base.height)


def expanded_rect(
    screen: Rect,
    dock: DockState,
    width: int = DEFAULT_EXPANDED_WIDTH,
    height: int = DEFAULT_EXPANDED_HEIGHT,
    *,
    margin: int = DEFAULT_MARGIN,
    avoid_bottom: int = 0,
) -> Rect:
    """展开态菜单卡片矩形：停靠在对应侧边内侧，避开底部任务栏或 Toast。"""
    m = max(0, margin)
    bottom_pad = max(m, max(0, avoid_bottom))
    lim_w = max(1, screen.width - 2 * m) if screen.width > 2 * m else max(1, screen.width)
    safe_bottom = max(screen.y + 1, screen.y + screen.height - bottom_pad)
    min_y = min(screen.y + m, safe_bottom - 1)
    lim_h = max(1, safe_bottom - min_y)
    w, h = _clamp_int(width, 1, lim_w), _clamp_int(height, 1, lim_h)
    raw_x = screen.x + m if dock.edge == "left" else screen.x + screen.width - m - w
    x = _clamp_int(raw_x, screen.x, screen.x + max(0, screen.width - w))
    max_y = max(min_y, safe_bottom - h)
    y = _clamp_int(_dock_center_y(screen, dock) - h // 2, min_y, max_y)
    return Rect(x=x, y=y, width=w, height=h)


def snap_dock_after_drag(
    screen: Rect,
    pos: Point,
    *,
    avoid_bottom: int = 0,
    capsule_length: int = DEFAULT_CAPSULE_LENGTH,
    hover_offset: int = DEFAULT_HOVER_FOLLOW_OFFSET,
) -> DockState:
    """拖动松手后吸附到更近的左/右工作区边缘，并扣减胶囊半高与悬停余量以避让底栏。"""
    edge: EdgeSide = "left" if pos.x < screen.x + screen.width / 2 else "right"
    height = max(1, screen.height)
    raw_ratio = (pos.y - screen.y) / height
    max_ratio = CAPSULE_Y_RATIO_MAX
    if avoid_bottom > 0:
        h = _clamp_int(capsule_length, 1, height)
        safe_center = height - avoid_bottom - (h - h // 2) - max(0, hover_offset)
        max_ratio = min(CAPSULE_Y_RATIO_MAX, max(CAPSULE_Y_RATIO_MIN, safe_center / height))
    return DockState(edge=edge, y_ratio=clamp_y_ratio(raw_ratio, max_ratio=max_ratio))


def is_target_fullscreen(win: WindowInfo, *, is_maximized: bool = False) -> bool:
    """判断前景窗口是否全屏覆盖显示器（排除普通最大化窗口）。"""
    return is_fullscreen_window(win, is_maximized=is_maximized)


def point_in_rect(pos: Point, rect: Rect) -> bool:
    """判断点是否落在矩形范围内（左闭右开）。"""
    return rect.x <= pos.x < rect.x + rect.width and rect.y <= pos.y < rect.y + rect.height


def inflate_rect(rect: Rect, padding: int) -> Rect:
    """将矩形四边向外扩展 ``padding`` 像素（可为负，最小宽高为 1）。"""
    p = int(padding)
    return Rect(rect.x - p, rect.y - p, max(1, rect.width + 2 * p), max(1, rect.height + 2 * p))


def capsule_hot_zone(
    screen: Rect, dock: DockState, *, padding: int = DEFAULT_HIT_PADDING, avoid_bottom: int = 0
) -> Rect:
    """计算边缘条的鼠标悬停热区（比视觉胶囊略宽略高，便于触发且避让底栏）。"""
    base = hover_rect(screen, dock, avoid_bottom=avoid_bottom)
    pad = max(0, padding)
    x = screen.x if dock.edge == "left" else max(screen.x, base.x - pad)
    right = min(screen.x + screen.width, base.x + base.width + pad)
    safe_bottom = _safe_bottom(screen, avoid_bottom)
    top = min(max(screen.y, base.y - pad), safe_bottom - 1)
    bottom = min(safe_bottom, base.y + base.height + pad)
    return Rect(x=x, y=top, width=max(1, right - x), height=max(1, bottom - top))


def friendly_app_name(process_name: str) -> str:
    """把进程文件名转换为界面展示用的简短应用名。"""
    cleaned = process_name.strip()
    if not cleaned:
        return "未知应用"
    return _FRIENDLY_NAMES.get(cleaned.casefold()) or Path(cleaned).stem or cleaned


def is_private_process(
    process_name: str, private_apps: Collection[str] = DEFAULT_LOCAL_ONLY_APPS
) -> bool:
    """判断进程是否属于隐私保护应用（永不触发截图）。"""
    key = process_name.strip().casefold()
    if not key:
        return False
    return key in {a.strip().casefold() for a in (*DEFAULT_LOCAL_ONLY_APPS, *private_apps) if a}


def allows_target_capture(
    target: TargetInfo | None, private_apps: Collection[str] = DEFAULT_LOCAL_ONLY_APPS
) -> bool:
    """仅非隐私且能确认进程名的目标才允许截图；隐私应用只读元数据。"""
    name = "" if target is None or target.is_private else target.process_name.strip()
    return bool(name) and not is_private_process(name, private_apps)


def target_from_window(
    win: WindowInfo,
    *,
    profile: Profile | None = None,
    private_apps: Collection[str] = DEFAULT_LOCAL_ONLY_APPS,
) -> TargetInfo:
    """由 ``WindowInfo`` 与可选缓存记录构造只读 ``TargetInfo``。"""
    return TargetInfo(
        hwnd=win.hwnd,
        app_name=friendly_app_name(win.process_name),
        title=win.title,
        cached=profile is not None,
        manual=profile is not None and profile.source is ProfileSource.MANUAL,
        last_size=(profile.width, profile.height) if profile is not None else None,
        process_name=win.process_name,
        rect=win.rect,
        updated_at=profile.updated_at if profile is not None else None,
        is_private=is_private_process(win.process_name, private_apps),
    )


def _accepts_argument(fn: Callable[..., Any]) -> bool:
    try:
        params = inspect.signature(fn).parameters.values()
    except (TypeError, ValueError):
        return False
    return any(p.kind not in (Parameter.KEYWORD_ONLY, Parameter.VAR_KEYWORD) for p in params)


def _call_safely[T](fn: Callable[..., T] | None, label: str, *args: Any) -> T | None:
    if fn is None:
        return None
    try:
        return fn(*args)
    except Exception as exc:  # pragma: no cover - 防御外部 Win32 钩子异常
        logger.warning("%s失败: %s", label, exc)
        return None


class CapsuleController(QObject):
    """边缘隐藏条状态机控制器（Qt 信号驱动，不直接绘制界面）。"""

    phase_changed = Signal(CapsulePhase)
    fit_requested = Signal(int)
    arrange_requested = Signal()
    undo_requested = Signal()
    cycle_stack_requested = Signal()
    settings_requested = Signal()
    dock_changed = Signal(DockState)
    target_changed = Signal(object)

    def __init__(
        self,
        parent: QObject | None = None,
        *,
        screen: Rect = _DEFAULT_SCREEN,
        dock: DockState | None = None,
        enabled: bool = True,
        avoid_bottom: int = 0,
        hover_delay_ms: int = DEFAULT_HOVER_DELAY_MS,
        leave_delay_ms: int = DEFAULT_LEAVE_DELAY_MS,
        expand_on_hover: bool = False,
        hover_hit_padding: int = DEFAULT_HIT_PADDING,
        leave_buffer_px: int = DEFAULT_LEAVE_BUFFER_PX,
        target_finder: TargetFinder | None = None,
        fullscreen_checker: FullscreenChecker | None = None,
        profile_lookup: ProfileLookup | None = None,
        window_pid_finder: WindowPidFinder | None = None,
        own_pid: int | None = None,
        own_hwnds: Collection[int] = (),
        private_apps: Collection[str] = DEFAULT_LOCAL_ONLY_APPS,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        super().__init__(parent)
        self._screen, self._dock = screen, _normalize_dock(dock if dock else DockState())
        self._enabled, self._avoid_bottom = bool(enabled), max(0, int(avoid_bottom))
        self._hover_delay_ms, self._leave_delay_ms = max(0, hover_delay_ms), max(0, leave_delay_ms)
        self._expand_on_hover = bool(expand_on_hover)
        self._hover_hit_padding = max(0, hover_hit_padding)
        self._leave_buffer_px = max(0, leave_buffer_px)
        self._target_finder, self._fullscreen_checker = target_finder, fullscreen_checker
        self._profile_lookup, self._window_pid_finder = profile_lookup, window_pid_finder
        self._own_pid = os.getpid() if own_pid is None else own_pid
        self._own_hwnds: set[int] = {int(h) for h in own_hwnds}
        self._private_apps, self._clock = tuple(private_apps), clock
        self._phase = CapsulePhase.HIDDEN
        self._target: TargetInfo | None = None
        self._cursor_y: int | None = None
        self._external_suppressed = self._fullscreen_suppressed = False
        self._hover_entered_at: float | None = None
        self._leave_started_at: float | None = None
        self._hover_timer, self._leave_timer = QTimer(self), QTimer(self)
        self._hover_timer.setSingleShot(True)
        self._leave_timer.setSingleShot(True)
        self._hover_timer.timeout.connect(self.on_hover_timeout)
        self._leave_timer.timeout.connect(self.on_leave)

    @property
    def phase(self) -> CapsulePhase:
        return self._phase

    @property
    def dock(self) -> DockState:
        return self._dock

    @property
    def suppressed(self) -> bool:
        return self._external_suppressed or self._fullscreen_suppressed

    def current_target(self) -> TargetInfo | None:
        return self._target

    def _hot_zone(self) -> Rect:
        return capsule_hot_zone(
            self._screen,
            self._dock,
            padding=self._hover_hit_padding,
            avoid_bottom=self._avoid_bottom,
        )

    def current_rect(self) -> Rect | None:
        """按当前阶段返回对应视觉矩形；被抑制时返回 ``None``。"""
        if not self._enabled or self._phase is CapsulePhase.SUPPRESSED:
            return None
        if self._phase is CapsulePhase.HOVER:
            return hover_rect(
                self._screen, self._dock, self._cursor_y, avoid_bottom=self._avoid_bottom
            )
        if self._phase is CapsulePhase.EXPANDED:
            return expanded_rect(self._screen, self._dock, avoid_bottom=self._avoid_bottom)
        return hidden_rect(self._screen, self._dock, avoid_bottom=self._avoid_bottom)

    def hit_rect(self) -> Rect:
        """返回当前阶段对应的鼠标有效命中区。"""
        if self._phase is CapsulePhase.EXPANDED:
            card = expanded_rect(self._screen, self._dock, avoid_bottom=self._avoid_bottom)
            hit = inflate_rect(card, self._leave_buffer_px)
            if self._avoid_bottom:
                # 回收缓冲区也要让出底部，避免光标进入被保留的区域后菜单仍不收起。
                safe_bottom = _safe_bottom(self._screen, self._avoid_bottom)
                hit = replace(hit, height=min(hit.height, safe_bottom - hit.y))
            return hit
        return self._hot_zone()

    def set_screen(self, screen: Rect) -> None:
        self._screen = screen

    def set_avoid_bottom(self, avoid_bottom: int) -> None:
        self._avoid_bottom = max(0, int(avoid_bottom))

    def register_own_hwnd(self, hwnd: int) -> None:
        self._own_hwnds.add(int(hwnd))

    def set_dock(self, dock: DockState) -> None:
        normalized = _normalize_dock(dock)
        if normalized != self._dock:
            self._dock = normalized
            self.dock_changed.emit(normalized)

    def set_enabled(self, enabled: bool) -> None:
        if bool(enabled) == self._enabled:
            return
        self._enabled = bool(enabled)
        if not self._enabled:
            self._cancel_timers()
            self._transition(CapsulePhase.SUPPRESSED if self.suppressed else CapsulePhase.HIDDEN)

    def set_suppressed(self, suppressed: bool) -> None:
        """进入或退出避让态（如全屏、排布预览或 Toast 遮挡）。"""
        self._external_suppressed = bool(suppressed)
        self._sync_suppression()

    def _sync_suppression(self) -> None:
        if self.suppressed:
            self._cancel_timers()
            self._transition(CapsulePhase.SUPPRESSED)
        elif self._phase is CapsulePhase.SUPPRESSED:
            self._transition(CapsulePhase.HIDDEN)

    def _cancel_timers(self) -> None:
        self._hover_entered_at = self._leave_started_at = None
        self._hover_timer.stop()
        self._leave_timer.stop()

    def _transition(self, target: CapsulePhase) -> None:
        if target is not self._phase:
            self._phase = target
            self.phase_changed.emit(target)

    def _elapsed(self, since: float | None, delay_ms: int) -> bool:
        return since is not None and (self._clock() - since) * 1000.0 >= delay_ms

    def on_mouse(self, pos: Point) -> None:
        """响应鼠标坐标更新：驱动悬停吸附、展开保持与离开延迟回收。"""
        if not self._enabled or self._phase is CapsulePhase.SUPPRESSED:
            return
        self._cursor_y = pos.y
        if self._phase is CapsulePhase.EXPANDED:
            self._handle_mouse_in_expanded(pos)
        elif point_in_rect(pos, self.hit_rect()):
            self._handle_mouse_in_hot_zone()
        elif self._phase is CapsulePhase.HOVER:
            self.on_leave()

    def _handle_mouse_in_hot_zone(self) -> None:
        self._leave_started_at = None
        self._leave_timer.stop()
        if self._phase is CapsulePhase.HIDDEN:
            self.refresh_target()
            if self.suppressed:
                return
            self._transition(CapsulePhase.HOVER)
            self._hover_entered_at = self._clock()
            if self._expand_on_hover and self._hover_delay_ms <= 0:
                self.on_hover_timeout()
            elif self._expand_on_hover:
                self._hover_timer.start(self._hover_delay_ms)
        elif self._expand_on_hover and self._elapsed(self._hover_entered_at, self._hover_delay_ms):
            self.on_hover_timeout()

    def _handle_mouse_in_expanded(self, pos: Point) -> None:
        if point_in_rect(pos, self.hit_rect()) or point_in_rect(pos, self._hot_zone()):
            self._leave_started_at = None
            self._leave_timer.stop()
            return
        if self._leave_delay_ms <= 0 or self._elapsed(self._leave_started_at, self._leave_delay_ms):
            self.on_leave()
        elif self._leave_started_at is None:
            self._leave_started_at = self._clock()
            self._leave_timer.start(self._leave_delay_ms)

    def _expand_after_refresh(self) -> None:
        self._cancel_timers()
        self.refresh_target()
        if not self.suppressed:
            self._transition(CapsulePhase.EXPANDED)

    def on_hover_timeout(self) -> None:
        """悬停停留计时到期：非避让态下从隐藏/悬停展开为菜单。"""
        if self._enabled and self._phase is not CapsulePhase.SUPPRESSED:
            self._expand_after_refresh()

    def on_leave(self) -> None:
        """离开确认：从悬停或展开态回收到贴边隐藏态。"""
        self._cancel_timers()
        if self._phase in (CapsulePhase.HOVER, CapsulePhase.EXPANDED):
            self._transition(CapsulePhase.HIDDEN)

    def on_click(self) -> None:
        """点击边缘条：隐藏/悬停态下刷新目标并展开，展开态下再次点击则收起。"""
        if not self._enabled or self._phase is CapsulePhase.SUPPRESSED:
            return
        if self._phase is CapsulePhase.EXPANDED:
            self.on_leave()
        else:
            self._expand_after_refresh()

    def finish_drag(self, pos: Point) -> DockState:
        """结束拖动并吸附停靠侧边与高度，变化时发射 ``dock_changed``。"""
        self.set_dock(snap_dock_after_drag(self._screen, pos, avoid_bottom=self._avoid_bottom))
        return self._dock

    def refresh_target(self) -> TargetInfo | None:
        """刷新当前目标窗口（过滤本进程、更新全屏抑制状态，隐私应用只读元数据）。"""
        raw = _call_safely(self._target_finder, "获取边缘条目标窗口")
        if raw is None or self._is_own_window(raw.hwnd):
            raw = None
        self._update_fullscreen_suppression(raw)
        target = None if raw is None else self._normalize_target(raw)
        self._set_target(target)
        return target

    def _is_own_window(self, hwnd: int) -> bool:
        if hwnd <= 0 or hwnd in self._own_hwnds:
            return True
        return _call_safely(self._window_pid_finder, "查询窗口 PID", hwnd) == self._own_pid

    def _update_fullscreen_suppression(self, raw: TargetInfo | WindowInfo | None) -> None:
        is_fs = False
        if (fn := self._fullscreen_checker) is not None:
            if _accepts_argument(fn):
                is_fs = bool(_call_safely(fn, "全屏检测", raw)) if raw else False
            else:
                is_fs = bool(_call_safely(fn, "全屏检测"))
        elif isinstance(raw, WindowInfo):
            is_fs = is_target_fullscreen(raw)
        self._fullscreen_suppressed = is_fs
        self._sync_suppression()

    def _normalize_target(self, raw: TargetInfo | WindowInfo) -> TargetInfo:
        if isinstance(raw, TargetInfo):
            is_priv = raw.is_private or is_private_process(raw.process_name, self._private_apps)
            return replace(raw, is_private=is_priv) if is_priv != raw.is_private else raw
        profile = _call_safely(self._profile_lookup, "查询目标窗口配置缓存", raw)
        return target_from_window(raw, profile=profile, private_apps=self._private_apps)

    def _set_target(self, target: TargetInfo | None) -> None:
        if target != self._target:
            self._target = target
            self.target_changed.emit(target)

    def trigger_fit(self, *, confirm_if_changed: bool = True) -> int | None:
        """点击“适配当前”：复核目标句柄未变后再发射 ``fit_requested(hwnd)``。"""
        previous_hwnd = self._target.hwnd if self._target is not None else None
        latest = self.refresh_target()
        if latest is None or latest.hwnd <= 0:
            return None
        if confirm_if_changed and previous_hwnd is not None and latest.hwnd != previous_hwnd:
            return None
        self.fit_requested.emit(latest.hwnd)
        return latest.hwnd

    def trigger_arrange(self) -> None:
        self.arrange_requested.emit()

    def trigger_undo(self) -> None:
        self.undo_requested.emit()

    def trigger_cycle_stack(self) -> None:
        self.cycle_stack_requested.emit()

    def trigger_settings(self) -> None:
        self.settings_requested.emit()
