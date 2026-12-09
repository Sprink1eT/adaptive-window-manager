"""引导 Demo 的绘制：把 ``timeline`` 给出的帧数据用 QPainter 画出来。

只做“画”，不做“算”：位置、透明度全部来自时间轴；颜色来自 ``Theme``，
圆角 / 字号来自 ``tokens``，所以亮暗主题和系统强调色都能自动跟随。
"""

from __future__ import annotations

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QFont, QPainter, QPen

from wm.ui.onboarding import timeline as tl
from wm.ui.theme import Theme, flatten
from wm.ui.tokens import SHAPE, SIZE, SPACE, TYPE

_CONTENT_ROWS = (0.9, 0.7, 0.82, 0.55)  # 模拟窗口里内容条的相对宽度
_CARD_STEP = 0.07  # 叠放：每往后一层，向右下错开的比例（相对卡片尺寸）
_CARD_SHRINK = 0.06  # 叠放：每往后一层，缩小的比例
_CARD_FADE = 0.14  # 叠放：每往后一层，变淡的比例
_LIFT = 0.10  # 叠放：最前面的卡飞走前向上抬起的距离（相对卡片高度）
_SHINE_WIDTH = 0.5  # 高光带宽度占胶囊高度的比例


def qcolor(value: str, alpha: float = 1.0) -> QColor:
    """令牌色（可带透明度）→ ``QColor``，再整体乘一个 0–1 的透明度。"""
    color = QColor(value)
    color.setAlphaF(color.alphaF() * max(0.0, min(1.0, alpha)))
    return color


def to_rect(stage: QRectF, box: tl.Box) -> QRectF:
    return QRectF(
        stage.x() + box.x * stage.width(),
        stage.y() + box.y * stage.height(),
        box.w * stage.width(),
        box.h * stage.height(),
    )


def _font(painter: QPainter, role: str = "caption") -> None:
    font = QFont(painter.font())
    font.setPixelSize(TYPE[role].size)
    font.setWeight(QFont.Weight(TYPE[role].weight))
    painter.setFont(font)


def _round(painter: QPainter, rect: QRectF, radius: float, fill: QColor, stroke: QColor) -> None:
    painter.setPen(QPen(stroke, SIZE["stroke"]))
    painter.setBrush(fill)
    radius = min(radius, rect.height() / 2.0, rect.width() / 2.0)
    painter.drawRoundedRect(rect, radius, radius)


def paint_stage(painter: QPainter, stage: QRectF, theme: Theme) -> None:
    """舞台底板：比窗口底色略深一档的圆角面板。"""
    p = theme.p
    _round(
        painter,
        stage,
        SHAPE["md"],
        qcolor(flatten(p.layer, p.window)),
        qcolor(flatten(p.card_stroke, p.window)),
    )


def _mock_window(
    painter: QPainter,
    rect: QRectF,
    theme: Theme,
    *,
    emphasis: float = 0.0,
    alpha: float = 1.0,
    content_width: float | None = None,
) -> None:
    """一个简化的应用窗口：标题条 + 几行内容；``emphasis`` 越大，边框越偏强调色。"""
    p, a = theme.p, theme.accent
    base = flatten(p.card, flatten(p.layer, p.window))
    body = qcolor(flatten(p.flyout, p.window), alpha)
    stroke = QColor(qcolor(flatten(p.control_stroke_strong, base), alpha * 0.5))
    if emphasis > 0:
        stroke = qcolor(a.fill, alpha * (0.5 + 0.5 * emphasis))
    painter.save()
    painter.setClipRect(rect.adjusted(-2, -2, 2, 2))
    _round(painter, rect, SHAPE["sm"], body, stroke)
    bar_h = min(rect.height() * 0.2, TYPE["body_large"].line * 0.8)
    bar = QRectF(rect.x(), rect.y(), rect.width(), bar_h)
    painter.setPen(Qt.PenStyle.NoPen)
    painter.setBrush(qcolor(a.fill, alpha * 0.85))
    painter.drawRoundedRect(bar, SHAPE["sm"], SHAPE["sm"])
    painter.drawRect(QRectF(bar.x(), bar.center().y(), bar.width(), bar.height() / 2))
    row_h = max(3.0, bar_h * 0.45)
    width = content_width if content_width is not None else rect.width() - 2 * SPACE["md"]
    painter.setBrush(qcolor(p.text_tertiary, alpha * 0.55))
    for i, frac in enumerate(_CONTENT_ROWS):
        y = rect.y() + bar_h + SPACE["md"] + i * row_h * 2.0
        if y + row_h > rect.bottom() - SPACE["xs"]:
            break
        painter.drawRoundedRect(
            QRectF(rect.x() + SPACE["md"], y, max(0.0, width * frac), row_h), row_h / 2, row_h / 2
        )
    painter.restore()


