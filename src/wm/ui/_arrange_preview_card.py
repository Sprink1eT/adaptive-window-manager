"""排布预览的卡片绘制：应用图标 + 自适应应用名，加拖动时的实时尺寸提示。

一张卡片 = 求解器给某个窗口的目标位置。内容物自上而下：大图标、应用名（大字）、角色小字，
整体放在一块不透明的“铭牌”上——幽灵框是半透明强调色压在任意壁纸上，文字直接画上去对比度
没法保证，垫一层 ``flyout`` 底色任何壁纸上都读得清。铭牌之外的空白用弱化的窗口轮廓线填充，
让大卡片不显得空洞。
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass

from PySide6.QtCore import QLineF, QRectF, QSize, Qt
from PySide6.QtGui import QColor, QFontMetrics, QIcon, QPainter, QPen, QPixmap

from wm.ui._arrange_preview_common import (
    FOCUS_RING,
    GHOST_RADIUS,
    GHOST_STROKE,
    STACK_INSET,
    UNMEASURED_LABEL,
    GhostBox,
    _font,
)
from wm.ui.theme import Theme, with_alpha
from wm.ui.tokens import SIZE, SPACE, TYPE

# 图标占卡片短边的比例（规格 3：≥ 30%）；大卡片上系统位图会被放大，换来的是一眼认得出
ICON_RATIO = 0.30
ICON_MIN = SIZE["icon_card"]
# 应用名字号：取卡片短边的这个比例，再向下对齐到字阶令牌
NAME_RATIO = 0.07
NAME_LADDER = ("display", "title", "subtitle", "body_large", "body_strong")
MIN_CARD_SHORT = SPACE["xxl"] * 3  # 短边小于它只画框，不塞内容
OUTLINE_MIN_SHORT = SPACE["xxl"] * 5  # 短边够大才画窗口轮廓线
OUTLINE_ALPHA = 0x38
PLATE_PAD = SPACE["md"]
GAP = SPACE["sm"]


@dataclass(frozen=True)
class CardLayout:
    """卡片内容的尺寸方案（逻辑像素）；某项为 0 / ``False`` 表示放不下、不画。"""

    icon_side: int
    name_style: str | None
    show_subtitle: bool


def _group_height(icon: int, name_style: str | None, subtitle: bool) -> int:
    height = icon
    if name_style is not None:
        height += GAP + TYPE[name_style].line
    if subtitle:
        height += TYPE["caption"].line
    return height + 2 * PLATE_PAD


def card_layout(width: float, height: float) -> CardLayout:
    """按卡片尺寸选图标大小和应用名字号：图标 ≥ 短边 30%，名字取能放下的最大字阶。

    放不下时先缩字号，再去掉角色小字，最后才缩图标——图标是辨认窗口的主要依据。
    纯函数，便于单测。
    """
    short = min(width, height)
    if short < MIN_CARD_SHORT:
        return CardLayout(0, None, False)
    icon = int(max(ICON_MIN, short * ICON_RATIO))
    wanted = max(TYPE[NAME_LADDER[-1]].size, short * NAME_RATIO)
    ladder = [s for s in NAME_LADDER if TYPE[s].size <= wanted] or [NAME_LADDER[-1]]
    for subtitle in (True, False):
        for style in ladder:
            if _group_height(icon, style, subtitle) <= height:
                return CardLayout(icon, style, subtitle)
    # 连最小字号也放不下：缩图标，只留名字
    style = NAME_LADDER[-1]
    icon = int(max(0, height - 2 * PLATE_PAD - GAP - TYPE[style].line))
    return CardLayout(icon if icon >= ICON_MIN else 0, style, False)


def size_readout(rect_phys_w: int, rect_phys_h: int, area_w: int, area_h: int) -> str:
    """拖动中的实时提示：物理尺寸 + 占工作区面积百分比。"""
    share = rect_phys_w * rect_phys_h / max(1, area_w * area_h)
    return f"{rect_phys_w} × {rect_phys_h} · {share:.0%}"


class _PreviewArt:
    """卡片的全部绘制（真实浮层和图库预览共用一份代码，保证截图就是真实效果）。"""

    def __init__(self) -> None:
        self.f_caption = _font("caption")
        self.icons: Mapping[int, QIcon] = {}  # hwnd → 应用图标；缺省画首字母占位
        # 拖动时每帧都要重画：QIcon.pixmap 每次都重新渲染，大图标一帧要几毫秒，所以按尺寸缓存
        self._pixmaps: dict[tuple[int, int], QPixmap] = {}

    def paint(
        self,
        painter: QPainter,
        boxes: Sequence[tuple[GhostBox, QRectF]],
        selected_hwnd: int | None,
        theme: Theme,
    ) -> None:
        """画全部卡片。``boxes`` 是 (数据, 画布矩形) 列表，矩形已换算成画布坐标。"""
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setRenderHint(QPainter.RenderHint.TextAntialiasing, True)
        painter.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform, True)
        # 叠放格：多个窗口共享同一矩形时逐层内缩，否则后画的会完全盖住先画的
        seen: dict[tuple[float, float, float, float], int] = {}
        for box, rect in boxes:
            key = (rect.x(), rect.y(), rect.width(), rect.height())
            layer = seen.get(key, 0)
            seen[key] = layer + 1
            inset = layer * STACK_INSET
            self._paint_box(
                painter,
                rect.adjusted(inset, inset, -inset, -inset),
                box,
                box.hwnd == selected_hwnd,
                theme,
            )

    def _paint_box(
        self, painter: QPainter, rect: QRectF, box: GhostBox, selected: bool, theme: Theme
    ) -> None:
        p = theme.p
        radius = float(GHOST_RADIUS)
        if box.unplaced:
            fill, stroke = p.info_bg, p.text_tertiary
        else:
            fill, stroke = theme.accent.selection, theme.accent.fill
        painter.save()
        painter.setPen(QPen(QColor(stroke), GHOST_STROKE))
        painter.setBrush(QColor(fill))
        painter.drawRoundedRect(rect.adjusted(0.5, 0.5, -0.5, -0.5), radius, radius)
        if selected:
            half = FOCUS_RING / 2
            painter.setPen(QPen(QColor(theme.accent.text), FOCUS_RING))
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.drawRoundedRect(
                rect.adjusted(-half, -half, half, half), radius + half, radius + half
            )
        layout = card_layout(rect.width(), rect.height())
        self._paint_outline(painter, rect, theme)
        self._paint_plate(painter, rect, box, layout, theme)
        if box.unmeasured:
            self._paint_unmeasured(painter, rect, theme)
        painter.restore()

    # -- 弱化的窗口轮廓 ----------------------------------------------------

    def _paint_outline(self, painter: QPainter, rect: QRectF, theme: Theme) -> None:
        """空白处的窗口轮廓：内缩圆角框 + 标题栏分隔线，低对比度，只负责“像一扇窗”。"""
        if min(rect.width(), rect.height()) < OUTLINE_MIN_SHORT:
            return
        inner = rect.adjusted(SPACE["md"], SPACE["md"], -SPACE["md"], -SPACE["md"])
        painter.save()
        painter.setPen(QPen(QColor(with_alpha(theme.p.text_tertiary, OUTLINE_ALPHA)), GHOST_STROKE))
        painter.setBrush(Qt.BrushStyle.NoBrush)
        painter.drawRoundedRect(inner, float(GHOST_RADIUS), float(GHOST_RADIUS))
        bar = inner.top() + SIZE["control_h"]
        painter.drawLine(QLineF(inner.left(), bar, inner.right(), bar))
        painter.restore()

    # -- 铭牌：图标 + 应用名 + 角色 ----------------------------------------

    def _paint_plate(
        self, painter: QPainter, rect: QRectF, box: GhostBox, layout: CardLayout, theme: Theme
    ) -> None:
        if layout.icon_side == 0 and layout.name_style is None:
            return
        p = theme.p
        name_font = _font(layout.name_style) if layout.name_style else self.f_caption
        avail_w = rect.width() - 2 * (SPACE["sm"] + PLATE_PAD)
        name_metrics = QFontMetrics(name_font)
        name_w = min(avail_w, name_metrics.horizontalAdvance(box.app_name))
        sub_w = QFontMetrics(self.f_caption).horizontalAdvance(box.subtitle)
        content_w = max(float(layout.icon_side), name_w, sub_w if layout.show_subtitle else 0.0)
        content_w = min(content_w, avail_w)
        plate_h = _group_height(layout.icon_side, layout.name_style, layout.show_subtitle)
        plate = QRectF(0, 0, content_w + 2 * PLATE_PAD, min(plate_h, rect.height()))
        plate.moveCenter(rect.center())
        painter.save()
        painter.setPen(QPen(QColor(p.flyout_stroke), SIZE["stroke"]))
        painter.setBrush(QColor(p.flyout))
        painter.drawRoundedRect(plate, float(GHOST_RADIUS), float(GHOST_RADIUS))
        painter.setClipRect(plate)
        y = plate.top() + PLATE_PAD
        if layout.icon_side:
            icon_rect = QRectF(
                plate.center().x() - layout.icon_side / 2, y, layout.icon_side, layout.icon_side
            )
            self._paint_icon(painter, icon_rect, box, theme)
            y += layout.icon_side + GAP
        if layout.name_style is not None:
            line = TYPE[layout.name_style].line
            painter.setFont(name_font)
            painter.setPen(QColor(p.text))
            text = name_metrics.elidedText(box.app_name, Qt.TextElideMode.ElideRight, int(avail_w))
            painter.drawText(
                QRectF(plate.left(), y, plate.width(), line), Qt.AlignmentFlag.AlignCenter, text
            )
            y += line
        if layout.show_subtitle:
            painter.setFont(self.f_caption)
            painter.setPen(QColor(p.text_secondary))
            sub = QFontMetrics(self.f_caption).elidedText(
                box.subtitle, Qt.TextElideMode.ElideRight, int(avail_w)
            )
            painter.drawText(
                QRectF(plate.left(), y, plate.width(), TYPE["caption"].line),
                Qt.AlignmentFlag.AlignCenter,
                sub,
            )
        painter.restore()

    def _paint_icon(self, painter: QPainter, target: QRectF, box: GhostBox, theme: Theme) -> None:
        """应用图标；取不到时画强调色圆底 + 应用名首字母，保证每张卡都有可辨认的图形。"""
        icon = self.icons.get(box.hwnd)
        if icon is not None and not icon.isNull():
            side = max(1, round(target.width()))
            key = (id(icon), side)
            pixmap = self._pixmaps.get(key)
            if pixmap is None:
                pixmap = self._pixmaps[key] = icon.pixmap(QSize(side, side))
            painter.drawPixmap(target.toRect(), pixmap)
            return
        painter.save()
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(theme.accent.fill))
        painter.drawEllipse(target)
        font = _font("title")
        font.setPixelSize(max(TYPE["body"].size, round(target.height() * 0.5)))
        painter.setFont(font)
        painter.setPen(QColor(theme.accent.on_fill))
        letter = (box.app_name[:1] or "?").upper()
        painter.drawText(target, Qt.AlignmentFlag.AlignCenter, letter)
        painter.restore()

    # -- 角标 / 拖动读数 ---------------------------------------------------

    def _unmeasured_width(self) -> float:
        return QFontMetrics(self.f_caption).horizontalAdvance(UNMEASURED_LABEL) + 2 * SPACE["sm"]

    def _paint_unmeasured(self, painter: QPainter, rect: QRectF, theme: Theme) -> None:
        """右上角“未测量”胶囊：包络还是估计值，提醒这个窗口的尺寸没有实测依据。"""
        p = theme.p
        height = float(TYPE["caption"].line)
        width = self._unmeasured_width()
        inset = SPACE["sm"]
        pill = QRectF(rect.right() - inset - width, rect.top() + inset, width, height)
        painter.save()
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(p.caution_bg))
        painter.drawRoundedRect(pill, height / 2, height / 2)
        painter.setFont(self.f_caption)
        painter.setPen(QColor(p.caution))
        painter.drawText(pill, Qt.AlignmentFlag.AlignCenter, UNMEASURED_LABEL)
        painter.restore()

    def paint_readout(self, painter: QPainter, rect: QRectF, text: str, theme: Theme) -> None:
        """拖动中贴在卡片底部居中的尺寸 / 占比胶囊。"""
        p = theme.p
        metrics = QFontMetrics(self.f_caption)
        width = metrics.horizontalAdvance(text) + 2 * SPACE["md"]
        height = float(TYPE["caption"].line + SPACE["sm"])
        pill = QRectF(0, 0, width, height)
        pill.moveCenter(rect.center())
        pill.moveBottom(rect.bottom() - SPACE["sm"])
        painter.save()
        painter.setPen(QPen(QColor(p.flyout_stroke), SIZE["stroke"]))
        painter.setBrush(QColor(p.flyout))
        painter.drawRoundedRect(pill, height / 2, height / 2)
        painter.setFont(self.f_caption)
        painter.setPen(QColor(p.text))
        painter.drawText(pill, Qt.AlignmentFlag.AlignCenter, text)
        painter.restore()
