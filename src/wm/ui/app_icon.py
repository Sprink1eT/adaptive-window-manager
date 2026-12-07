"""应用图标：托盘、窗口标题栏、任务栏共用，不依赖任何图片文件。

本文件现在有两套实现：

1. **现役版本**（``render_app_icon`` / ``app_icon``）：用 ``QPainter`` 现场绘制。
   图形含义是“大窗口的虚线轮廓里缩着一个实心小窗口”，品牌色固定为 Windows 蓝渐变；
   ≤ 20 px 去掉虚线和标题栏细节。
2. **候选概念**（``render_concept`` / ``concept_icon``）：任务 50b 的三套 SVG 方案，
   用 ``QSvgRenderer`` 渲染，供用户挑选；选定后会把现役版本换成对应概念并删掉旧实现。
   候选概念在 ≤ 24 px（托盘的 16 / 20 / 24 三档）用简化版，并按目标尺寸做像素对齐。

两套都遵守同样的规则：品牌色不随系统强调色变（任何壁纸 / 任务栏颜色下都能认出来），
暂停时整体变灰并画两条竖线。
"""

from __future__ import annotations

from typing import Final

from PySide6.QtCore import QByteArray, QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QIcon, QImage, QLinearGradient, QPainter, QPen, QPixmap
from PySide6.QtSvg import QSvgRenderer

_SIZES = (16, 20, 24, 32, 48, 64, 128, 256)
_BRAND_TOP = "#46A6F5"
_BRAND_BOTTOM = "#0A5FC4"
_PAUSED_TOP = "#9A9A9A"
_PAUSED_BOTTOM = "#6B6B6B"
_TRAY_MAX: Final = 24  # 候选概念不大于这个尺寸时用简化版（托盘图标是 16 / 20 / 24 px）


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


# --------------------------------------------------------------------------- 候选概念（SVG）
#
# 三个概念都画在 64×64 的网格上，都保留“蓝色圆角底 + 白色图形”的结构：
# 底色自带不透明背景，所以浅色 / 深色任务栏上都看得清。
#
# - ``snap``  吸附：虚线大窗口（原来的尺寸）+ 右下角实心小窗口（刚好装下）。
# - ``grid``  网格：2×2 排布格，右下格实心（落位的那一个），其余三格半透明。
# - ``frame`` 取景框：四角括号框住一个实心小窗口（“内容刚好装下”）。
#
# 每个概念有两套画法：完整版给大尺寸用；简化版给托盘用（≤ 24 px），
# 按“1 px = u 格”画（u = 64 / 目标像素），线条和边界都落在整数像素上，不会被抗锯齿抹成灰边。
CONCEPTS: Final[tuple[str, ...]] = ("snap", "grid", "frame")

_WHITE: Final = "#FFFFFF"


def _n(value: float) -> str:
    """把格数写成 SVG 数字：去掉多余的 0（8.0 → ``8``，35.2 → ``35.2``）。"""
    return f"{value:g}"


def _body(top: str, bottom: str) -> str:
    """圆角底 + 竖直渐变；``id`` 固定为 ``g``，一份 SVG 里只有一个渐变。"""
    return (
        '<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">'
        f'<stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/>'
        "</linearGradient></defs>"
        '<rect x="2" y="2" width="60" height="60" rx="14" fill="url(#g)"/>'
    )


def _paused_glyph() -> str:
    """暂停标记：两条竖线（与现役版本的比例一致）。"""
    return (
        '<rect x="22" y="19" width="7" height="26" rx="2.4" fill="#FFFFFF"/>'
        '<rect x="35" y="19" width="7" height="26" rx="2.4" fill="#FFFFFF"/>'
    )


# --- 完整版（> 24 px）：细节多，不追求像素对齐 --------------------------------


def _snap_detail() -> str:
    """吸附：虚线大窗口 + 右下角实心小窗口（小窗口里画着标题栏）。

    三个细节：
    - 虚线用平头端点、间隔取线宽的两倍。圆头端点会往两边各伸半个线宽，间隔看起来就没了。
      间隔周期取外框周长的 1/12（周长 = 4×30 + 2π×5 ≈ 151.4 格，周期 ≈ 12.62 格），
      这样一圈正好 12 段虚线、首尾接得上，不会在接缝处多出半段。
    - 小窗口收在虚线框里面，右下角与框内沿留 1.5 格空隙：贴死会压住框角，空隙太大又不像“吸在角上”。
    - 标题栏画成“左边一条短横 + 右上角一个圆点”，比单独一条横杠更像窗口（单独一条像减号）。
    """
    return (
        f'<rect x="12" y="12" width="40" height="40" rx="5" fill="none" stroke="{_WHITE}" '
        'stroke-opacity="0.75" stroke-width="3" stroke-dasharray="6.31 6.31"/>'
        f'<rect x="25" y="25" width="24" height="24" rx="4" fill="{_WHITE}"/>'
        f'<rect x="28" y="28" width="9" height="2.4" rx="1.2" fill="{_BRAND_BOTTOM}"/>'
        f'<circle cx="44.5" cy="29.2" r="1.3" fill="{_BRAND_BOTTOM}"/>'
    )


