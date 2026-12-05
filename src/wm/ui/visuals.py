"""``QPainter`` 自绘组件：线性图标、屏幕占比预览、站点三档宽度条、高度风格示意图。

自绘约定（见 ``docs/FRONTEND_HANDOFF.md`` 防坑清单）：

- 一律开启 ``Antialiasing``；1px 描边坐标做 0.5 偏移，避免高 DPI 下发虚；
- 颜色全部来自 ``tokens``，绘制代码里不写死色值；
- ``paintEvent`` 末尾显式 ``painter.end()``；
- 组件都提供 ``refresh_theme()``：主控制台换主题时统一调用一次即可重绘。
"""

from __future__ import annotations

import math

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QFontMetrics, QPainter, QPaintEvent, QPen, QPolygonF
from PySide6.QtWidgets import QSizePolicy, QWidget

from wm.types import Anchor, Profile
from wm.ui import panel_format as pf
from wm.ui.tokens import (
    RADIUS_MD,
    TYPE_CAPTION,
    Palette,
    active_palette,
    make_font,
    qcolor,
    resolve_color,
    with_alpha,
)


def _stroke(color: str, width: float = 1.6) -> QPen:
    """圆头圆角描边笔：线性图标统一用它，观感才不会一粗一细。"""
    pen = QPen(qcolor(color), width)
    pen.setCapStyle(Qt.PenCapStyle.RoundCap)
    pen.setJoinStyle(Qt.PenJoinStyle.RoundJoin)
    return pen


def _elide(painter: QPainter, text: str, width: float) -> str:
    """文字放不下时中间省略（长路径 / 长尺寸不会被截成半截）。"""
    metrics = QFontMetrics(painter.font())
    return metrics.elidedText(text, Qt.TextElideMode.ElideMiddle, int(max(10.0, width)))


def draw_glyph(painter: QPainter, name: str, color: str) -> None:
    """在 24×24 的坐标系里画一个线性图标（调用方负责平移 / 缩放与画笔状态）。

    抽成模块级函数是为了让导航项、胶囊等自绘控件复用同一套图标，而不必各自继承控件。
    """
    painter.setPen(_stroke(color))
    painter.setBrush(Qt.BrushStyle.NoBrush)
    if name == "dashboard":
        for x, y in ((3, 3), (14, 3), (3, 14), (14, 14)):
            painter.drawRoundedRect(QRectF(x, y, 7, 7), 1.6, 1.6)
    elif name == "profiles":
        painter.drawRoundedRect(QRectF(3, 5, 18, 3.2), 1.2, 1.2)
        painter.drawRoundedRect(QRectF(3, 10.4, 18, 3.2), 1.2, 1.2)
        painter.drawRoundedRect(QRectF(3, 15.8, 11, 3.2), 1.2, 1.2)
    elif name == "rules":
        for y, knob_x in ((7, 9), (12, 15), (17, 7)):
            painter.drawLine(QPointF(4, y), QPointF(20, y))
            painter.setBrush(painter.pen().color())
            painter.drawEllipse(QPointF(knob_x, y), 2.2, 2.2)
            painter.setBrush(Qt.BrushStyle.NoBrush)
    elif name == "settings":
        painter.drawEllipse(QPointF(12, 12), 6.2, 6.2)
        painter.drawEllipse(QPointF(12, 12), 2.4, 2.4)
        for step in range(8):
            angle = math.radians(step * 45)
            painter.drawLine(
                QPointF(12 + 6.6 * math.cos(angle), 12 + 6.6 * math.sin(angle)),
                QPointF(12 + 9.2 * math.cos(angle), 12 + 9.2 * math.sin(angle)),
            )
    elif name == "records":
        painter.drawEllipse(QPointF(12, 12), 8.2, 8.2)
        painter.drawLine(QPointF(12, 12), QPointF(12, 7.2))
        painter.drawLine(QPointF(12, 12), QPointF(15.8, 14.2))
    elif name == "search":
        painter.drawEllipse(QPointF(10.4, 10.4), 5.6, 5.6)
        painter.drawLine(QPointF(14.6, 14.6), QPointF(20, 20))
    elif name == "warning":
        painter.drawPolygon(QPolygonF([QPointF(12, 4), QPointF(21, 19.5), QPointF(3, 19.5)]))
        painter.drawLine(QPointF(12, 10), QPointF(12, 14))
        painter.drawPoint(QPointF(12, 16.8))
    elif name == "info":
        painter.drawEllipse(QPointF(12, 12), 8.2, 8.2)
        painter.drawLine(QPointF(12, 11), QPointF(12, 16.4))
        painter.drawPoint(QPointF(12, 8.2))
    elif name == "key":
        painter.drawRoundedRect(QRectF(3, 7, 18, 10), 2.2, 2.2)
        painter.drawLine(QPointF(7.4, 12), QPointF(10.4, 12))
    else:  # 未知名字画一个空心圆，至少不空白
        painter.drawEllipse(QPointF(12, 12), 7, 7)


