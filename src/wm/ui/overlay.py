"""探测浮层：围在目标窗口外面的强调色边框 + 角落进度小卡片。

这个窗口必须做到三点，否则会干扰探测：

1. **鼠标穿透**（``Qt.WindowTransparentForInput``，对应 Win32 ``WS_EX_TRANSPARENT``）：
   用户的点击直接落到下面的窗口上。
2. **不抢焦点**（``Qt.WindowDoesNotAcceptFocus`` → ``WS_EX_NOACTIVATE``，再加
   ``WA_ShowWithoutActivating``）：目标窗口保持前台和键盘焦点，截图与 UIA 读的都是它。
3. **不在任务栏出现**（``Qt.Tool``）。

浮层窗口本身是透明的，只在边框和卡片位置画东西；整个窗口的范围是“边框矩形 ∪ 卡片矩形”。
所有输入坐标都是物理像素，内部用 ``geometry.physical_to_logical_rect`` 换成 Qt 逻辑坐标。
"""

from __future__ import annotations

from PySide6.QtCore import QRect, QRectF, Qt
from PySide6.QtGui import QColor, QFontMetrics, QPainter, QPaintEvent, QPen
from PySide6.QtWidgets import QWidget

from wm.types import Rect
from wm.ui.geometry import find_screen, physical_to_logical_rect, place_card, qt_screens
from wm.ui.theme import CardColors, card_colors, is_dark_mode, read_accent_color

BORDER_WIDTH = 3  # 边框粗细（逻辑像素，Qt 会按缩放比例放大）
_CARD_PADDING_X = 12
_CARD_PADDING_Y = 7
_CARD_RADIUS = 8.0


def overlay_window_flags() -> Qt.WindowType:
    """浮层窗口标志（单独成函数，方便测试断言）。"""
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowTransparentForInput
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


def _union(a: Rect, b: Rect) -> Rect:
    left = min(a.x, b.x)
    top = min(a.y, b.y)
    right = max(a.x + a.width, b.x + b.width)
    bottom = max(a.y + a.height, b.y + b.height)
    return Rect(left, top, right - left, bottom - top)


class ProbeOverlay(QWidget):
    """探测 / 微调时围住目标窗口的透明置顶浮层。"""

    def __init__(self) -> None:
        super().__init__(None, overlay_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 探测浮层")
        self._caption: str | None = None
        self._border_local = QRect()
        self._card_local = QRect()
        self._colors: CardColors = card_colors(False)

    @property
    def caption(self) -> str | None:
        """当前小卡片文字（``None`` 表示只画边框）。"""
        return self._caption

    def show_target(self, rect: Rect, caption: str | None) -> None:
        """在物理像素矩形 ``rect`` 外画边框，并在角落显示 ``caption``（``None`` 不显示卡片）。"""
        self._colors = card_colors(is_dark_mode(), read_accent_color())
        self._caption = caption

        screens = qt_screens()
        target = physical_to_logical_rect(rect, screens)
        # 边框画在目标窗口外侧，避免盖住窗口自己的边缘内容
        border = Rect(
            target.x - BORDER_WIDTH,
            target.y - BORDER_WIDTH,
            target.width + BORDER_WIDTH * 2,
            target.height + BORDER_WIDTH * 2,
        )
        whole = border
        card: Rect | None = None
        if caption:
            metrics = QFontMetrics(self.font())
            card_w = metrics.horizontalAdvance(caption) + _CARD_PADDING_X * 2
            card_h = metrics.height() + _CARD_PADDING_Y * 2
            screen = find_screen(rect.x + rect.width // 2, rect.y + rect.height // 2, screens)
            bounds = (
                Rect(screen.x, screen.y, screen.width, screen.height)
                if screen is not None
                else border
            )
            card = place_card(border, card_w, card_h, bounds)
            whole = _union(border, card)

        self.setGeometry(whole.x, whole.y, whole.width, whole.height)
        self._border_local = QRect(
            border.x - whole.x, border.y - whole.y, border.width, border.height
        )
        self._card_local = (
            QRect(card.x - whole.x, card.y - whole.y, card.width, card.height)
            if card is not None
            else QRect()
        )
        if not self.isVisible():
            self.show()
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        colors = self._colors

        # 1) 强调色边框：画笔中心线落在边框带中间，正好填满 BORDER_WIDTH 宽的一圈
        pen = QPen(QColor(colors.accent))
        pen.setWidth(BORDER_WIDTH)
        painter.setPen(pen)
        painter.setBrush(Qt.BrushStyle.NoBrush)
        half = BORDER_WIDTH / 2
        painter.drawRect(QRectF(self._border_local).adjusted(half, half, -half, -half))

        # 2) 进度小卡片
        if self._caption and not self._card_local.isNull():
            painter.setPen(QPen(QColor(colors.border), 1))
            painter.setBrush(QColor(colors.background))
            painter.drawRoundedRect(QRectF(self._card_local), _CARD_RADIUS, _CARD_RADIUS)
            painter.setPen(QColor(colors.text))
            painter.drawText(self._card_local, Qt.AlignmentFlag.AlignCenter, self._caption)
        painter.end()
