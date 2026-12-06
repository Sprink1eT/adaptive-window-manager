"""进度环：不确定（持续旋转）和确定（0–1）两种。"""

from __future__ import annotations

from PySide6.QtCore import QRectF, Qt, QVariantAnimation
from PySide6.QtGui import QColor, QPainter, QPaintEvent, QPen
from PySide6.QtWidgets import QWidget

from wm.ui import motion
from wm.ui.theme import Theme
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import MOTION
from wm.ui.widgets.base import ThemeAware

# 转一圈的时长：基于动效令牌（slow 的 2.75 倍 = 1.1 s），不另写死毫秒数
_SPIN_PERIOD_MS = MOTION["slow"] * 11 // 4


class ProgressRing(QWidget, ThemeAware):
    """圆环进度。``set_value(None)`` = 不确定模式（转圈），``set_value(0..1)`` = 确定模式。"""

    def __init__(self, size: int = 16, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setFixedSize(size, size)
        self._value: float | None = None
        self._angle = 0.0
        self._theme = theme_manager().theme
        self._spin = QVariantAnimation(self)
        self._spin.setStartValue(0.0)
        self._spin.setEndValue(360.0)
        self._spin.setDuration(_SPIN_PERIOD_MS)
        self._spin.setLoopCount(-1)
        self._spin.valueChanged.connect(self._on_spin)
        self._watch_theme()

    def set_value(self, value: float | None) -> None:
        self._value = None if value is None else max(0.0, min(1.0, value))
        self._sync_spin()
        self.update()

    def _sync_spin(self) -> None:
        """只在“不确定模式 + 可见 + 系统允许动画”时转；其余情况停掉，不空转耗电。"""
        wants = self._value is None and self.isVisible() and motion.animations_enabled()
        running = self._spin.state() == QVariantAnimation.State.Running
        if wants and not running:
            self._spin.start()
        elif not wants and self._spin.state() != QVariantAnimation.State.Stopped:
            self._spin.stop()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def _on_spin(self, value: object) -> None:
        if isinstance(value, float):
            self._angle = value
            self.update()

    def hideEvent(self, event: object) -> None:  # noqa: N802
        super().hideEvent(event)  # type: ignore[arg-type]
        self._sync_spin()

    def showEvent(self, event: object) -> None:  # noqa: N802
        super().showEvent(event)  # type: ignore[arg-type]
        self._sync_spin()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        t = self._theme
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        width = max(2.0, self.width() / 8)
        rect = QRectF(self.rect()).adjusted(width / 2, width / 2, -width / 2, -width / 2)
        track = QColor(t.p.divider)
        painter.setPen(QPen(track, width))
        painter.drawEllipse(rect)
        pen = QPen(QColor(t.accent.fill), width)
        pen.setCapStyle(Qt.PenCapStyle.RoundCap)
        painter.setPen(pen)
        if self._value is None:
            painter.drawArc(rect, int(-self._angle * 16), -100 * 16)
        else:
            painter.drawArc(rect, 90 * 16, int(-self._value * 360 * 16))
        painter.end()