class GlyphWidget(QWidget):
    """线性图标控件（24×24 设计稿，按控件尺寸等比缩放）。

    为什么不直接用 Unicode 符号或图标字体：符号在不同字体 / 缩放下基线与粗细不一致，
    emoji 还可能渲染成彩色；自绘线条才能保证和文字同色、同粗细。
    """

    def __init__(
        self,
        name: str,
        size: int = 20,
        tone: str = "text_secondary",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._name = name
        self._tone = tone
        self.setFixedSize(size, size)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)

    def set_tone(self, tone: str) -> None:
        self._tone = tone
        self.update()

    def set_name(self, name: str) -> None:
        self._name = name
        self.update()

    def refresh_theme(self) -> None:
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.scale(self.width() / 24.0, self.height() / 24.0)
        draw_glyph(painter, self._name, resolve_color(palette, self._tone))
        painter.end()


class ScreenPreviewWidget(QWidget):
    """屏幕占比预览：按配置所在分辨率画一台极简显示器，再画出窗口占比与锚点位置。

    配置库原先只有 ``1280×860`` 这样的纯文本，用户看不出它在 2560×1440 上到底占多大、
    停在哪一侧；这里把“面积比 + 锚点”直接画出来，一眼就能判断缓存是否合理。
    """

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._profile: Profile | None = None
        self.setMinimumSize(240, 176)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)

    def set_profile(self, profile: Profile | None) -> None:
        """更新预览（``None`` 时画占位提示）。"""
        self._profile = profile
        self.update()

    def refresh_theme(self) -> None:
        self.update()

    def metrics(self) -> dict[str, str]:
        """指标文本：尺寸 / 占屏面积比 / 环境 / 锚点（页面与测试共用）。"""
        profile = self._profile
        if profile is None:
            return {
                "size": pf.EMPTY_TEXT,
                "ratio": pf.EMPTY_TEXT,
                "env": pf.EMPTY_TEXT,
                "anchor": pf.EMPTY_TEXT,
            }
        key = profile.key
        return {
            "size": pf.format_size((profile.width, profile.height)),
            "ratio": pf.format_area_ratio(profile.width, profile.height, key.resolution),
            "env": (
                f"{pf.format_size(key.resolution)} @{key.dpi} DPI ({pf.format_dpi_scale(key.dpi)})"
            ),
            "anchor": pf.format_anchor(profile.anchor.value),
        }

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        metrics = self.metrics()
        text_height = 38.0
        area = QRectF(
            6.0,
            4.0,
            max(10.0, self.width() - 12.0),
            max(10.0, self.height() - text_height - 8.0),
        )
        profile = self._profile
        if profile is None:
            self._draw_placeholder(painter, area, palette)
        else:
            self._draw_monitor(painter, area, palette, profile)
        self._draw_caption(painter, metrics, palette)
        painter.end()

    def _draw_placeholder(self, painter: QPainter, area: QRectF, palette: Palette) -> None:
        painter.setPen(_stroke(palette.border_default, 1.0))
        painter.setBrush(Qt.BrushStyle.NoBrush)
        painter.drawRoundedRect(area.adjusted(0.5, 0.5, -0.5, -0.5), RADIUS_MD, RADIUS_MD)
        painter.setPen(QColor(palette.text_muted))
        painter.setFont(make_font(TYPE_CAPTION))
        painter.drawText(area, Qt.AlignmentFlag.AlignCenter, "在左侧选择一个配置")

    def _draw_monitor(
        self, painter: QPainter, area: QRectF, palette: Palette, profile: Profile
    ) -> None:
        res_w, res_h = profile.key.resolution
        res_w = max(1, res_w)
        res_h = max(1, res_h)
        scale = min(area.width() / res_w, area.height() / res_h)
        mon_w = res_w * scale
        mon_h = res_h * scale
        monitor = QRectF(
            area.center().x() - mon_w / 2,
            area.center().y() - mon_h / 2,
            mon_w,
            mon_h,
        )
        # 屏幕底色 + 1px 描边（0.5 偏移防发虚）
        painter.setPen(_stroke(palette.border_strong, 1.0))
        painter.setBrush(qcolor(palette.surface_elevated))
        painter.drawRoundedRect(monitor.adjusted(0.5, 0.5, -0.5, -0.5), RADIUS_MD, RADIUS_MD)

        # 工作区网格：四等分竖线 + 中线，帮助目测占比
        painter.setPen(_stroke(palette.border_subtle, 1.0))
        for step in (1, 2, 3):
            x = monitor.left() + monitor.width() * step / 4
            painter.drawLine(QPointF(x, monitor.top() + 1), QPointF(x, monitor.bottom() - 1))
        mid_y = monitor.center().y()
        painter.drawLine(QPointF(monitor.left() + 1, mid_y), QPointF(monitor.right() - 1, mid_y))

        # 窗口缩略框：宽高按物理像素比例换算，再按锚点摆放
        win_w = min(monitor.width(), monitor.width() * profile.width / res_w)
        win_h = min(monitor.height(), monitor.height() * profile.height / res_h)
        inset = min(monitor.width(), monitor.height()) * 0.04
        if profile.anchor is Anchor.CENTER:
            x = monitor.center().x() - win_w / 2
            y = monitor.center().y() - win_h / 2
        elif profile.anchor is Anchor.LEFT:
            x = monitor.left() + 1
            y = monitor.center().y() - win_h / 2
        else:  # KEEP：保持左上角原位，这里示意为靠左上
            x = monitor.left() + inset
            y = monitor.top() + inset
        x = min(max(x, monitor.left() + 1), max(monitor.left() + 1, monitor.right() - win_w - 1))
        y = min(max(y, monitor.top() + 1), max(monitor.top() + 1, monitor.bottom() - win_h - 1))
        window = QRectF(x, y, win_w, win_h)

        painter.setPen(_stroke(palette.accent, 1.5))
        painter.setBrush(qcolor(palette.accent_subtle))
        painter.drawRoundedRect(window, 3.0, 3.0)
        # 窗口内部再画一条标题栏线，暗示“这是一个窗口”而不是色块
        if window.height() > 14:
            title_y = window.top() + min(8.0, window.height() * 0.22)
            painter.setPen(_stroke(with_alpha(palette.accent, 0.55), 1.0))
            painter.drawLine(
                QPointF(window.left() + 1, title_y), QPointF(window.right() - 1, title_y)
            )

    def _draw_caption(self, painter: QPainter, metrics: dict[str, str], palette: Palette) -> None:
        top = self.height() - 38.0
        line1 = f"{metrics['size']} · {metrics['ratio']} · 锚点 {metrics['anchor']}"
        line2 = metrics["env"]
        painter.setFont(make_font(TYPE_CAPTION, mono=True))
        painter.setPen(QColor(palette.text_primary))
        painter.drawText(
            QRectF(4, top, self.width() - 8, 18),
            Qt.AlignmentFlag.AlignCenter,
            _elide(painter, line1, self.width() - 12),
        )
        painter.setFont(make_font(TYPE_CAPTION))
        painter.setPen(QColor(palette.text_muted))
        painter.drawText(
            QRectF(4, top + 18, self.width() - 8, 18),
            Qt.AlignmentFlag.AlignCenter,
            _elide(painter, line2, self.width() - 12),
        )


