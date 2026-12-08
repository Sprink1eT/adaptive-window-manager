"""边缘条的绘制零件：底色、高光扫过、隐藏态简标（都是纯绘制函数，状态由主窗口传入）。"""

from __future__ import annotations

from typing import Final

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QColor, QLinearGradient, QPainter, QPainterPath

from wm.ui._edge_capsule_parts import LOGO_DOTS, LOGO_GAP
from wm.ui.theme import Theme, flatten, mix, transparency_enabled, with_alpha
from wm.ui.tokens import derive_containers

SWEEP_BAND: Final[float] = 0.45  # 高光带高度占条体高度的比例
HIDDEN_ALPHA: Final[int] = 140  # 隐藏态底色不透明度（0–255）
HOVER_ALPHA: Final[int] = 225
LOGO_ALPHA: Final[int] = 200
SWEEP_ALPHA: Final[int] = 200
OPAQUE: Final[int] = 255
SWEEP_VISIBLE: Final[tuple[float, float]] = (0.001, 0.999)  # 进度在此区间外不画（起止两端）


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def body_color(theme: Theme, hover: float, expand: float) -> QColor:
    """条体底色：隐藏 / 悬停是半透明强调色，展开后渐变成不透明的菜单底色。"""
    rgb = mix(theme.accent.fill, theme.p.flyout, expand)
    low = lerp(HIDDEN_ALPHA, HOVER_ALPHA, hover)
    colour = with_alpha(rgb, round(lerp(low, OPAQUE, expand)))
    if not transparency_enabled():
        # 系统关了透明效果：把“低不透明度”压平成不透明的混合色，不依赖背景透出。
        colour = flatten(colour, theme.p.window)
    return QColor(colour)


def paint_sweep(p: QPainter, body: QPainterPath, ht: float, t: float, theme: Theme) -> None:
    """高光自上而下扫过一次：``t`` 为 0–1 的扫过进度，颜色用强调色容器色，只画在条体内。"""
    if not SWEEP_VISIBLE[0] < t < SWEEP_VISIBLE[1]:
        return
    band = ht * SWEEP_BAND
    centre = lerp(-band / 2, ht + band / 2, t)
    container = derive_containers(theme.accent.base, theme.dark).container
    grad = QLinearGradient(0, centre - band / 2, 0, centre + band / 2)
    grad.setColorAt(0.0, QColor(with_alpha(container, 0)))
    grad.setColorAt(0.5, QColor(with_alpha(container, SWEEP_ALPHA)))
    grad.setColorAt(1.0, QColor(with_alpha(container, 0)))
    p.save()
    p.setClipPath(body)
    p.fillRect(QRectF(0, centre - band / 2, body.boundingRect().right() + 1, band), grad)
    p.restore()


def paint_logo(
    p: QPainter, w: float, ht: float, visible: float, theme: Theme, edge: str, thickness: float
) -> None:
    """隐藏态简标：三颗由小到大的圆点（尺寸阶梯），随展开淡出。

    圆点中心贴着“隐藏态条体厚度”居中：右侧停靠时条体在窗口右端。
    """
    if visible <= 0.01:
        return
    colour = QColor(theme.accent.on_fill)
    colour.setAlpha(int(LOGO_ALPHA * visible))
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(colour)
    total = sum(LOGO_DOTS) + LOGO_GAP * (len(LOGO_DOTS) - 1)
    cx = w - thickness / 2 if edge == "right" else thickness / 2
    y = (ht - total) / 2
    for d in LOGO_DOTS:
        p.drawEllipse(QRectF(cx - d / 2, y, d, d))
        y += d + LOGO_GAP