def _toast(painter: QPainter, rect: QRectF, theme: Theme, alpha: float) -> None:
    """右下角结果提示：圆点 ✓ + 一句话。"""
    p = theme.p
    _round(
        painter,
        rect,
        SHAPE["lg"],
        qcolor(flatten(p.flyout, p.window), alpha),
        qcolor(p.flyout_stroke, alpha),
    )
    dot = rect.height() * 0.3
    center = QPointF(rect.x() + SPACE["lg"] + dot / 2, rect.center().y())
    painter.setPen(Qt.PenStyle.NoPen)
    painter.setBrush(qcolor(p.success, alpha))
    painter.drawEllipse(center, dot / 2, dot / 2)
    painter.setPen(QPen(qcolor(p.window, alpha), SIZE["focus_stroke"]))
    s = dot * 0.22
    painter.drawPolyline(
        [
            QPointF(center.x() - s * 1.2, center.y()),
            QPointF(center.x() - s * 0.3, center.y() + s),
            QPointF(center.x() + s * 1.3, center.y() - s),
        ]
    )
    _font(painter)
    painter.setPen(qcolor(p.text, alpha))
    text_rect = rect.adjusted(SPACE["lg"] * 2 + dot, 0, -SPACE["sm"], 0)
    painter.drawText(text_rect, Qt.AlignmentFlag.AlignVCenter, "已适配")


def paint_fit(painter: QPainter, stage: QRectF, frame: tl.FitFrame, theme: Theme) -> None:
    rect = to_rect(stage, frame.window)
    fitted = to_rect(stage, tl.FIT_FITTED)
    _mock_window(
        painter,
        rect,
        theme,
        emphasis=frame.key_press,
        content_width=fitted.width() - 2 * SPACE["md"],
    )
    if frame.toast_alpha > 0:
        toast = to_rect(stage, tl.FIT_TOAST).translated(0, frame.toast_dy * stage.height())
        _toast(painter, toast, theme, frame.toast_alpha)


def paint_arrange(painter: QPainter, stage: QRectF, frame: tl.ArrangeFrame, theme: Theme) -> None:
    if frame.guide_alpha > 0:  # 田字格的目标格子，先画在窗口底下
        painter.setBrush(Qt.BrushStyle.NoBrush)
        pen = QPen(qcolor(theme.accent.fill, frame.guide_alpha * 0.6), SIZE["stroke"])
        pen.setStyle(Qt.PenStyle.DashLine)
        painter.setPen(pen)
        for cell in tl.ARRANGE_GRID:
            painter.drawRoundedRect(to_rect(stage, cell), SHAPE["sm"], SHAPE["sm"])
    for box in frame.windows:
        _mock_window(painter, to_rect(stage, box), theme)


def _card_rect(stage: QRectF, slot: float, lift: float) -> QRectF:
    """叠放卡片在第 ``slot`` 层的矩形：越靠后越小、越向右上错开。"""
    base = QRectF(
        stage.width() * 0.12, stage.height() * 0.20, stage.width() * 0.52, stage.height() * 0.6
    )
    scale = 1.0 - _CARD_SHRINK * slot
    w, h = base.width() * scale, base.height() * scale
    x = base.x() + slot * _CARD_STEP * stage.width() * 0.9
    y = base.y() - slot * _CARD_STEP * stage.height() * 0.9 + base.height() - h
    y -= lift * _LIFT * stage.height()
    return QRectF(stage.x() + x, stage.y() + y, w, h)


def paint_stack(painter: QPainter, stage: QRectF, frame: tl.StackFrame, theme: Theme) -> None:
    for card in frame.cards:
        fade = max(0.0, 1.0 - _CARD_FADE * card.slot) * card.alpha
        if fade <= 0:
            continue
        rect = _card_rect(stage, card.slot, card.lift)
        _mock_window(
            painter, rect, theme, emphasis=1.0 if card.index == frame.active else 0.0, alpha=fade
        )
    _dock(painter, stage, frame, theme)


def _dock(painter: QPainter, stage: QRectF, frame: tl.StackFrame, theme: Theme) -> None:
    """底部切换坞：一排圆点，当前位置用强调色拉长成胶囊，按键瞬间整体亮一下。"""
    p, a = theme.p, theme.accent
    dot = SPACE["sm"]
    count = tl.STACK_CARD_COUNT
    width = count * dot * 2.5 + SPACE["lg"]
    dock = QRectF(stage.center().x() - width / 2, stage.bottom() - dot * 3.2, width, dot * 2.2)
    _round(
        painter,
        dock,
        SHAPE["full"],
        qcolor(flatten(p.flyout, p.window)),
        qcolor(a.fill, 0.35 + 0.65 * frame.key_press),
    )
    for i in range(count):
        on = i == frame.active
        w = dot * 2.2 if on else dot
        x = dock.x() + SPACE["md"] + i * dot * 2.5 + (0 if not on else -dot * 0.6)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(qcolor(a.fill if on else p.text_tertiary))
        painter.drawRoundedRect(QRectF(x, dock.center().y() - dot / 2, w, dot), dot / 2, dot / 2)