def _grid_detail() -> str:
    """网格：2×2 四格，右下格实心。"""
    cell, gap, origin = 18, 4, 12
    parts = []
    for row in range(2):
        for col in range(2):
            x = origin + col * (cell + gap)
            y = origin + row * (cell + gap)
            solid = row == 1 and col == 1
            opacity = "" if solid else ' fill-opacity="0.30"'
            parts.append(
                f'<rect x="{x}" y="{y}" width="{cell}" height="{cell}" rx="4" '
                f'fill="{_WHITE}"{opacity}/>'
            )
    return "".join(parts)


def _frame_detail() -> str:
    """取景框：四角括号 + 居中实心小窗口。"""
    edge, arm, r = 11, 11, 4
    far = edge + arm
    corners = (
        f"M{edge} {far} V{edge + r} a{r} {r} 0 0 1 {r} -{r} H{far}",
        f"M{64 - far} {edge} H{64 - edge - r} a{r} {r} 0 0 1 {r} {r} V{far}",
        f"M{64 - edge} {64 - far} V{64 - edge - r} a{r} {r} 0 0 1 -{r} {r} H{64 - far}",
        f"M{far} {64 - edge} H{edge + r} a{r} {r} 0 0 1 -{r} -{r} V{64 - far}",
    )
    return (
        f'<path d="{" ".join(corners)}" fill="none" stroke="{_WHITE}" stroke-width="4" '
        'stroke-linecap="round" stroke-linejoin="round"/>'
        f'<rect x="24" y="24" width="16" height="16" rx="3.5" fill="{_WHITE}"/>'
    )


# --- 简化版（≤ 24 px 托盘）：``u`` 是 1 px 对应的格数 ---------------------------
#
# 比例仍然按 64 网格写死（和完整版一样大），只是把边界吸附到整数像素、线中心吸附到半像素，
# 这样 1 px 的线不会变成 1.25 px 的灰边。吸附后形状会差不到半个像素，肉眼看不出。


def _edge(grid: float, u: float) -> float:
    """把 64 网格上的一个边界吸附到整数像素。"""
    return round(grid / u) * u


def _center(grid: float, u: float) -> float:
    """把 64 网格上的一条线的中心吸附到半像素（1 px 粗的线才能正好占满一格像素）。"""
    return (round(grid / u - 0.5) + 0.5) * u


def _snap_simple(u: float) -> str:
    """吸附简化版：1 px 实线外框 + 右下角实心小窗口。

    小窗口和外框之间留 1 px 空隙：贴死的话缩小后会连成一个“缺口方块”，认不出是两个窗口。
    """
    x0, x1 = _center(10, u), _center(54, u)
    inner0, inner1 = _edge(24, u), _edge(48, u)
    return (
        f'<rect x="{_n(x0)}" y="{_n(x0)}" width="{_n(x1 - x0)}" height="{_n(x1 - x0)}" '
        f'rx="{_n(1.5 * u)}" fill="none" stroke="{_WHITE}" stroke-opacity="0.85" '
        f'stroke-width="{_n(u)}"/>'
        f'<rect x="{_n(inner0)}" y="{_n(inner0)}" width="{_n(inner1 - inner0)}" '
        f'height="{_n(inner1 - inner0)}" rx="{_n(0.75 * u)}" fill="{_WHITE}"/>'
    )


def _grid_simple(u: float) -> str:
    """网格简化版：2×2 四格，右下格实心。

    先在像素里排好（格子取整、格子之间至少留 1 px），再换算回 64 网格。
    直接把 64 网格的边界四舍五入的话，16 px 时相邻两格的边界会撞在一起，缝就消失了。
    """
    start, end = round(12 / u), round(52 / u)
    gap = max(1, round(4 / u))
    cell = (end - start - gap) // 2
    origin = start + (end - start - (2 * cell + gap)) // 2
    edges = [origin, origin + cell, origin + cell + gap, origin + 2 * cell + gap]
    parts = []
    for row in range(2):
        for col in range(2):
            x0, x1 = edges[col * 2] * u, edges[col * 2 + 1] * u
            y0, y1 = edges[row * 2] * u, edges[row * 2 + 1] * u
            solid = row == 1 and col == 1
            opacity = "" if solid else ' fill-opacity="0.42"'
            parts.append(
                f'<rect x="{_n(x0)}" y="{_n(y0)}" width="{_n(x1 - x0)}" height="{_n(y1 - y0)}" '
                f'rx="{_n(0.75 * u)}" fill="{_WHITE}"{opacity}/>'
            )
    return "".join(parts)


