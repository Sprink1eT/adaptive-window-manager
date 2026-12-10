"""统一通知核心：单一入口 ``show``、队列合并、气泡定位与水滴分离时间轴。

为什么集中在这里：以前通知散落在托盘系统气泡和各自的 toast 里，样式和位置都不统一。
本模块只放“不依赖具体绘制”的逻辑——队列、停留计时、定位、颈宽曲线；
58b 的渲染器通过 ``set_sink`` 接入后，水滴气泡与卡片栈即可直接消费这里的结果。
"""

from __future__ import annotations

import logging
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from enum import Enum
from typing import TYPE_CHECKING, Final, NamedTuple

from PySide6.QtCore import QCoreApplication, QEvent, QObject, QTimer

from wm.types import Rect
from wm.ui.edge_capsule_logic import DockState

if TYPE_CHECKING:
    from wm.ui.toast import ResultToast

logger = logging.getLogger(__name__)

MAX_VISIBLE: Final[int] = 3
DEFAULT_DURATION_MS: Final[int] = 4000
ERROR_DURATION_MS: Final[int] = 6000
_TICK_MS: Final[int] = 100
_FALLBACK_VISIBLE: Final[int] = 1  # 回退渲染器只有一张卡片
_STACK_GAP: Final[int] = 8
_EDGE_MARGIN: Final[int] = 16
_CAPSULE_CLEARANCE: Final[int] = 12  # 气泡与边缘条之间的留白
_DEFAULT_Y_RATIO: Final[float] = 0.5
# 水滴时间轴：t 为 0..1 的归一化进度，distance 为气泡与边缘条的间距（像素）
_NECK_BREAK_T: Final[float] = 0.6
_NECK_REF_DISTANCE: Final[float] = 48.0


class Kind(Enum):
    """通知类型，决定图标、配色与默认停留时长。"""

    SUCCESS = "success"
    INFO = "info"
    WARNING = "warning"
    ERROR = "error"


class Size(NamedTuple):
    """气泡尺寸（物理像素）。"""

    width: int
    height: int


@dataclass(frozen=True)
class NotifyAction:
    """通知上的单个操作按钮（如“撤销”“去改快捷键”）。"""

    label: str
    callback: Callable[[], None]


@dataclass
class Notification:
    """队列中的一条通知；``remaining_ms`` 随计时递减，悬停时暂停。"""

    id: int
    kind: Kind
    title: str
    body: str
    actions: tuple[NotifyAction, ...]
    duration_ms: int
    remaining_ms: int = 0
    hovered: bool = field(default=False, compare=False)

    @property
    def action(self) -> NotifyAction | None:
        """第一个操作按钮（任务书约定每条最多 1 个）。"""
        return self.actions[0] if self.actions else None


@dataclass(frozen=True)
class NotifySnapshot:
    """前端渲染所需的队列快照：可见条目 + 被合并的条数。"""

    visible: tuple[Notification, ...]
    overflow: int

    @property
    def overflow_text(self) -> str:
        """合并提示文案；没有溢出时为空串。"""
        return f"还有 {self.overflow} 条" if self.overflow > 0 else ""


Sink = Callable[[NotifySnapshot], None]


