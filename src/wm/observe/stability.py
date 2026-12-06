"""摆放稳定性检测（纯逻辑，时间一律由参数传入，不读系统时钟）。

为什么要“稳定”才取样：用户拖窗口过程中的每一帧都不是他想要的布局，
只有“摆完、停手、也没去干别的”之后的那一刻才代表偏好。判定分两级：

* 单窗口：位置变化（或 MOVESIZEEND）后 ``SETTLE_S`` 内再无变化 → 记为“已调整”；
* 整个桌面：连续 ``QUIET_S`` 无任何可见窗口位置变化、且前台未切到别的应用 → 产出一个 ``Snapshot``。

产出前再过一组去噪过滤，每条过滤都有独立的拒绝原因（``last_reject``），便于测试与排查。
"""

from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from enum import Enum

from wm.arrange.geom import normalize_rect
from wm.observe.geometry import layout_similarity
from wm.types import Rect

SETTLE_S = 1.5  # 单窗口位置停止变化多久算“已调整”
QUIET_S = 8.0  # 整个桌面安静多久才取样
CREATE_GRACE_S = 3.0  # 窗口刚创建时系统会自己摆位置，这段时间的位移不算用户行为
MIN_MOVE_PX = 24  # 所有窗口位移都小于它，视为抖动/误触
DEDUP_IOU = 0.95  # 与上一条快照太像就不重复记
SELF_TAIL_S = 1.0  # 本软件 apply 结束后，系统事件还会延迟到达，多忽略一小会儿
MIN_WINDOWS = 2
# 排除名单：进程名（小写，含 .exe）。本软件自身的进程名由适配层再补充
DEFAULT_EXCLUDED = frozenset({"taskmgr.exe", "adaptivewm.exe", "awm.exe"})

_NEVER = float("-inf")


class EventKind(Enum):
    """输入事件种类。"""

    LOCATION = "location"  # EVENT_OBJECT_LOCATIONCHANGE
    MOVESIZEEND = "movesizeend"  # EVENT_SYSTEM_MOVESIZEEND
    FOCUS = "focus"  # 前台切换，app_id 为新的前台应用
    CREATE = "create"  # 窗口出现


@dataclass(frozen=True)
class WindowEvent:
    """一条窗口事件：``(t, hwnd, app_id, rect, kind)``。"""

    t: float
    hwnd: int
    app_id: str
    rect: Rect | None
    kind: EventKind


@dataclass(frozen=True)
class DesktopWindow:
    """某一时刻桌面上的一个窗口（不含标题）。"""

    hwnd: int
    app_id: str
    rect: Rect
    maximized: bool = False
    fullscreen: bool = False
    minimized: bool = False


@dataclass(frozen=True)
class DesktopState:
    """桌面快照输入：``windows`` 按 Z 序从最上层到最下层排列。"""

    windows: tuple[DesktopWindow, ...]
    work_area: Rect
    resolution: tuple[int, int]
    dpi: int
    foreground_app: str | None = None


@dataclass(frozen=True)
class SnapshotWindow:
    """快照中的一个窗口。``hwnd`` 只用于当场匹配实时请求，不会入库。"""

    hwnd: int
    app_id: str
    norm_rect: tuple[float, float, float, float]
    z_order: int
    adjusted: bool


@dataclass(frozen=True)
class Snapshot:
    """一次稳定摆放的快照。

    Attributes:
        t: 产出时刻；``first_change_t`` / ``last_change_t``: 这一轮摆放里第一次/最后一次位置变化。
        displacement_px: 每个窗口相对上一次基线的最大边位移，供 gain 规则判断“动了几个窗口”。
    """

    t: float
    first_change_t: float
    last_change_t: float
    windows: tuple[SnapshotWindow, ...]
    work_area: Rect
    resolution: tuple[int, int]
    dpi: int
    displacement_px: Mapping[int, int] = field(default_factory=dict)

    @property
    def app_ids(self) -> tuple[str, ...]:
        return tuple(sorted(w.app_id for w in self.windows))

    @property
    def adjusted_count(self) -> int:
        return sum(1 for w in self.windows if w.adjusted)


@dataclass
class _WinState:
    first_seen: float
    rect: Rect  # 最近一次观察到的矩形
    baseline: Rect  # 上一次产出/重置时的矩形，用于计算位移
    last_move_t: float | None = None
    pending: bool = False  # 有位置变化尚未“稳定”
    adjusted: bool = False


def max_edge_shift(a: Rect, b: Rect) -> int:
    """两个矩形四条边的最大位移（像素）。"""
    return max(
        abs(a.x - b.x),
        abs(a.y - b.y),
        abs(a.x + a.width - b.x - b.width),
        abs(a.y + a.height - b.y - b.height),
    )