class WidthRangeBar(QWidget):
    """站点三档宽度范围条：``compact`` / ``viewport`` / ``saturation``（96 DPI 视口像素）。

    所有规则共用同一条坐标轴（上限固定 2400），不同站点的档位可以直接横向比较；
    数值标在各自刻度下方，重合时只画一个（微博 / GitHub 的推荐档与饱和档相同）。
    """

    AXIS_MAX = 2400

    def __init__(
        self,
        compact: int,
        viewport: int,
        saturation: int,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._compact = compact
        self._viewport = viewport
        self._saturation = saturation
        self.setMinimumHeight(40)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)

    def refresh_theme(self) -> None:
        self.update()

    def _x(self, value: int, left: float, width: float) -> float:
        axis_max = max(self.AXIS_MAX, self._saturation)
        return left + width * min(1.0, max(0.0, value / axis_max))

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        left = 6.0
        width = max(20.0, self.width() - 12.0)
        track_top = 8.0
        track_h = 6.0
        x_compact = self._x(self._compact, left, width)
        x_viewport = self._x(self._viewport, left, width)
        x_saturation = self._x(self._saturation, left, width)

        # 轨道底色
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(qcolor(palette.surface_elevated))
        painter.drawRoundedRect(QRectF(left, track_top, width, track_h), 3.0, 3.0)
        # 三段：最窄正常布局 → 推荐默认 → 饱和宽度
        painter.setBrush(qcolor(palette.border_strong))
        painter.drawRoundedRect(QRectF(left, track_top, x_compact - left, track_h), 3.0, 3.0)
        painter.setBrush(qcolor(with_alpha(palette.accent, 0.45)))
        painter.drawRect(QRectF(x_compact, track_top, max(0.0, x_viewport - x_compact), track_h))
        painter.setBrush(qcolor(palette.accent))
        painter.drawRoundedRect(
            QRectF(x_viewport, track_top, max(0.0, x_saturation - x_viewport), track_h), 3.0, 3.0
        )

        # 刻度线
        painter.setPen(_stroke(palette.text_muted, 1.0))
        for x in (x_compact, x_viewport, x_saturation):
            painter.drawLine(QPointF(x, track_top - 3), QPointF(x, track_top + track_h + 3))

        # 刻度数值（等宽，纵向对齐才好扫视）
        painter.setFont(make_font(TYPE_CAPTION, mono=True))
        painter.setPen(QColor(palette.text_secondary))
        labels: list[tuple[float, str]] = [(x_compact, str(self._compact))]
        if self._viewport != self._compact:
            labels.append((x_viewport, str(self._viewport)))
        if self._saturation not in (self._viewport, self._compact):
            labels.append((x_saturation, str(self._saturation)))
        text_width = max(24.0, width / max(1, len(labels)))
        for x, text in labels:
            box = QRectF(x - text_width / 2, track_top + track_h + 5, text_width, 16)
            if box.left() < 0:
                box.moveLeft(0)
            if box.right() > self.width():
                box.moveRight(self.width())
            painter.drawText(box, Qt.AlignmentFlag.AlignCenter, text)
        painter.end()