class NotifyManager:
    """通知队列：最多同时显示 ``MAX_VISIBLE`` 条，其余只计数。

    纯逻辑、不依赖 Qt 事件循环：计时由外部调用 ``tick`` 推进，便于单测。
    """

    def __init__(self, sink: Sink | None = None, max_visible: int = MAX_VISIBLE) -> None:
        self._items: list[Notification] = []
        self._next_id = 1
        self._default_visible = max_visible
        self._max_visible = max_visible
        self._sink = sink

    def set_sink(self, sink: Sink | None, max_visible: int | None = None) -> None:
        """替换前端 sink 并立即推送当前快照，保证后接入的渲染器不丢已有通知。

        ``max_visible`` 是该 sink 一次能同时展示的条数（回退卡片只有 1 张）；
        可见数必须与渲染能力一致，否则没真正展示过的条目也会被倒计时扣光。
        """
        self._sink = sink
        self._max_visible = max_visible or self._default_visible
        self._emit()

    def push(
        self,
        kind: Kind,
        title: str,
        body: str = "",
        actions: Sequence[NotifyAction] = (),
        duration_ms: int | None = None,
    ) -> int:
        """加入一条通知并返回 id。"""
        # 一条通知至多带 1 个按钮，多余的丢弃以免卡片撑得过高
        duration = duration_ms or (ERROR_DURATION_MS if kind is Kind.ERROR else DEFAULT_DURATION_MS)
        item = Notification(
            self._next_id, kind, title, body, tuple(actions[:1]), duration, duration
        )
        self._next_id += 1
        self._items.append(item)
        self._emit()
        return item.id

    def dismiss(self, notification_id: int) -> bool:
        """手动关闭一条；不存在返回 ``False``。"""
        before = len(self._items)
        self._items = [n for n in self._items if n.id != notification_id]
        changed = len(self._items) != before
        if changed:
            self._emit()
        return changed

    def set_hovered(self, notification_id: int, hovered: bool) -> None:
        """悬停时暂停该条的倒计时。"""
        for item in self._items:
            if item.id == notification_id:
                item.hovered = hovered

    def tick(self, elapsed_ms: int) -> None:
        """推进计时；悬停中的条目不扣时间，到期的条目移出队列。"""
        # 只给可见条目计时：排队条目晋升可见后才开始倒计时，避免未展示就过期
        for item in self._items[: self._max_visible]:
            if not item.hovered:
                item.remaining_ms -= elapsed_ms
        alive = [n for n in self._items if n.remaining_ms > 0]
        if len(alive) != len(self._items):
            self._items = alive
            self._emit()

    def snapshot(self) -> NotifySnapshot:
        """可见的是最早的 N 条（先来先显示），其余折叠为“还有 N 条”。"""
        visible = tuple(self._items[: self._max_visible])
        return NotifySnapshot(visible, max(0, len(self._items) - self._max_visible))

    def _emit(self) -> None:
        if self._sink is not None:
            self._sink(self.snapshot())


# -- 定位 --------------------------------------------------------------------


def _clamp(value: int, low: int, high: int) -> int:
    """夹到 ``[low, high]``；区间反转（屏幕比气泡还小）时以 ``low`` 为准。"""
    return low if high < low else max(low, min(value, high))


def layout_bubble(dock: DockState | None, screen: Rect, size: Size, index: int) -> Rect:
    """计算第 ``index`` 条气泡的位置，保证整体不出 ``screen``。

    边缘条开启（``dock`` 非空）：气泡贴在边缘条内侧，以边缘条高度比例为锚点，
    后面的条目沿垂直方向错开；关闭时在右下角自下而上堆叠成卡片栈。
    """
    step = size.height + _STACK_GAP
    if dock is None:
        x = screen.x + screen.width - size.width - _EDGE_MARGIN
        y = screen.y + screen.height - _EDGE_MARGIN - size.height - index * step
    else:
        gap = _EDGE_MARGIN + _CAPSULE_CLEARANCE
        x = screen.x + gap if dock.edge == "left" else screen.x + screen.width - size.width - gap
        anchor = screen.y + round(screen.height * dock.y_ratio) - size.height // 2
        # 先按整叠高度夹锚点，保证 0..MAX_VISIBLE-1 号在贴底时仍互不重叠
        stack_bottom = screen.y + screen.height - size.height - (MAX_VISIBLE - 1) * step
        y = _clamp(anchor, screen.y, stack_bottom) + min(index, MAX_VISIBLE - 1) * step
    x = _clamp(x, screen.x, screen.x + screen.width - size.width)
    y = _clamp(y, screen.y, screen.y + screen.height - size.height)
    return Rect(x, y, size.width, size.height)


# -- 水滴时间轴 --------------------------------------------------------------


def droplet_neck_width(t: float, distance: float, *, base: float) -> float:
    """水滴与边缘条之间“颈”的宽度：随时间单调变细，到临界点后断开为 0。

    距离越远断得越早（拉得越长颈越细）。返回值始终在 ``[0, base]``，
    且 ``t`` 足够大时严格等于 ``0.0``，渲染器据此判断“已断开”。
    """
    if base <= 0:
        return 0.0
    t = max(0.0, min(t, 1.0))
    stretch = 1.0 + max(0.0, distance) / _NECK_REF_DISTANCE
    break_t = _NECK_BREAK_T / stretch
    if t >= break_t:
        return 0.0
    remaining = 1.0 - t / break_t
    # 平方曲线：初期缓慢收窄、临近断开时迅速变细，更像表面张力
    return base * remaining * remaining


# -- 默认前端与全局入口 --------------------------------------------------------


