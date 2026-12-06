"""应用图标：用 ``QPainter`` 矢量绘制，不依赖任何图片文件（托盘、窗口标题栏、任务栏共用）。

图形含义：一个大窗口的虚线轮廓（“原来的尺寸”）里，缩着一个实心的小窗口（“刚好装下内容的尺寸”）。
品牌色固定为 Windows 蓝渐变（不随系统强调色变），这样在任何壁纸 / 任务栏颜色下都能认出来。
暂停时整体变灰并画两条竖线。小尺寸（≤ 20 px）会去掉细节，保证 16 px 托盘图标仍然清楚。
"""

from __future__ import annotations

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QIcon, QLinearGradient, QPainter, QPen, QPixmap

_SIZES = (16, 20, 24, 32, 48, 64, 128, 256)
_BRAND_TOP = "#46A6F5"
_BRAND_BOTTOM = "#0A5FC4"
_PAUSED_TOP = "#9A9A9A"
_PAUSED_BOTTOM = "#6B6B6B"


def render_app_icon(size: int, *, paused: bool = False) -> QPixmap:
    """画一张 ``size``×``size`` 的图标位图。"""
    pm = QPixmap(size, size)
    pm.fill(Qt.GlobalColor.transparent)
    p = QPainter(pm)
    p.setRenderHint(QPainter.RenderHint.Antialiasing, True)
    s = float(size)

    top, bottom = (_PAUSED_TOP, _PAUSED_BOTTOM) if paused else (_BRAND_TOP, _BRAND_BOTTOM)
    grad = QLinearGradient(QPointF(0, 0), QPointF(0, s))
    grad.setColorAt(0.0, QColor(top))
    grad.setColorAt(1.0, QColor(bottom))
    margin = s * 0.04
    body = QRectF(margin, margin, s - 2 * margin, s - 2 * margin)
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(grad)
    p.drawRoundedRect(body, s * 0.22, s * 0.22)

    white = QColor("#FFFFFF")
    small = size <= 20
    if paused:
        bar_w, bar_h, gap = s * 0.11, s * 0.40, s * 0.10
        x0 = s / 2 - bar_w - gap / 2
        y0 = (s - bar_h) / 2
        p.setBrush(white)
        p.drawRoundedRect(QRectF(x0, y0, bar_w, bar_h), bar_w / 3, bar_w / 3)
        p.drawRoundedRect(QRectF(x0 + bar_w + gap, y0, bar_w, bar_h), bar_w / 3, bar_w / 3)
    else:
        # 大窗口轮廓：半透明白色描边（小尺寸用实线，大尺寸用虚线）
        outer = QRectF(s * 0.18, s * 0.18, s * 0.64, s * 0.64)
        pen = QPen(QColor(255, 255, 255, 170 if not small else 200), max(1.0, s * 0.06))
        if not small:
            pen.setStyle(Qt.PenStyle.CustomDashLine)
            pen.setDashPattern([2.2, 1.6])
        pen.setCapStyle(Qt.PenCapStyle.RoundCap)
        p.setPen(pen)
        p.setBrush(Qt.BrushStyle.NoBrush)
        p.drawRoundedRect(outer, s * 0.08, s * 0.08)
        # 缩小后的实心窗口：贴着右下角
        inner = QRectF(s * 0.40, s * 0.40, s * 0.42, s * 0.42)
        p.setPen(Qt.PenStyle.NoPen)
        p.setBrush(white)
        p.drawRoundedRect(inner, s * 0.07, s * 0.07)
        if not small:  # 小窗口的标题栏横条
            p.setBrush(QColor(_BRAND_BOTTOM))
            p.drawRoundedRect(
                QRectF(
                    inner.left() + s * 0.05, inner.top() + s * 0.055, inner.width() * 0.5, s * 0.04
                ),
                s * 0.02,
                s * 0.02,
            )
    p.end()
    return pm


def app_icon(*, paused: bool = False) -> QIcon:
    """多尺寸 ``QIcon``：托盘用 16–32，窗口 / 任务栏用 32–256。"""
    icon = QIcon()
    for size in _SIZES:
        icon.addPixmap(render_app_icon(size, paused=paused))
    return icon
