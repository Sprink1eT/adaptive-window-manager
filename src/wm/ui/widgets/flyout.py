"""浮出层：带柔和阴影的圆角卡片窗口（结果提示、探测浮层的小卡片、微调提示）。

为什么自己画阴影：无边框透明窗口里 ``QGraphicsDropShadowEffect`` 在部分显卡 / 远程桌面下会花屏，
也无法跨平台截图验证；用多层半透明圆角矩形叠出来的阴影到处一致，开销也小（只在内容变化时重画）。
"""

from __future__ import annotations

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QColor, QPainter, QPaintEvent, QPen
from PySide6.QtWidgets import QWidget

from wm.ui import motion
from wm.ui.theme import Theme
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import ELEVATION, MOTION, RADIUS
from wm.ui.widgets.base import ThemeAware


def paint_shadow(
    painter: QPainter,
    rect: QRectF,
    radius: float,
    blur: int,
    dy: float,
    color: str,
    strength: float = 1.0,
) -> None:
    """在 ``rect`` 下方画一圈柔和阴影（``blur`` 为扩散半径，``dy`` 为向下偏移）。"""
    base = QColor(color)
    steps = max(1, blur)
    painter.save()
    painter.setPen(Qt.PenStyle.NoPen)
    for i in range(steps, 0, -1):
        t = 1 - i / (steps + 1)  # 越靠近卡片越浓
        alpha = int(base.alpha() * strength * (t**2.2) * 0.35)
        if alpha <= 0:
            continue
        shade = QColor(base)
        shade.setAlpha(min(255, alpha))
        painter.setBrush(shade)
        grow = float(i)
        painter.drawRoundedRect(
            rect.adjusted(-grow, -grow + dy, grow, grow + dy), radius + grow, radius + grow
        )
    painter.restore()


class FlyoutSurface(QWidget, ThemeAware):
    """浮出层基类：透明窗口 + 四周留出阴影空间 + 中间画卡片底。

    子类把内容放进 ``content_margins`` 内：构造时用 ``self.surface_margins()`` 设置布局边距即可。
    ``show_animated()`` / ``hide_animated()`` 提供“淡入并上浮 8 px / 淡出”的标准出入场。
    """

    def __init__(self, flags: Qt.WindowType, parent: QWidget | None = None) -> None:
        super().__init__(parent, flags)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        blur, dy, _s = ELEVATION["flyout"]
        self._shadow_blur = blur
        self._shadow_dy = dy
        self._theme = theme_manager().theme
        self._fade = motion.make_animation(self, 0.0, 1.0, speed="normal")
        self._fade.valueChanged.connect(self._on_fade)
        self._fade_hiding = False
        self._fade.finished.connect(self._on_fade_finished)
        self._rest_pos: tuple[int, int] | None = None
        self._watch_theme()

    # -- 布局辅助 ---------------------------------------------------------

    def shadow_extent(self) -> int:
        """阴影需要的外圈宽度（逻辑像素）。"""
        return self._shadow_blur + 2

    def surface_rect(self) -> QRectF:
        """卡片本体矩形（窗口去掉阴影外圈）。"""
        e = self.shadow_extent()
        return QRectF(self.rect()).adjusted(
            e, e - self._shadow_dy / 2, -e, -e - self._shadow_dy / 2
        )

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    # -- 出入场 -----------------------------------------------------------

    def show_animated(self) -> None:
        """淡入 + 上浮（调用前先把窗口移动到最终位置）。"""
        self._rest_pos = (self.x(), self.y())
        self._fade_hiding = False
        self._fade.stop()
        self._fade.setStartValue(0.0 if not self.isVisible() else self.windowOpacity())
        self._fade.setEndValue(1.0)
        self._fade.setDuration(motion.duration("normal"))
        self.setWindowOpacity(0.0 if not self.isVisible() else self.windowOpacity())
        self.show()
        self._fade.start()

    def hide_animated(self) -> None:
        """淡出后隐藏（动画关闭时立即隐藏）。"""
        if not self.isVisible():
            return
        self._fade_hiding = True
        self._fade.stop()
        self._fade.setStartValue(self.windowOpacity())
        self._fade.setEndValue(0.0)
        self._fade.setDuration(motion.duration("faster") + MOTION["faster"])
        self._fade.start()
        if self._fade.duration() == 0:
            self._on_fade_finished()

    def _on_fade(self, value: object) -> None:
        if not isinstance(value, float):
            return
        self.setWindowOpacity(value)
        if self._rest_pos is not None and not self._fade_hiding:
            self.move(self._rest_pos[0], self._rest_pos[1] + round((1 - value) * 8))

    def _on_fade_finished(self) -> None:
        if self._fade_hiding:
            self._fade_hiding = False
            self.hide()
            self.setWindowOpacity(1.0)
            if self._rest_pos is not None:
                self.move(*self._rest_pos)

    # -- 绘制 -------------------------------------------------------------

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        p = self._theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        card = self.surface_rect()
        r = float(RADIUS["flyout"])
        paint_shadow(painter, card, r, self._shadow_blur, self._shadow_dy, p.shadow)
        painter.setPen(QPen(QColor(p.flyout_stroke), 1))
        painter.setBrush(QColor(p.flyout))
        painter.drawRoundedRect(card.adjusted(0.5, 0.5, -0.5, -0.5), r, r)
        self.paint_content(painter, card)
        painter.end()

    def paint_content(self, painter: QPainter, card: QRectF) -> None:
        """子类可重写：在卡片底之上自绘内容（倒计时条等）。"""


__all__ = ["FlyoutSurface", "paint_shadow"]