def _proc(app_id: str) -> str:
    return app_id.split(":", 1)[0].lower()


# 各条过滤：返回拒绝原因，通过返回 None。顺序即检查顺序。
_Filter = Callable[["StabilityDetector", DesktopState, list[DesktopWindow]], str | None]


def _too_few(_d: StabilityDetector, _s: DesktopState, wins: list[DesktopWindow]) -> str | None:
    return "too_few_windows" if len(wins) < MIN_WINDOWS else None


def _bad_state(_d: StabilityDetector, _s: DesktopState, wins: list[DesktopWindow]) -> str | None:
    # 最小化窗口在 _sync_windows/_emit 里已被整体忽略（常驻后台的应用很多，不能因它们拒绝取样）
    bad = any(w.maximized or w.fullscreen for w in wins)
    return "maximized_or_fullscreen" if bad else None


def _small_move(d: StabilityDetector, _s: DesktopState, wins: list[DesktopWindow]) -> str | None:
    shifts = [max_edge_shift(w.rect, d._known[w.hwnd].baseline) for w in wins]
    return "small_displacement" if all(s < MIN_MOVE_PX for s in shifts) else None


_FILTERS: tuple[_Filter, ...] = (_too_few, _bad_state, _small_move)


class StabilityDetector:
    """把窗口事件流 + 周期性桌面状态变成“稳定摆放快照”。"""

    def __init__(
        self,
        *,
        settle_s: float = SETTLE_S,
        quiet_s: float = QUIET_S,
        create_grace_s: float = CREATE_GRACE_S,
        excluded: frozenset[str] = DEFAULT_EXCLUDED,
    ) -> None:
        self._settle_s = settle_s
        self._quiet_s = quiet_s
        self._grace_s = create_grace_s
        self._excluded = frozenset(x.lower() for x in excluded)
        self._known: dict[int, _WinState] = {}
        self._env: tuple[Rect, tuple[int, int], int] | None = None
        self._initialized = False
        self._self_moving = False
        self._self_until = _NEVER
        self._fg_app: str | None = None
        self._first_change_t: float | None = None
        self._last_change_t: float | None = None
        self._last_snapshot: Snapshot | None = None
        self.last_reject: str | None = None

    # --- 外部标记 ---

    def set_self_moving(self, moving: bool, now: float) -> None:
        """本软件正在 apply 窗口排布；期间及结束后一小会儿的位移不算用户行为。"""
        self._self_moving = moving
        if moving:
            # 排布后桌面已不是上一条快照的样子：用户之后撤销回去的摆法不能被当成“重复”丢掉
            self._last_snapshot = None
        else:
            self._self_until = now + SELF_TAIL_S

    def _is_self(self, now: float) -> bool:
        return self._self_moving or now < self._self_until

    def reset(self) -> None:
        """丢弃全部进行中的状态（暂停/关闭观察时用）；保留上一条快照用于去重。"""
        self._known.clear()
        self._initialized = False
        self._env = None
        self._first_change_t = None
        self._last_change_t = None

    # --- 事件输入 ---

    def feed(self, event: WindowEvent) -> None:
        """喂入一条窗口事件。"""
        if event.kind is EventKind.FOCUS:
            self._on_focus(event)
            return
        if event.app_id and _proc(event.app_id) in self._excluded:
            return
        state = self._known.get(event.hwnd)
        if state is None:
            # 事件早于首次 tick：当作新窗口登记，创建宽限期内的位移一律忽略
            if event.rect is None:
                return
            self._known[event.hwnd] = _WinState(event.t, event.rect, event.rect)
            return
        if event.kind is EventKind.CREATE or event.rect is None:
            return
        self._observe_rect(state, event.rect, event.t)

    def _on_focus(self, event: WindowEvent) -> None:
        if event.app_id and event.app_id != self._fg_app:
            if self._fg_app is not None and self._last_change_t is not None:
                self._last_change_t = max(self._last_change_t, event.t)
            self._fg_app = event.app_id

    def _observe_rect(self, state: _WinState, rect: Rect, now: float) -> None:
        if rect == state.rect:
            return
        state.rect = rect
        if self._is_self(now) or now - state.first_seen < self._grace_s:
            # 我们自己搬的 / 系统刚创建时自己摆的：只更新基线，不算用户调整
            state.baseline = rect
            state.pending = False
            return
        state.pending = True
        state.last_move_t = now
        if self._first_change_t is None:
            self._first_change_t = now
        self._last_change_t = now

    # --- 周期推进 ---

    def tick(self, now: float, desktop: DesktopState) -> Snapshot | None:
        """推进时间并（可能）产出快照。建议每 0.5 s 调一次。"""
        if self._env_changed(desktop):
            self._reset_cycle(now, desktop)
            self.last_reject = "env_changed"
            return None
        self._sync_windows(now, desktop)
        if desktop.foreground_app and desktop.foreground_app != self._fg_app:
            self._on_focus(WindowEvent(now, 0, desktop.foreground_app, None, EventKind.FOCUS))
        self._settle(now)
        if self._is_self(now) or not self._quiet(now):
            return None
        return self._emit(now, desktop)

    def _env_changed(self, desktop: DesktopState) -> bool:
        env = (desktop.work_area, desktop.resolution, desktop.dpi)
        changed = self._env is not None and env != self._env
        self._env = env
        return changed

    def _reset_cycle(self, now: float, desktop: DesktopState) -> None:
        """分辨率/DPI/工作区变了：旧基线失去意义，整体重来。"""
        self._known.clear()
        self._initialized = False
        self._first_change_t = None
        self._last_change_t = None
        self._sync_windows(now, desktop)

    def _sync_windows(self, now: float, desktop: DesktopState) -> None:
        first_pass = not self._initialized
        self._initialized = True
        alive = set()
        for w in desktop.windows:
            if _proc(w.app_id) in self._excluded or w.minimized:
                continue  # 最小化窗口的矩形是 (-32000,-32000)，最小化/还原都不是用户的“摆放”
            alive.add(w.hwnd)
            state = self._known.get(w.hwnd)
            if state is None:
                # 第一次 tick 时已经存在的窗口视为“很久以前创建”，之后新出现的才有宽限期
                seen = _NEVER if first_pass else now
                self._known[w.hwnd] = _WinState(seen, w.rect, w.rect)
            else:
                self._observe_rect(state, w.rect, now)
        for hwnd in set(self._known) - alive:
            del self._known[hwnd]

    def _settle(self, now: float) -> None:
        for state in self._known.values():
            if (
                state.pending
                and state.last_move_t is not None
                and now - state.last_move_t >= self._settle_s
            ):
                state.pending = False
                state.adjusted = True

    def _quiet(self, now: float) -> bool:
        if self._last_change_t is None:
            return False
        if any(s.pending for s in self._known.values()):
            return False
        if not any(s.adjusted for s in self._known.values()):
            return False
        return now - self._last_change_t >= self._quiet_s

    # --- 产出 ---

    def _emit(self, now: float, desktop: DesktopState) -> Snapshot | None:
        wins = [
            w
            for w in desktop.windows
            if _proc(w.app_id) not in self._excluded and w.hwnd in self._known and not w.minimized
        ]
        reason = next((r for f in _FILTERS if (r := f(self, desktop, wins)) is not None), None)
        first = self._first_change_t if self._first_change_t is not None else now
        last = self._last_change_t if self._last_change_t is not None else now
        snap = None
        if reason is None:
            snap = self._build(now, first, last, desktop, wins)
            if self._is_duplicate(snap):
                reason, snap = "duplicate", None
        self.last_reject = reason
        self._consume(rebase=reason != "small_displacement")
        if snap is not None:
            self._last_snapshot = snap
        return snap

    def _build(
        self,
        now: float,
        first: float,
        last: float,
        desktop: DesktopState,
        wins: list[DesktopWindow],
    ) -> Snapshot:
        out = []
        shifts: dict[int, int] = {}
        for z, w in enumerate(wins):
            st = self._known[w.hwnd]
            shifts[w.hwnd] = max_edge_shift(w.rect, st.baseline)
            out.append(
                SnapshotWindow(
                    hwnd=w.hwnd,
                    app_id=w.app_id,
                    norm_rect=normalize_rect(w.rect, desktop.work_area),
                    z_order=z,
                    adjusted=st.adjusted,
                )
            )
        return Snapshot(
            t=now,
            first_change_t=first,
            last_change_t=last,
            windows=tuple(out),
            work_area=desktop.work_area,
            resolution=desktop.resolution,
            dpi=desktop.dpi,
            displacement_px=shifts,
        )

    def _is_duplicate(self, snap: Snapshot) -> bool:
        prev = self._last_snapshot
        if prev is None or prev.app_ids != snap.app_ids:
            return False
        sim = layout_similarity(
            [(w.app_id, w.norm_rect) for w in prev.windows],
            [(w.app_id, w.norm_rect) for w in snap.windows],
        )
        return sim > DEDUP_IOU

    def _consume(self, *, rebase: bool) -> None:
        """这一轮已处理完：清掉“已调整”标记，等待下一轮用户操作。"""
        for st in self._known.values():
            st.adjusted = False
            st.pending = False
            if rebase:
                st.baseline = st.rect
        self._first_change_t = None
        self._last_change_t = None
