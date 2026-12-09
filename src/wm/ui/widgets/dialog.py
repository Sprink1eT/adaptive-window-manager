"""``ConfirmDialog``：Fluent 风格的确认对话框（删除、覆盖等需要二次确认的操作）。

外观照 WinUI 3 的 ``ContentDialog``：

    ┌──────────────────────────────────────┐
    │  标题（subtitle 字阶 20 / 28）         │   ← flyout 底色
    │  说明文字（次要色，自动换行）           │
    ├──────────────────────────────────────┤
    │  [   确认（danger / primary）  ] [ 取消 ] │   ← 灰色按钮区（window 底色）
    └──────────────────────────────────────┘

为什么不用 ``QMessageBox``：它的图标、按钮顺序和字体都是系统原生风格，和整套 Fluent 界面不搭。
这里是无边框透明窗口 + 自绘阴影和圆角卡片（与 ``FlyoutSurface`` 同一套画法），
颜色全部来自 ``Theme``。

危险操作（``danger=True``）时确认按钮用 ``danger`` 变体，并把默认按钮放在“取消”上，
误按回车不会删东西；``Esc`` 永远等于取消。
"""

from __future__ import annotations

from PySide6.QtCore import QEvent, QObject, QPointF, QRectF, Qt, QTimer
from PySide6.QtGui import QColor, QKeyEvent, QPainter, QPainterPath, QPaintEvent, QPen, QShowEvent
from PySide6.QtWidgets import QDialog, QHBoxLayout, QProgressBar, QSizePolicy, QVBoxLayout, QWidget

from wm.ui.danger import HoldConfirm
from wm.ui.theme import Theme
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import ELEVATION, MOTION, RADIUS, SPACE
from wm.ui.widgets.base import Button, ThemeAware, text_label
from wm.ui.widgets.flyout import paint_shadow

# 1 px 描边画在像素中心，避免发虚
_HALF = QPointF(0, 0.5)

# 卡片宽度：WinUI ContentDialog 的宽度范围是 320–548，取一个能让两行中文说明舒展的值（4 px 栅格）
DIALOG_WIDTH = 448


