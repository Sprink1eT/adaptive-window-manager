"""探测浮层：围在目标窗口外的双层强调色边框 + 全屏聚光压暗 + 胶囊进度卡片。

这个窗口必须做到三点，否则会干扰探测：

1. **鼠标穿透**（``Qt.WindowTransparentForInput``，对应 Win32 ``WS_EX_TRANSPARENT``）：
   用户的点击直接落到下面的窗口上。
2. **不抢焦点**（``Qt.WindowDoesNotAcceptFocus`` → ``WS_EX_NOACTIVATE``，再加
   ``WA_ShowWithoutActivating``）：目标窗口保持前台和键盘焦点，截图与 UIA 读的都是它。
3. **不在任务栏出现**（``Qt.Tool``）。

视觉分三层（都在同一套 flags 下，互不抢焦点）：

- **边框**：在 ``BORDER_WIDTH`` 宽的带子里画“外圈低透明度柔光 + 内圈 2px 锐利强调线”，
  并做 0.65 ↔ 1.0 的低频呼吸；微调模式（``caption=None``）下窗口几何**严格等于**边框矩形，
  所以柔光不能画出带子之外（单测 ``test_overlay_flags_geometry_and_paint`` 会断言几何）。
- **聚光压暗**：40% 压暗必须铺满整屏，而浮层窗口不能比边框大，所以另开一个同 flags 的
  全屏窗口（``_SpotlightDim``），在目标窗口处挖洞、洞外再画一圈呼吸高亮。
- **进度胶囊**：``caption`` 非空时在窗口外侧画圆角胶囊：左侧强调色圆点 + 等宽进度文字 +
  右侧 ``Esc`` 键帽。

所有输入坐标都是物理像素，内部用 ``geometry.physical_to_logical_rect`` 换成 Qt 逻辑坐标。
"""

from __future__ import annotations

import math

from PySide6.QtCore import QPointF, QRect, QRectF, Qt
from PySide6.QtGui import QColor, QFontMetrics, QPainter, QPainterPath, QPaintEvent, QPen
from PySide6.QtWidgets import QWidget

from wm.types import Rect
from wm.ui.geometry import find_screen, physical_to_logical_rect, place_card, qt_screens
from wm.ui.theme import CardColors, card_colors, is_dark_mode, read_accent_color
from wm.ui.tokens import MOTION_PULSE_MS, TYPE_BADGE_MONO, animations_enabled, make_font
from wm.ui.widgets import PhaseClock

BORDER_WIDTH = 3  # 边框粗细（逻辑像素，Qt 会按缩放比例放大）
_BORDER_RADIUS = 4.0
_CARD_PADDING_X = 12
_CARD_PADDING_Y = 8
_CARD_RADIUS = 10.0
_DOT_DIAMETER = 6
_GAP = 8
_KEYCAP_PADDING_X = 6
_KEYCAP_RADIUS = 4.0
_DIM_ALPHA = 0.40  # 聚光压暗的不透明度
_BREATH_MIN = 0.65  # 呼吸高亮的最低不透明度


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


def _split_caption(caption: str) -> tuple[str, str, str]:
    """``正在测量 第 3 步 · 1280×860 · Esc 取消`` → ``(正文, "Esc", "取消")``。

    末尾的 ``Esc`` 单独渲染成键帽，正文里就不再重复写一遍；文案里没有 ``Esc`` 时键帽为空。
    """
    parts = [part.strip() for part in caption.split("·") if part.strip()]
    if parts and parts[-1].lower().startswith("esc"):
        last = parts.pop()
        return " · ".join(parts), "Esc", last[3:].strip()
    return caption, "", ""


