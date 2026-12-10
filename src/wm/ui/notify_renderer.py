"""通知渲染器：把 ``notify`` 队列的快照画成屏幕上的卡片。

- 边缘条开启：气泡贴在条体内侧（位置由 ``notify.layout_bubble`` 算）；
- 边缘条关闭：右下角卡片栈，扣除任务栏工作区；
- 最多同时 3 张，超出的在最后一张卡片上显示“还有 N 条”。

计时、合并、悬停暂停都在 ``notify`` 的队列里完成，本模块只负责呈现与转发鼠标悬停 / 点击。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import QObject
from PySide6.QtGui import QGuiApplication, QScreen

from wm.types import Rect
from wm.ui import notify
from wm.ui.edge_capsule_logic import DockState
from wm.ui.notify import NotifySnapshot
from wm.ui.notify_card import CARD_WIDTH, NotifyCard
from wm.ui.notify_layout import bubble_area, card_rects, uniform_height

DockProvider = Callable[[], DockState | None]
HoverSetter = Callable[[int, bool], None]


def _rect_of(screen: QScreen, *, available: bool) -> Rect:
    geo = screen.availableGeometry() if available else screen.geometry()
    return Rect(geo.x(), geo.y(), geo.width(), geo.height())


class NotifyRenderer(QObject):
    """通知卡片渲染器；``install()`` 后成为 ``notify`` 的 sink。

    Args:
        dock_provider: 返回当前边缘条停靠状态；边缘条关闭时返回 ``None``。
        set_hovered: 悬停转发目标，默认写入全局通知队列（测试可注入）。
        dismiss: 关闭某一条（点按钮后），默认走全局通知队列。
    """

    def __init__(
        self,
        dock_provider: DockProvider,
        *,
        set_hovered: HoverSetter | None = None,
        dismiss: Callable[[int], object] | None = None,
    ) -> None:
        super().__init__()
        self._dock_provider = dock_provider
        mgr = notify.manager()
        self._set_hovered = set_hovered or mgr.set_hovered
        self._dismiss = dismiss or mgr.dismiss
        self._cards: dict[int, NotifyCard] = {}
        self._fading: dict[int, NotifyCard] = {}
        self._visible_ids: list[int] = []

    # -- 安装 / 卸载 -------------------------------------------------------

    def install(self) -> None:
        """注册为通知 sink；此后 ``notify.show`` 走本渲染器，托盘不再弹系统气泡。"""
        notify.set_sink(self.render)

    def uninstall(self) -> None:
        """注销并立即销毁所有卡片（退出时调用）；幂等。"""
        notify.set_sink(None)
        for card in [*self._cards.values(), *self._fading.values()]:
            card.hide()
            card.deleteLater()
        self._cards.clear()
        self._fading.clear()
        self._visible_ids = []

    # -- 渲染 --------------------------------------------------------------

    def card(self, note_id: int) -> NotifyCard | None:
        """当前显示中的卡片（测试用）。"""
        return self._cards.get(note_id)

    def render(self, snapshot: NotifySnapshot) -> None:
        wanted = {n.id: n for n in snapshot.visible}
        for note_id in [i for i in self._cards if i not in wanted]:
            self._retire(note_id)
        created: list[NotifyCard] = []
        for note in snapshot.visible:
            if note.id not in self._cards:
                card = NotifyCard(note)
                card.hover_changed.connect(self._set_hovered)
                card.action_invoked.connect(self._on_action)
                card.faded_out.connect(self._on_faded_out)
                self._cards[note.id] = card
                created.append(card)
        self._visible_ids = [n.id for n in snapshot.visible]
        self._apply_overflow(snapshot)
        self._relayout()
        for card in created:
            card.fade_in()

    def _apply_overflow(self, snapshot: NotifySnapshot) -> None:
        last = self._visible_ids[-1] if self._visible_ids else None
        for note_id, card in self._cards.items():
            card.set_overflow(snapshot.overflow_text if note_id == last else "")

    def _retire(self, note_id: int) -> None:
        card = self._cards.pop(note_id)
        self._fading[note_id] = card
        card.fade_out()

    def _on_faded_out(self, note_id: int) -> None:
        card = self._fading.pop(note_id, None)
        if card is not None:
            card.deleteLater()

    def _on_action(self, note_id: int) -> None:
        self._dismiss(note_id)

    # -- 布局 --------------------------------------------------------------

    def _relayout(self) -> None:
        cards = [self._cards[i] for i in self._visible_ids if i in self._cards]
        screen = QGuiApplication.primaryScreen()
        if not cards or screen is None:
            return
        dock = self._dock_provider()
        area = bubble_area(
            _rect_of(screen, available=False), _rect_of(screen, available=True), dock
        )
        height = uniform_height([c.card_size()[1] for c in cards])
        rects = card_rects(len(cards), CARD_WIDTH, height, area, dock)
        for card, rect in zip(cards, rects, strict=True):
            # 卡片栈按底边对齐槽位，高度不同的卡片之间间距才一致；气泡则顶对齐
            offset = rect.height - card.card_size()[1] if dock is None else 0
            card.move_card_to(rect.x, rect.y + offset)


__all__ = ["NotifyRenderer"]
