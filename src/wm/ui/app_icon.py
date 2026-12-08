"""应用、托盘和导出共用的品牌图标；几何遵循 docs/design/app-icon/README.md。"""

from __future__ import annotations

import math
from dataclasses import dataclass
from functools import cache

from PySide6.QtCore import QByteArray, Qt
from PySide6.QtGui import QIcon, QPainter, QPixmap
from PySide6.QtSvg import QSvgRenderer

_SIZES = (16, 20, 24, 32, 48, 64, 128, 256)
_BRAND = ("#6D6BF5", "#3F37C9")
_PAUSED = ("#A3A8B4", "#5F6573")
_CORNER_SEGMENTS = 24


@dataclass(frozen=True)
class _Square:
    x: float
    y: float
    side: float
    radius: float

    def expanded(self, gap: float) -> _Square:
        return _Square(self.x - gap, self.y - gap, self.side + 2 * gap, self.radius + gap)


@dataclass(frozen=True)
class _Artwork:
    grid: int
    plate: _Square
    windows: tuple[_Square, _Square, _Square]
    gap: float
    dots_x: tuple[int, ...] = ()
    dots_y: float = 0
    dots_radius: float = 0


_MAIN = _Artwork(
    48,
    _Square(2, 2, 44, 10),
    (_Square(8, 8, 32, 4.5), _Square(8, 17, 23, 4), _Square(8, 25, 15, 3.5)),
    0.8,
    (13, 18, 23),
    12.5,
    1.9,
)
_TRAY = {
    16: _Artwork(
        16,
        _Square(0, 0, 16, 3.5),
        (_Square(2, 2, 12, 2), _Square(2, 6, 8, 1.5), _Square(2, 9, 5, 1.25)),
        1,
    ),
    20: _Artwork(
        20,
        _Square(0, 0, 20, 4.5),
        (_Square(3, 3, 14, 2.5), _Square(3, 7, 10, 2), _Square(3, 11, 6, 1.5)),
        1,
    ),
    24: _Artwork(
        24,
        _Square(0, 0, 24, 5.5),
        (_Square(3, 3, 18, 3), _Square(3, 8, 13, 2.5), _Square(3, 13, 8, 2)),
        1,
        (6, 9, 12),
        5.5,
        1,
    ),
}


def _n(value: float) -> str:
    return f"{round(value, 3):g}"


def _squircle(rect: _Square, fill: str) -> str:
    """四角是 n=4 的超椭圆，各取 24 段；直边在角的切点之间自然闭合。"""
    x, y = rect.x, rect.y
    right, bottom = x + rect.side, y + rect.side
    r = min(rect.radius * 1.7, rect.side / 2)
    points = [f"M{_n(right - r)} {_n(y)}"]
    for corner in range(4):
        for step in range(_CORNER_SEGMENTS + 1):
            if corner == 0 and step == 0:
                continue  # 第一个切点已由 M 写入
            angle = math.pi * step / (2 * _CORNER_SEGMENTS)
            u = r * math.sqrt(math.sin(angle))
            v = 0 if step == _CORNER_SEGMENTS else r * math.sqrt(math.cos(angle))
            px, py = (
                (right - r + u, y + r - v),
                (right - r + v, bottom - r + u),
                (x + r - u, bottom - r + v),
                (x + r - v, y + r - u),
            )[corner]
            points.append(f"L{_n(px)} {_n(py)}")
    return f'<path d="{" ".join(points)} Z" fill="{fill}"/>'


def _mix_white(color: str, weight: float) -> str:
    channels = (int(color[i : i + 2], 16) for i in (1, 3, 5))
    return "#" + "".join(f"{round(255 + (channel - 255) * weight):02X}" for channel in channels)


@cache
def _artwork_svg(artwork: _Artwork, paused: bool) -> str:
    grid = artwork.grid
    top, bottom = _PAUSED if paused else _BRAND
    gradient = "url(#g)"
    large, medium, small = artwork.windows
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {grid} {grid}" '
        f'width="{grid}" height="{grid}">',
        f'<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="{grid}" '
        f'gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="{top}"/>'
        f'<stop offset="1" stop-color="{bottom}"/></linearGradient></defs>',
        _squircle(artwork.plate, gradient),
        _squircle(large, _mix_white(bottom, 0.62)),
    ]
    for window, weight in ((medium, 0.36), (small, 0.0)):
        parts.extend(
            (
                _squircle(window.expanded(artwork.gap), gradient),
                _squircle(window, _mix_white(bottom, weight)),
            )
        )
    for x, weight in zip(artwork.dots_x, (0.0, 0.18, 0.36), strict=False):
        parts.append(
            f'<circle cx="{x}" cy="{_n(artwork.dots_y)}" r="{_n(artwork.dots_radius)}" '
            f'fill="{_mix_white(bottom, weight)}"/>'
        )
    return "".join((*parts, "</svg>"))


def svg_markup(size: int = 48, *, paused: bool = False) -> str:
    """返回可独立渲染的 SVG：主图或原生 16/20/24 像素的托盘稿。"""
    artwork = next((art for size_px, art in _TRAY.items() if size <= size_px), _MAIN)
    return _artwork_svg(artwork, paused)


def render_app_icon(size: int, *, paused: bool = False) -> QPixmap:
    """渲染指定大小的图标；暂停态保留同样的窗口形状，只换灰色调。"""
    pm = QPixmap(size, size)
    if pm.isNull():
        return pm
    pm.fill(Qt.GlobalColor.transparent)
    renderer = QSvgRenderer(QByteArray(svg_markup(size, paused=paused).encode("utf-8")))
    painter = QPainter(pm)
    try:
        renderer.render(painter)
    finally:
        painter.end()
    return pm


# 托盘在 125% / 150% / 200% 缩放下要的是“逻辑尺寸 × 缩放”的位图（16 逻辑像素 = 24 物理像素）。
# 只注册 1.0 的位图时 Qt 手上只有 16 px 那张，只能放大，图标发虚；
# 所以小尺寸额外注册带 devicePixelRatio 的版本，让每个缩放档都有精确尺寸可用。
_TRAY_LOGICAL_SIZES = (16, 20, 24)
_DPI_SCALES = (1.25, 1.5, 2.0)


def app_icon(*, paused: bool = False) -> QIcon:
    """多尺寸 QIcon：托盘用 16/20/24（含 125% / 150% / 200% 缩放档），窗口、任务栏用较大的位图。"""
    icon = QIcon()
    for size in _SIZES:
        icon.addPixmap(render_app_icon(size, paused=paused))
    for logical in _TRAY_LOGICAL_SIZES:
        for scale in _DPI_SCALES:
            pixmap = render_app_icon(round(logical * scale), paused=paused)
            pixmap.setDevicePixelRatio(scale)
            icon.addPixmap(pixmap)
    return icon