def _frame_simple(u: float) -> str:
    """取景框简化版：1 px 粗的四角括号 + 居中实心小窗口。"""
    edge, far_edge = _center(10, u), _center(54, u)
    r = u  # 圆角半径 1 px
    far = edge + max(3.0, round(14 / u)) * u  # 括号臂长：整数像素，至少 3 px
    corners = (
        f"M{_n(edge)} {_n(far)} V{_n(edge + r)} a{_n(r)} {_n(r)} 0 0 1 {_n(r)} -{_n(r)} H{_n(far)}",
        f"M{_n(far_edge - (far - edge))} {_n(edge)} H{_n(far_edge - r)} "
        f"a{_n(r)} {_n(r)} 0 0 1 {_n(r)} {_n(r)} V{_n(far)}",
        f"M{_n(far_edge)} {_n(far_edge - (far - edge))} V{_n(far_edge - r)} "
        f"a{_n(r)} {_n(r)} 0 0 1 -{_n(r)} {_n(r)} H{_n(far_edge - (far - edge))}",
        f"M{_n(far)} {_n(far_edge)} H{_n(edge + r)} "
        f"a{_n(r)} {_n(r)} 0 0 1 -{_n(r)} -{_n(r)} V{_n(far_edge - (far - edge))}",
    )
    inner0, inner1 = _edge(24, u), _edge(40, u)
    return (
        f'<path d="{" ".join(corners)}" fill="none" stroke="{_WHITE}" stroke-width="{_n(u)}" '
        'stroke-linecap="round" stroke-linejoin="round"/>'
        f'<rect x="{_n(inner0)}" y="{_n(inner0)}" width="{_n(inner1 - inner0)}" '
        f'height="{_n(inner1 - inner0)}" rx="{_n(0.875 * u)}" fill="{_WHITE}"/>'
    )


_DETAIL: Final = {"snap": _snap_detail, "grid": _grid_detail, "frame": _frame_detail}
_SIMPLE: Final = {"snap": _snap_simple, "grid": _grid_simple, "frame": _frame_simple}


def svg_markup(
    concept: str, *, paused: bool = False, simplified: bool = False, align_px: int = 16
) -> str:
    """某个候选概念的完整 SVG 文本（导出脚本和测试也用它）。

    ``simplified=True`` 是托盘用的简化版（线更粗、去掉虚线和小细节）；
    ``align_px`` 是简化版对齐的像素尺寸（16 / 20 / 24），按“1 px = 64 / align_px 格”画，
    这样渲染到那个尺寸时线条正好落在整数像素上。
    """
    if concept not in _DETAIL:
        raise KeyError(f"未知的图标概念：{concept!r}（可选：{', '.join(CONCEPTS)}）")
    top, bottom = (_PAUSED_TOP, _PAUSED_BOTTOM) if paused else (_BRAND_TOP, _BRAND_BOTTOM)
    if paused:
        glyph = _paused_glyph()
    elif simplified:
        glyph = _SIMPLE[concept](64 / align_px)
    else:
        glyph = _DETAIL[concept]()
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">'
        f"{_body(top, bottom)}{glyph}</svg>"
    )


def render_concept(
    concept: str,
    size: int,
    *,
    paused: bool = False,
    simplified: bool | None = None,
    align_px: int | None = None,
) -> QPixmap:
    """把候选概念渲染成 ``size``×``size`` 的位图。

    ``simplified`` 缺省时按尺寸自动决定（≤ 24 px 用简化版）；
    ``align_px`` 缺省等于 ``size``，即简化版按当前尺寸做像素对齐。
    """
    use_simplified = size <= _TRAY_MAX if simplified is None else simplified
    markup = svg_markup(
        concept,
        paused=paused,
        simplified=use_simplified,
        align_px=size if align_px is None else align_px,
    )
    renderer = QSvgRenderer(QByteArray(markup.encode()))
    image = QImage(size, size, QImage.Format.Format_ARGB32_Premultiplied)
    image.fill(Qt.GlobalColor.transparent)
    painter = QPainter(image)
    painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
    renderer.render(painter, QRectF(0, 0, size, size))
    painter.end()
    return QPixmap.fromImage(image)


def concept_icon(concept: str, *, paused: bool = False) -> QIcon:
    """候选概念的多尺寸 ``QIcon``（尺寸档位与现役版本一致）。"""
    icon = QIcon()
    for size in _SIZES:
        icon.addPixmap(render_concept(concept, size, paused=paused))
    return icon