class HeightStyleGlyph(QWidget):
    """高度风格微型示意图：``aspect`` / ``ratio`` / ``full`` 三种窗口比例。"""

    def __init__(self, style: str, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._style = style
        self._active = False
        self.setFixedSize(64, 44)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)

    def set_active(self, active: bool) -> None:
        self._active = active
        self.update()

    def refresh_theme(self) -> None:
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        screen = QRectF(4.5, 3.5, self.width() - 9.0, self.height() - 7.0)
        painter.setPen(_stroke(palette.border_default, 1.0))
        painter.setBrush(qcolor(palette.surface_elevated))
        painter.drawRoundedRect(screen, 3.0, 3.0)

        window_color = palette.accent if self._active else palette.text_secondary
        painter.setBrush(qcolor(with_alpha(window_color, 0.18)))
        painter.setPen(_stroke(window_color, 1.4))
        if self._style == "full":
            # 占满屏幕高度：只留左右边距
            window = QRectF(
                screen.left() + screen.width() * 0.19,
                screen.top() + 2,
                screen.width() * 0.62,
                screen.height() - 4,
            )
            painter.drawRoundedRect(window, 2.0, 2.0)
        elif self._style == "ratio":
            # 固定宽高比：画一个固定比例的窗口 + 对角参考线
            window = QRectF(
                screen.left() + screen.width() * 0.20,
                screen.center().y() - screen.height() * 0.30,
                screen.width() * 0.60,
                screen.height() * 0.60,
            )
            painter.drawRoundedRect(window, 2.0, 2.0)
            dashed = _stroke(with_alpha(window_color, 0.7), 1.0)
            dashed.setStyle(Qt.PenStyle.DashLine)
            painter.setPen(dashed)
            painter.drawLine(window.topLeft(), window.bottomRight())
        else:  # aspect：宽越大越接近 16:10，用一宽一窄两个窗口示意“随宽度变化”
            narrow = QRectF(
                screen.left() + screen.width() * 0.12,
                screen.center().y() - screen.height() * 0.26,
                screen.width() * 0.30,
                screen.height() * 0.52,
            )
            wide = QRectF(
                screen.left() + screen.width() * 0.34,
                screen.center().y() - screen.height() * 0.30,
                screen.width() * 0.54,
                screen.height() * 0.60,
            )
            ghost = _stroke(with_alpha(window_color, 0.55), 1.0)
            ghost.setStyle(Qt.PenStyle.DashLine)
            painter.setPen(ghost)
            painter.drawRoundedRect(narrow, 2.0, 2.0)
            painter.setPen(_stroke(window_color, 1.4))
            painter.drawRoundedRect(wide, 2.0, 2.0)
        painter.end()