class _SpotlightDim(QWidget):
    """全屏聚光遮罩：40% 压暗 + 目标处挖洞 + 洞外一圈呼吸高亮。

    做成独立窗口的原因见模块说明：浮层本体的几何被单测钉死成“边框矩形”，压暗铺不开。
    父对象设成浮层本身，这样浮层隐藏 / 销毁时它跟着一起消失，不会漏一层黑幕在屏幕上。
    """

    def __init__(self, parent: QWidget) -> None:
        super().__init__(parent, overlay_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self._hole = QRect()
        self._accent = "#0078D4"
        self._breath = 1.0

    def set_target(self, screen: Rect, hole: Rect, accent: str) -> None:
        """``screen`` / ``hole`` 都是逻辑坐标；``hole`` 是要挖亮的区域（边框矩形）。"""
        self.setGeometry(screen.x, screen.y, screen.width, screen.height)
        self._hole = QRect(hole.x - screen.x, hole.y - screen.y, hole.width, hole.height)
        self._accent = accent
        self.update()

    def set_breath(self, value: float) -> None:
        self._breath = value
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        # 奇偶填充：整屏矩形 + 目标洞 → 洞里不压暗
        path = QPainterPath()
        path.addRect(QRectF(self.rect()))
        path.addRoundedRect(QRectF(self._hole), _BORDER_RADIUS, _BORDER_RADIUS)
        path.setFillRule(Qt.FillRule.OddEvenFill)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.fillPath(path, QColor(0, 0, 0, round(255 * _DIM_ALPHA)))

        glow = QColor(self._accent)
        glow.setAlpha(round(255 * 0.55 * self._breath))
        painter.setPen(QPen(glow, 2.0))
        painter.setBrush(Qt.BrushStyle.NoBrush)
        hole = QRectF(self._hole).adjusted(-3.0, -3.0, 3.0, 3.0)
        painter.drawRoundedRect(hole, _BORDER_RADIUS + 3, _BORDER_RADIUS + 3)
        painter.end()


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
        self._breath = 1.0
        # 胶囊里的三段文字（正文 / 键帽 / 尾巴），尺寸在 show_target 里算好
        self._capsule: tuple[str, str, str] = ("", "", "")
        self._card_font = make_font(TYPE_BADGE_MONO, mono=True)
        self._dim = _SpotlightDim(self)
        self._clock = PhaseClock(MOTION_PULSE_MS, self._on_phase, self)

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
        screen = find_screen(rect.x + rect.width // 2, rect.y + rect.height // 2, screens)
        bounds = (
            Rect(screen.x, screen.y, screen.width, screen.height) if screen is not None else border
        )

        whole = border
        card: Rect | None = None
        if caption:
            card_w, card_h = self._layout_capsule(caption)
            card = place_card(border, card_w, card_h, bounds)
            whole = _union(border, card)
        else:
            self._capsule = ("", "", "")

        self.setGeometry(whole.x, whole.y, whole.width, whole.height)
        self._border_local = QRect(
            border.x - whole.x, border.y - whole.y, border.width, border.height
        )
        self._card_local = (
            QRect(card.x - whole.x, card.y - whole.y, card.width, card.height)
            if card is not None
            else QRect()
        )

        # 聚光压暗只在探测（有进度卡片）时出现；微调纯边框模式保持画面干净
        if caption and screen is not None:
            self._dim.set_target(bounds, border, self._colors.accent)
            if not self._dim.isVisible():
                self._dim.show()
            self._start_breath()
        else:
            self._stop_breath()
            if self._dim.isVisible():
                self._dim.hide()

        if not self.isVisible():
            self.show()
        self.raise_()  # 边框与胶囊必须压在遮罩之上
        self.update()

    def _layout_capsule(self, caption: str) -> tuple[int, int]:
        """拆文案并算出胶囊尺寸（画的时候按同样的顺序排版）。"""
        main, keycap, tail = _split_caption(caption)
        self._capsule = (main, keycap, tail)
        metrics = QFontMetrics(self._card_font)
        width = _CARD_PADDING_X * 2 + _DOT_DIAMETER + _GAP + metrics.horizontalAdvance(main)
        if keycap:
            width += _GAP + metrics.horizontalAdvance(keycap) + _KEYCAP_PADDING_X * 2
            if tail:
                width += _GAP + metrics.horizontalAdvance(tail)
        height = metrics.height() + 2 + _CARD_PADDING_Y * 2
        return width, height

    def _start_breath(self) -> None:
        if animations_enabled() and not self._clock.running():
            self._clock.start()

    def _stop_breath(self) -> None:
        if self._clock.running():
            self._clock.stop()
        self._breath = 1.0
        self._dim.set_breath(1.0)

    def _on_phase(self, phase: float) -> None:
        """呼吸：相位走一个完整正弦，亮度在 0.65 ↔ 1.0 之间平滑往返。"""
        strength = 0.5 - 0.5 * math.cos(2 * math.pi * phase)
        self._breath = _BREATH_MIN + (1.0 - _BREATH_MIN) * strength
        self._dim.set_breath(self._breath)
        self.update()

    def hideEvent(self, event: object) -> None:  # noqa: N802 - Qt 命名
        """隐藏时必须停掉呼吸定时器，否则后台一直空转。"""
        super().hideEvent(event)  # type: ignore[arg-type]
        self._stop_breath()
        if self._dim.isVisible():
            self._dim.hide()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        colors = self._colors

        # 1) 双层边框：外圈低透明度柔光铺满整条带子，内圈 2px 锐利强调线跟着呼吸
        band = QRectF(self._border_local)
        half = BORDER_WIDTH / 2.0
        glow = QColor(colors.accent)
        glow.setAlpha(round(255 * 0.30))
        painter.setPen(QPen(glow, BORDER_WIDTH))
        painter.setBrush(Qt.BrushStyle.NoBrush)
        painter.drawRoundedRect(
            band.adjusted(half, half, -half, -half), _BORDER_RADIUS, _BORDER_RADIUS
        )
        line = QColor(colors.accent)
        line.setAlpha(round(255 * self._breath))
        painter.setPen(QPen(line, 2.0))
        inner_radius = max(1.0, _BORDER_RADIUS - 2.0)
        painter.drawRoundedRect(band.adjusted(2.0, 2.0, -2.0, -2.0), inner_radius, inner_radius)

        # 2) 进度胶囊
        if self._caption and not self._card_local.isNull():
            self._paint_capsule(painter)
        painter.end()

    def _paint_capsule(self, painter: QPainter) -> None:
        """圆角胶囊：左侧强调色圆点 + 等宽进度文字 + 右侧 Esc 键帽。"""
        colors = self._colors
        card = QRectF(self._card_local)
        main, keycap, tail = self._capsule
        metrics = QFontMetrics(self._card_font)

        painter.setPen(QPen(QColor(colors.border), 1))
        painter.setBrush(QColor(colors.background))
        painter.drawRoundedRect(card.adjusted(0.5, 0.5, -0.5, -0.5), _CARD_RADIUS, _CARD_RADIUS)

        x = card.left() + _CARD_PADDING_X
        center_y = card.center().y()
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(colors.accent))
        radius = _DOT_DIAMETER / 2.0
        painter.drawEllipse(QPointF(x + radius, center_y), radius, radius)
        x += _DOT_DIAMETER + _GAP

        painter.setFont(self._card_font)
        painter.setPen(QColor(colors.text))
        align = int(Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft)
        main_w = metrics.horizontalAdvance(main)
        painter.drawText(QRectF(x, card.top(), main_w, card.height()), align, main)
        x += main_w

        if keycap:
            x += _GAP
            keycap_w = metrics.horizontalAdvance(keycap) + _KEYCAP_PADDING_X * 2
            keycap_h = metrics.height() + 2.0
            keycap_rect = QRectF(x, center_y - keycap_h / 2.0, keycap_w, keycap_h)
            painter.setPen(QPen(QColor(colors.border), 1))
            painter.setBrush(QColor(colors.button))
            painter.drawRoundedRect(keycap_rect, _KEYCAP_RADIUS, _KEYCAP_RADIUS)
            painter.setPen(QColor(colors.text))
            painter.drawText(keycap_rect, int(Qt.AlignmentFlag.AlignCenter), keycap)
            x += keycap_w
            if tail:
                x += _GAP
                painter.drawText(
                    QRectF(x, card.top(), metrics.horizontalAdvance(tail), card.height()),
                    align,
                    tail,
                )