class _Driver(QObject):
    """用 QTimer 推进全局队列计时；队列清空后自动停表。"""

    def __init__(self, manager: NotifyManager) -> None:
        super().__init__()
        self._manager = manager
        self._timer = QTimer(self)
        self._timer.setInterval(_TICK_MS)
        self._timer.timeout.connect(self._on_tick)

    def ensure_running(self) -> None:
        if not self._timer.isActive():
            self._timer.start()

    def _on_tick(self) -> None:
        self._manager.tick(_TICK_MS)
        if not self._manager.snapshot().visible:
            self._timer.stop()


_manager = NotifyManager()
_driver: _Driver | None = None


def manager() -> NotifyManager:
    """全局队列（58b 通过 ``manager().set_sink`` 接入渲染器）。"""
    return _manager


def set_sink(sink: Sink | None) -> None:
    """注册前端呈现；``None`` 表示恢复默认回退（结果卡片）。"""
    _manager.set_sink(sink)


def _toast_sink(snapshot: NotifySnapshot) -> None:
    """渲染器（58b）合入前的默认回退：用现有结果卡片显示最新一条，不丢通知。

    为什么不用系统托盘气泡：它的样式与位置不受控，也是本任务要移除的入口。
    """
    global _fallback_toast
    from PySide6.QtGui import QGuiApplication

    global _fallback_id
    if QGuiApplication.instance() is None:
        return
    if not snapshot.visible:
        if _fallback_toast is not None:
            _fallback_toast.close_toast()
        _fallback_id = None
        return
    from wm.ui.toast import ResultToast

    latest = snapshot.visible[-1]
    text = f"{latest.title}，{latest.body}" if latest.body else latest.title
    screen = QGuiApplication.primaryScreen()
    geo = screen.availableGeometry()
    dpr = screen.devicePixelRatio()
    area = Rect(
        round(geo.x() * dpr),
        round(geo.y() * dpr),
        round(geo.width() * dpr),
        round(geo.height() * dpr),
    )
    if _fallback_toast is None:
        _fallback_toast = ResultToast()
        # 悬停要同步暂停全局队列计时，否则卡片被按住时条目仍被扣时间并被关掉
        _fallback_hover.setParent(_fallback_toast)
        _fallback_toast.installEventFilter(_fallback_hover)
        # 倒计时结束（True）或用户点“保留”（False）都视为关闭当前通知
        _fallback_toast.keep_requested.connect(_dismiss_fallback)
    if latest.id == _fallback_id and _fallback_toast.mode == "result":
        # 首条没变（只是后面有新条目排队）：不能重置卡片，否则会清掉悬停暂停状态
        return
    _fallback_id = latest.id
    _fallback_toast.show_result(text, area, latest.remaining_ms)


class _HoverForwarder(QObject):
    """把回退卡片的鼠标进出转给队列，让队列与卡片只有一份“暂停”语义。"""

    def eventFilter(self, watched: QObject, event: QEvent) -> bool:  # noqa: N802 - Qt 命名
        if _fallback_id is not None and event.type() in (QEvent.Type.Enter, QEvent.Type.Leave):
            _manager.set_hovered(_fallback_id, event.type() == QEvent.Type.Enter)
        return False


_fallback_toast: ResultToast | None = None
_fallback_id: int | None = None
_fallback_hover = _HoverForwarder()


def _dismiss_fallback(auto: bool = False) -> None:
    """用户点“保留”：把对应通知移出队列，队列里下一条会自动接上。

    卡片自己的倒计时结束（``auto`` 为 True）一律忽略：过期只由 NotifyManager 说了算，
    否则悬停暂停了队列计时，卡片计时器却仍能单独把条目关掉。
    """
    if not auto and _fallback_id is not None:
        _manager.dismiss(_fallback_id)


def show(
    kind: Kind,
    title: str,
    body: str = "",
    action: NotifyAction | None = None,
    *,
    actions: Sequence[NotifyAction] = (),
) -> None:
    """显示一条通知（全应用唯一入口）；``action`` 与 ``actions`` 任选其一。"""
    global _driver
    if _manager._sink is None:
        _manager.set_sink(_toast_sink, max_visible=_FALLBACK_VISIBLE)
    merged = (action, *actions) if action is not None else tuple(actions)
    logger.info("通知[%s] %s %s", kind.value, title, body)
    _manager.push(kind, title, body, merged)
    if _driver is None and QCoreApplication.instance() is not None:
        _driver = _Driver(_manager)
    if _driver is not None:
        _driver.ensure_running()
