"""单张通知卡片：图标 + 标题 + 正文 + 至多 1 个操作按钮。

约束（与 ``ResultToast`` 一致）：``Tool`` + ``WindowDoesNotAcceptFocus`` +
``WA_ShowWithoutActivating``，弹出时绝不抢目标窗口的焦点；按钮不抢焦点但仍可点击、可被 UIA Invoke。
动效只有淡入淡出，没有位移；``rich_motion()`` 为假（系统关动画 / 远程会话 / 掉帧）时直接显隐。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import QEvent, QRectF, Qt, Signal
from PySide6.QtGui import (
    QAccessible,
    QAccessibleEvent,
    QColor,
    QEnterEvent,
    QFont,
    QFontMetrics,
    QPainter,
    QPen,
    QTextLayout,
    QTextOption,
)
from PySide6.QtWidgets import QHBoxLayout, QLabel, QLayout, QVBoxLayout

from wm.ui import icons, motion
from wm.ui.notify import Kind, Notification
from wm.ui.notify_layout import MAX_BODY_LINES, MAX_TITLE_LINES
from wm.ui.theme import Theme, flatten
from wm.ui.tokens import RADIUS, SIZE, SPACE
from wm.ui.widgets import Button, FlyoutSurface, text_label

CARD_WIDTH = 340  # 卡片本体宽度（逻辑像素，不含阴影外圈）
_ICON_SIZE = SIZE["icon"] + 2
_FADE_SPEED = "normal"

# kind → (图标名, Palette 前景字段, Palette 容器字段)；info 用强调色，容器取 info_bg
_KIND_STYLE: dict[Kind, tuple[str, str | None, str]] = {
    Kind.SUCCESS: ("check", "success", "success_bg"),
    Kind.INFO: ("info", None, "info_bg"),
    Kind.WARNING: ("warning", "caution", "caution_bg"),
    Kind.ERROR: ("error", "critical", "critical_bg"),
}
_ALERT_KINDS = frozenset({Kind.WARNING, Kind.ERROR})


TEXT_WIDTH = CARD_WIDTH - 2 * SPACE["lg"] - _ICON_SIZE - SPACE["md"]  # 文字列可用宽度


def elide_to_lines(text: str, font: QFont, width: int, max_lines: int) -> str:
    """按 ``width`` 折行，超过 ``max_lines`` 行时把最后保留的一行截断并加省略号。"""
    layout = QTextLayout(text, font)
    option = QTextOption()
    option.setWrapMode(QTextOption.WrapMode.WrapAtWordBoundaryOrAnywhere)
    layout.setTextOption(option)
    starts: list[int] = []
    layout.beginLayout()
    while (line := layout.createLine()).isValid():
        line.setLineWidth(width)
        starts.append(line.textStart())
    layout.endLayout()
    if len(starts) <= max_lines:
        return text
    cut = starts[max_lines - 1]
    tail = text[cut:].replace("\n", " ")
    return text[:cut] + QFontMetrics(font).elidedText(tail, Qt.TextElideMode.ElideRight, width)


def card_window_flags() -> Qt.WindowType:
    """通知卡片窗口标志（单独成函数，方便测试断言）。"""
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


class NotifyCard(FlyoutSurface):
    """一条通知对应一张卡片窗口。

    Signals:
        hover_changed (int, bool): 鼠标移入 / 移出（参数为通知 id），队列据此暂停 / 恢复倒计时。
        action_invoked (int): 点了操作按钮（回调已执行，调用方负责关闭该条）。
        faded_out (int): 淡出结束（或直接隐藏），可以销毁了。
    """

    _icon: QLabel | None = None  # 基类构造时会先回调 on_theme_changed，此时控件还没建好

    hover_changed = Signal(int, bool)
    action_invoked = Signal(int)
    faded_out = Signal(int)

    def __init__(self, note: Notification) -> None:
        super().__init__(card_window_flags())
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 通知")
        self.note_id = note.id
        self.kind = note.kind
        self._icon = QLabel()
        self._icon.setFixedSize(_ICON_SIZE, _ICON_SIZE)
        self._title = text_label("", "section", wrap=True)
        self._body = text_label("", "caption", wrap=True)
        self._set_clipped(self._title, note.title, MAX_TITLE_LINES)
        self._set_clipped(self._body, note.body, MAX_BODY_LINES)
        self._body.setVisible(bool(note.body))
        self._more = text_label("", "caption")
        self._more.hide()
        self._button: Button | None = None
        self._invoked = False

        texts = QVBoxLayout()
        texts.setContentsMargins(0, 0, 0, 0)
        texts.setSpacing(0)
        for w in (self._title, self._body, self._more):
            texts.addWidget(w)
        head = QHBoxLayout()
        head.setContentsMargins(0, 0, 0, 0)
        head.setSpacing(SPACE["md"])
        head.addWidget(self._icon, 0, Qt.AlignmentFlag.AlignTop)
        head.addLayout(texts, 1)

        e = self.shadow_extent()
        pad = SPACE["lg"]
        root = QVBoxLayout(self)
        root.setContentsMargins(e + pad, e + pad, e + pad, e + pad)
        root.setSpacing(SPACE["md"])
        # 极小工作区里要允许把卡片压矮（内容被裁剪），否则布局最小高度会顶破叠放槽位
        root.setSizeConstraint(QLayout.SizeConstraint.SetNoConstraint)
        root.addLayout(head)
        if note.action is not None:
            root.addLayout(self._build_action_row(note))
        self.setFixedWidth(CARD_WIDTH + 2 * e)
        self.setAccessibleName(" ".join(p for p in (note.title, note.body) if p))
        self._refresh_icon(self._theme)
        self.adjustSize()

    @staticmethod
    def _set_clipped(label: QLabel, text: str, max_lines: int) -> None:
        """限制行数并用省略号截断：卡片高度必须有上限，否则长文案会撑出叠放槽位互相重叠。"""
        label.ensurePolished()
        label.setText(elide_to_lines(text, label.font(), TEXT_WIDTH, max_lines))

    def _build_action_row(self, note: Notification) -> QHBoxLayout:
        action = note.action
        assert action is not None  # 调用方已判空；用断言保护不变量
        self._button = Button(
            action.label, "standard", on_click=self._make_invoker(action.callback)
        )
        # 与结果提示卡一致：不抢焦点，所以 Tab 到不了它；只能鼠标点击或被 UIA Invoke
        self._button.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self._button.setCursor(Qt.CursorShape.PointingHandCursor)
        self._button.setAccessibleName(action.label)
        row = QHBoxLayout()
        row.setContentsMargins(0, 0, 0, 0)
        row.addStretch(1)
        row.addWidget(self._button)
        return row

    def _make_invoker(self, callback: Callable[[], None]) -> Callable[[], None]:
        def invoke() -> None:
            # 立刻禁用 + 标志位：连点或 UIA 重复 Invoke 时，回调只能执行一次
            if self._invoked:
                return
            self._invoked = True
            if self._button is not None:
                self._button.setEnabled(False)
            callback()
            self.action_invoked.emit(self.note_id)

        return invoke

    # -- 只读状态（测试用） ------------------------------------------------

    @property
    def action_button(self) -> Button | None:
        return self._button

    @property
    def title_text(self) -> str:
        return self._title.text()

    @property
    def body_text(self) -> str:
        return self._body.text()

    @property
    def more_text(self) -> str:
        return self._more.text()

    # -- 内容更新 ----------------------------------------------------------

    def set_overflow(self, text: str) -> None:
        """在最后一张可见卡片上显示“还有 N 条”；空串隐藏。"""
        if text != self._more.text() or self._more.isVisible() != bool(text):
            self._more.setText(text)
            self._more.setVisible(bool(text))
            self.adjustSize()

    def limit_height(self, height: int) -> None:
        """卡片本体高度超过 ``height`` 时压到 ``height``（小工作区里保证 3 张叠得下）。"""
        if self.card_size()[1] > height:
            self.setFixedHeight(height + 2 * self.shadow_extent())

    def card_size(self) -> tuple[int, int]:
        """卡片本体（不含阴影外圈）宽高。"""
        s = self.surface_rect()
        return round(s.width()), round(s.height())

    def move_card_to(self, x: int, y: int) -> None:
        """让**卡片本体**左上角落在 ``(x, y)``（窗口比卡片多一圈阴影）。"""
        s = self.surface_rect()
        self.move(x - round(s.left()), y - round(s.top()))

    # -- 淡入 / 淡出（无位移） ---------------------------------------------

    def fade_in(self) -> None:
        self._fade_hiding = False
        self._fade.stop()
        if not motion.rich_motion():
            self.setWindowOpacity(1.0)
            self.show()
            self._announce()
            return
        start = self.windowOpacity() if self.isVisible() else 0.0
        self.setWindowOpacity(start)
        self._fade.setStartValue(start)
        self._fade.setEndValue(1.0)
        self._fade.setDuration(motion.duration(_FADE_SPEED))
        self._fade.setEasingCurve(motion.easing("decelerate"))
        self.show()
        self._fade.start()
        self._announce()

    def fade_out(self) -> None:
        if not self.isVisible() or not motion.rich_motion():
            self.hide()
            self.faded_out.emit(self.note_id)
            return
        self._fade_hiding = True
        self._fade.stop()
        self._fade.setStartValue(self.windowOpacity())
        self._fade.setEndValue(0.0)
        self._fade.setDuration(motion.duration("faster") * 2)
        self._fade.setEasingCurve(motion.easing("exit"))
        self._fade.start()

    def _on_fade(self, value: object) -> None:
        # 只改透明度：刻意不调用基类（基类会做上浮 / 下沉位移，这里禁止位移）
        if isinstance(value, float):
            self.setWindowOpacity(value)

    def _on_fade_finished(self) -> None:
        if self._fade_hiding:
            super()._on_fade_finished()
            self.faded_out.emit(self.note_id)

    def _announce(self) -> None:
        if self.kind in _ALERT_KINDS:
            QAccessible.updateAccessibility(QAccessibleEvent(self, QAccessible.Event.Alert))

    # -- 悬停 --------------------------------------------------------------

    def enterEvent(self, event: QEnterEvent) -> None:  # noqa: N802 - Qt 命名
        self.hover_changed.emit(self.note_id, True)
        super().enterEvent(event)

    def leaveEvent(self, event: QEvent) -> None:  # noqa: N802 - Qt 命名
        self.hover_changed.emit(self.note_id, False)
        super().leaveEvent(event)

    # -- 主题与绘制 --------------------------------------------------------

    def _colors(self, theme: Theme) -> tuple[str, str]:
        """(图标色, 容器底色)；全部来自调色板。"""
        _icon, fg_field, bg_field = _KIND_STYLE[self.kind]
        p = theme.p
        fg = theme.accent.text if fg_field is None else getattr(p, fg_field)
        return flatten(fg, p.window), flatten(getattr(p, bg_field), p.window)

    def _refresh_icon(self, theme: Theme) -> None:
        if self._icon is None:
            return
        name = _KIND_STYLE[self.kind][0]
        color, _bg = self._colors(theme)
        self._icon.setPixmap(icons.pixmap(name, color, _ICON_SIZE, dpr=self.devicePixelRatioF()))

    def on_theme_changed(self, theme: Theme) -> None:
        super().on_theme_changed(theme)
        self._refresh_icon(theme)

    def paint_content(self, painter: QPainter, card: QRectF) -> None:
        """用 kind 的容器色盖住卡片底（先于子控件绘制，文字仍在其上）。"""
        _fg, bg = self._colors(self._theme)
        r = float(RADIUS["flyout"])
        inner = card.adjusted(0.5, 0.5, -0.5, -0.5)
        painter.setBrush(QColor(bg))
        painter.setPen(QPen(QColor(self._theme.p.flyout_stroke), 1))
        painter.drawRoundedRect(inner, r, r)


__all__ = ["CARD_WIDTH", "NotifyCard", "card_window_flags"]