def _capsule(painter: QPainter, rect: QRectF, frame: tl.EdgeFrame, theme: Theme) -> None:
    p, a = theme.p, theme.accent
    _round(painter, rect, SHAPE["full"], qcolor(a.fill, 0.9), qcolor(p.flyout_stroke))
    if 0.0 < frame.shine < 1.0:  # 高光带从上往下扫过胶囊
        band = rect.height() * _SHINE_WIDTH
        y = rect.y() - band + (rect.height() + band) * frame.shine
        painter.save()
        painter.setClipRect(rect)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(qcolor(a.on_fill, 0.55))
        painter.drawRect(QRectF(rect.x(), y, rect.width(), band))
        painter.restore()


def _edge_menu(painter: QPainter, stage: QRectF, frame: tl.EdgeFrame, theme: Theme) -> None:
    p, a = theme.p, theme.accent
    final = to_rect(stage, tl.EDGE_MENU)
    cap = to_rect(stage, tl.EDGE_CAPSULE)
    start_x = cap.x() - final.width() * 0.2
    rect = QRectF(
        start_x + (final.x() - start_x) * frame.menu,
        final.y(),
        final.width(),
        final.height(),
    )
    _round(
        painter,
        rect,
        SHAPE["lg"],
        qcolor(flatten(p.flyout, p.window), frame.menu_alpha),
        qcolor(p.flyout_stroke, frame.menu_alpha),
    )
    item_h = rect.height() / tl.EDGE_MENU_ITEMS
    for i, label in enumerate(("一键适配", "整理桌面", "撤销")):
        row = QRectF(
            rect.x() + SPACE["sm"], rect.y() + i * item_h, rect.width() - 2 * SPACE["sm"], item_h
        )
        if i == frame.hot_item:
            _round(
                painter,
                row.adjusted(0, SPACE["xs"], 0, -SPACE["xs"]),
                SHAPE["sm"],
                qcolor(a.fill, frame.menu_alpha * 0.9),
                QColor(Qt.GlobalColor.transparent),
            )
        _font(painter)
        hot = i == frame.hot_item
        painter.setPen(qcolor(a.on_fill if hot else p.text, frame.menu_alpha))
        painter.drawText(row.adjusted(SPACE["md"], 0, 0, 0), Qt.AlignmentFlag.AlignVCenter, label)


def _cursor(painter: QPainter, point: QPointF, alpha: float, click: float, theme: Theme) -> None:
    p = theme.p
    r = SPACE["sm"] * (1.0 + 0.6 * click)
    painter.setPen(QPen(qcolor(p.text, alpha), SIZE["focus_stroke"]))
    painter.setBrush(qcolor(p.window, alpha * 0.6))
    painter.drawEllipse(point, r, r)


def paint_edge(painter: QPainter, stage: QRectF, frame: tl.EdgeFrame, theme: Theme) -> None:
    p, a = theme.p, theme.accent
    if frame.origin_alpha > 0:  # “原来的位置”虚线框：撤销后窗口会回到这里
        pen = QPen(qcolor(a.fill, frame.origin_alpha * 0.8), SIZE["focus_stroke"])
        pen.setStyle(Qt.PenStyle.DashLine)
        painter.setPen(pen)
        painter.setBrush(Qt.BrushStyle.NoBrush)
        painter.drawRoundedRect(to_rect(stage, tl.EDGE_WIN_BIG), SHAPE["sm"], SHAPE["sm"])
    _mock_window(painter, to_rect(stage, frame.window), theme)
    if frame.badge > 0:
        win = to_rect(stage, frame.window)
        badge = QRectF(
            win.right() - SPACE["xxl"] * 2.4,
            win.bottom() - SPACE["xxl"],
            SPACE["xxl"] * 2.2,
            SPACE["xl"],
        )
        _round(
            painter,
            badge,
            SHAPE["full"],
            qcolor(p.success_bg, frame.badge),
            qcolor(p.success, frame.badge),
        )
        _font(painter)
        painter.setPen(qcolor(p.success, frame.badge))
        painter.drawText(badge, Qt.AlignmentFlag.AlignCenter, "已还原")
    _capsule(painter, to_rect(stage, tl.EDGE_CAPSULE), frame, theme)
    if frame.menu_alpha > 0:
        _edge_menu(painter, stage, frame, theme)
    cx, cy = frame.cursor
    point = QPointF(stage.x() + cx * stage.width(), stage.y() + cy * stage.height())
    _cursor(painter, point, frame.cursor_alpha, frame.click, theme)