class ConfirmDialog(QDialog, ThemeAware):
    """标题 + 说明 + 确认 / 取消。``exec()`` 返回 ``Accepted`` 表示用户确认。

    用法::

        if ConfirmDialog.ask(self, "删除配置", "确定要删除吗？", "删除", danger=True):
            ...
    """

    def __init__(
        self,
        title: str,
        text: str = "",
        confirm_text: str = "确定",
        cancel_text: str = "取消",
        *,
        danger: bool = True,
        hold: bool = False,
        single: bool = False,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent, Qt.WindowType.Dialog | Qt.WindowType.FramelessWindowHint)
        self.setObjectName("ConfirmDialog")
        self.setWindowTitle(title)
        self.setModal(True)
        # 透明窗口：圆角外和阴影圈要透出底下的界面
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self._theme = theme_manager().theme
        blur, dy, strength = ELEVATION["flyout"]
        self._blur, self._dy, self._strength = blur, dy, strength
        extent = blur + 2

        self.title_label = text_label(title, "subtitle", wrap=True)
        self.message_label = text_label(text, "secondary", wrap=True)
        self.message_label.setVisible(bool(text))
        self.message_label.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)

        self._hold = HoldConfirm() if hold else None
        self._hold_timer = QTimer(self)
        self._hold_timer.setInterval(MOTION["faster"])
        self._hold_timer.timeout.connect(self._tick_hold)
        self.confirm_button = Button(confirm_text, "danger" if danger else "primary")
        self.confirm_button.setObjectName("confirm.confirm")
        self.confirm_button.installEventFilter(self)
        self._single = single
        if hold:
            self.confirm_button.pressed.connect(self._press_hold)
            self.confirm_button.released.connect(self._release_hold)
        else:
            self.confirm_button.clicked.connect(self.accept)
        self.cancel_button = Button(cancel_text, on_click=self.reject)
        self.cancel_button.setObjectName("confirm.cancel")
        # 危险操作默认落在“取消”上；普通确认默认落在确认键上
        self.cancel_button.setAutoDefault(danger)
        self.cancel_button.setDefault(danger)
        self.confirm_button.setAutoDefault(not danger)
        self.confirm_button.setDefault(not danger)

        content = QWidget()
        body = QVBoxLayout(content)
        body.setContentsMargins(SPACE["xl"], SPACE["xl"], SPACE["xl"], SPACE["xl"])
        body.setSpacing(SPACE["md"])
        body.addWidget(self.title_label)
        body.addWidget(self.message_label)
        if hold:
            body.addWidget(
                text_label("按住确认按钮 2 秒；松开后需重新按住。", "caption", wrap=True)
            )
            self.progress = QProgressBar()
            self.progress.setObjectName("confirm.progress")
            self.progress.setAccessibleName("确认进度")
            self.progress.setRange(0, 100)
            self.progress.setValue(0)
            body.addWidget(self.progress)

        # 按钮区：WinUI 的两个按钮等宽平分，确认在左、取消在右
        self._footer = QWidget()
        buttons = QHBoxLayout(self._footer)
        buttons.setContentsMargins(SPACE["xl"], SPACE["xl"], SPACE["xl"], SPACE["xl"])
        buttons.setSpacing(SPACE["sm"])
        buttons.addWidget(self.confirm_button, 1)
        buttons.addWidget(self.cancel_button, 1)
        self.cancel_button.setVisible(not single)

        outer = QVBoxLayout(self)
        # 四周留出阴影圈；阴影向下偏，所以下边多留一点
        outer.setContentsMargins(extent, extent - dy // 2, extent, extent + dy // 2)
        outer.setSpacing(0)
        outer.addWidget(content)
        outer.addWidget(self._footer)
        self._footer.setSizePolicy(QSizePolicy.Policy.Preferred, QSizePolicy.Policy.Fixed)
        self.setFixedWidth(DIALOG_WIDTH + 2 * extent)
        # 对话框本身可接收焦点：打开时焦点落在对话框上，而不是第一个按钮（否则一打开就套着焦点框）；
        # 回车仍由 QDialog 交给默认按钮，Tab 照常在按钮间切换
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self._watch_theme()

    def eventFilter(self, watched: QObject, event: QEvent) -> bool:  # noqa: N802
        if (
            watched is self.confirm_button
            and event.type() == QEvent.Type.KeyPress
            and isinstance(event, QKeyEvent)
            and event.key() == Qt.Key.Key_Escape
        ):
            self.reject()
            return True
        return super().eventFilter(watched, event)

    def reject(self) -> None:
        self._release_hold()
        super().reject()

    def _press_hold(self) -> None:
        if self._hold is not None:
            self._hold.press()
            self._hold_timer.start()

    def _tick_hold(self) -> None:
        if self._hold is not None:
            confirmed = self._hold.tick()
            self.progress.setValue(round(self._hold.progress * 100))
            if confirmed:
                self._hold_timer.stop()
                self.accept()

    def _release_hold(self) -> None:
        self._hold_timer.stop()
        if self._hold is not None:
            self._hold.release()
            self.progress.setValue(round(self._hold.progress * 100))

    # ------------------------------------------------------------------ 主题 / 绘制

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def _card_rect(self) -> QRectF:
        layout = self.layout()
        if layout is None:
            return QRectF(self.rect())
        m = layout.contentsMargins()
        return QRectF(self.rect()).adjusted(m.left(), m.top(), -m.right(), -m.bottom())

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        p = self._theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        card = self._card_rect()
        r = float(RADIUS["flyout"])
        paint_shadow(painter, card, r, self._blur, self._dy, p.shadow, self._strength)

        shape = QPainterPath()
        shape.addRoundedRect(card.adjusted(0.5, 0.5, -0.5, -0.5), r, r)
        painter.fillPath(shape, QColor(p.flyout))
        # 底部按钮区：用最底层的 window 色（“灰色按钮区”），裁进卡片圆角里
        footer = QRectF(self._footer.geometry())
        painter.save()
        painter.setClipPath(shape)
        painter.fillRect(footer, QColor(p.window))
        painter.setPen(QPen(QColor(p.card_stroke), 1))
        painter.drawLine(footer.topLeft() + _HALF, footer.topRight() + _HALF)
        painter.restore()
        painter.setPen(QPen(QColor(p.flyout_stroke), 1))
        painter.setBrush(Qt.BrushStyle.NoBrush)
        painter.drawPath(shape)
        painter.end()

    def showEvent(self, event: QShowEvent) -> None:  # noqa: N802
        # 说明文字会换行：按固定宽度算出真实高度，多余高度不要分给按钮区
        layout = self.layout()
        if layout is not None:
            self.setFixedHeight(layout.totalHeightForWidth(self.width()))
        super().showEvent(event)
        (self.confirm_button if self._single else self.cancel_button).setFocus(
            Qt.FocusReason.OtherFocusReason
        )
        # 无边框窗口不会被系统居中：手动放到父窗口正中
        host = self.parentWidget()
        if host is not None:
            frame = host.window().frameGeometry()
            self.move(frame.center() - self.rect().center())

    # ------------------------------------------------------------------ 便捷入口

    @staticmethod
    def ask(
        parent: QWidget | None,
        title: str,
        text: str = "",
        confirm_text: str = "确定",
        *,
        danger: bool = True,
        cancel_text: str = "取消",
        hold: bool = False,
        single: bool = False,
    ) -> bool:
        """弹出对话框并等待；用户点确认返回 ``True``，取消 / Esc 返回 ``False``。"""
        dialog = ConfirmDialog(
            title,
            text,
            confirm_text,
            cancel_text,
            danger=danger,
            hold=hold,
            single=single,
            parent=parent,
        )
        try:
            return dialog.exec() == QDialog.DialogCode.Accepted
        finally:
            dialog.deleteLater()


__all__ = ["DIALOG_WIDTH", "ConfirmDialog"]
