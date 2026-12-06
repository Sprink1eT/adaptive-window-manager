"""设置面板的自绘图示与小部件（只在 ``wm.ui.pages`` 内使用）。

全部颜色来自 ``Theme``（经 ``ThemeAware`` 在主题切换后重绘），尺寸来自 ``tokens``；没有颜色字面量。

- ``ElidedLabel``：放不下时省略号 + tooltip 显示全文的标签（状态栏、路径）。
- ``StatusDot``：运行状态小圆点（导航栏头部）。
- ``ContentLayer``：导航右侧的内容层（WinUI NavigationView 的“左上圆角内容区”）。
- ``ScreenPreview``：配置详情里的“屏幕占比缩略图”。
- ``HeightStyleGlyph`` / ``StyleOptionCard``：窗口高度风格的图示和可选卡片。
- ``WidthRangeDelegate``：站点规则表里的三档宽度条（委托绘制，不往单元格塞控件，避免重叠）。
"""

from __future__ import annotations

from PySide6.QtCore import QEvent, QModelIndex, QPersistentModelIndex, QPointF, QRectF, QSize, Qt
from PySide6.QtGui import (
    QColor,
    QFontMetrics,
    QPainter,
    QPainterPath,
    QPaintEvent,
    QPen,
    QResizeEvent,
)
from PySide6.QtWidgets import (
    QAbstractButton,
    QBoxLayout,
    QLabel,
    QSizePolicy,
    QStyle,
    QStyledItemDelegate,
    QStyleOptionViewItem,
    QWidget,
)

from wm.ui import icons
from wm.ui.theme import Theme, flatten
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import RADIUS, SIZE, SPACE
from wm.ui.widgets import ThemeAware, text_label

# 三档宽度条的公共坐标轴上限（96 DPI 视口像素）：所有站点共用一条轴才能横向比较
WIDTH_AXIS_MAX = 2400


def _tone_color(theme: Theme, tone: str) -> str:
    """语义 tone → 前景色（不透明，可直接用于 QPainter）。"""
    p = theme.p
    raw = {
        "success": p.success,
        "caution": p.caution,
        "critical": p.critical,
        "accent": theme.accent.fill,
    }.get(tone, p.text_tertiary)
    return flatten(raw, p.window)


# --------------------------------------------------------------------------- 文字


class ElidedLabel(QLabel):
    """单行标签：宽度不够时用省略号截断并把全文放进 tooltip；``text()`` 始终返回全文。

    为什么需要：``QLabel`` 的最小宽度等于整段文字宽度，一条长路径或长提示就能把整个窗口
    “撑”出最小宽度；这里把最小宽度降到一个字的宽度，让布局决定它有多宽。
    """

    def __init__(
        self,
        text: str = "",
        role: str | None = None,
        *,
        mode: Qt.TextElideMode = Qt.TextElideMode.ElideRight,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        if role:
            self.setProperty("role", role)
        self._full = ""
        self._mode = mode
        self.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        self.setText(text)

    def text(self) -> str:  # type: ignore[override]
        return self._full

    def setText(self, text: str) -> None:  # type: ignore[override]  # noqa: N802
        if text == self._full and super().text():
            return
        self._full = text
        self._refresh()

    def _refresh(self) -> None:
        metrics = QFontMetrics(self.font())
        shown = metrics.elidedText(self._full, self._mode, max(0, self.width()))
        super().setText(shown)
        self.setToolTip(self._full if shown != self._full else "")

    def resizeEvent(self, event: QResizeEvent) -> None:  # noqa: N802
        super().resizeEvent(event)
        self._refresh()

    def sizeHint(self) -> QSize:  # noqa: N802
        metrics = QFontMetrics(self.font())
        return QSize(metrics.horizontalAdvance(self._full), metrics.height())

    def minimumSizeHint(self) -> QSize:  # noqa: N802
        metrics = QFontMetrics(self.font())
        return QSize(metrics.horizontalAdvance("…") * 2, metrics.height())

    def changeEvent(self, event: QEvent) -> None:  # noqa: N802
        super().changeEvent(event)
        # 样式表换了字号（role 改变 / 主题切换）后重新截断
        if event.type() in (QEvent.Type.FontChange, QEvent.Type.StyleChange):
            self._refresh()


def breakable_path(path: str) -> str:
    """在路径分隔符后插入零宽空格，让自动换行的标签能在 ``\\`` / ``/`` 处折行。"""
    return path.replace("\\", "\\​").replace("/", "/​")


# --------------------------------------------------------------------------- 小圆点 / 内容层


class StatusDot(QWidget, ThemeAware):
    """8 px 状态圆点：``tone`` 为 ``success`` / ``caution`` / ``accent`` / ``neutral``。"""

    def __init__(self, tone: str = "success", parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._tone = tone
        self._theme = theme_manager().theme
        self.setFixedSize(SPACE["sm"], SPACE["sm"])
        self._watch_theme()

    @property
    def tone(self) -> str:
        return self._tone

    def set_tone(self, tone: str) -> None:
        if tone != self._tone:
            self._tone = tone
            self.update()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(_tone_color(self._theme, self._tone)))
        painter.drawEllipse(QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5))
        painter.end()


class ContentLayer(QWidget, ThemeAware):
    """导航右侧的内容层：``layer`` 底色 + 左上角 8 px 圆角 + 上 / 左 hairline 描边。

    这是 WinUI ``NavigationView`` 的标准形态：导航栏直接坐在窗口底色（Mica）上，
    内容区是“抬起一层”的面板，靠一圈极淡的描边和圆角与导航区分，而不是画分割线。
    """

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._theme = theme_manager().theme
        self._watch_theme()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        p = self._theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        r = float(RADIUS["card"])
        # 右侧和底部画到窗口外，只留左上圆角
        rect = QRectF(self.rect()).adjusted(0.5, 0.5, r, r)
        path = QPainterPath()
        path.addRoundedRect(rect, r, r)
        painter.fillPath(path, QColor(p.layer))
        painter.setPen(QPen(QColor(p.card_stroke), SIZE["stroke"]))
        painter.drawPath(path)
        painter.end()


# --------------------------------------------------------------------------- 屏幕占比缩略图


class ScreenPreview(QWidget, ThemeAware):
    """按显示器分辨率比例画一块“屏幕”，里面按配置尺寸和锚点画出窗口矩形。

    颜色约定沿用设计规范第 14 节“布局预览画布”：窗口用 ``accent.selection`` 填充、
    ``accent.fill`` 描边；屏幕用 ``control_alt`` 底 + ``control_stroke_strong`` 描边；
    任务栏用 ``divider``。
    """

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._theme = theme_manager().theme
        self._screen: tuple[int, int] = (16, 9)
        self._window: tuple[int, int] | None = None
        self._anchor = "center"
        self.setMinimumHeight(SPACE["xxl"] * 4)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        self._watch_theme()

    def set_geometry_info(
        self, screen: tuple[int, int], window: tuple[int, int] | None, anchor: str
    ) -> None:
        self._screen = screen if screen[0] > 0 and screen[1] > 0 else (16, 9)
        self._window = window
        self._anchor = anchor
        self.update()

    def sizeHint(self) -> QSize:  # noqa: N802
        return QSize(SPACE["xxl"] * 8, SPACE["xxl"] * 4 + SPACE["lg"])

    def heightForWidth(self, width: int) -> int:  # noqa: N802
        return self.sizeHint().height()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        t, p = self._theme, self._theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        sw, sh = self._screen
        # 屏幕按真实宽高比缩放进控件，居中
        avail = QRectF(self.rect()).adjusted(1, 1, -1, -1)
        scale = min(avail.width() / sw, avail.height() / sh)
        screen = QRectF(0, 0, sw * scale, sh * scale)
        screen.moveCenter(avail.center())
        r = float(RADIUS["control"])
        painter.setPen(QPen(QColor(p.control_stroke_strong), SIZE["stroke"]))
        painter.setBrush(QColor(p.control_alt))
        painter.drawRoundedRect(screen.adjusted(0.5, 0.5, -0.5, -0.5), r, r)

        # 三等分参考线：帮助眼睛判断窗口占了多大一块
        painter.setPen(QPen(QColor(p.divider), SIZE["stroke"]))
        for i in (1, 2):
            x = screen.left() + screen.width() * i / 3
            y = screen.top() + screen.height() * i / 3
            painter.drawLine(QPointF(x, screen.top() + 1), QPointF(x, screen.bottom() - 1))
            painter.drawLine(QPointF(screen.left() + 1, y), QPointF(screen.right() - 1, y))

        # 任务栏：底部 4% 高的一条
        bar_h = max(3.0, screen.height() * 0.045)
        taskbar = QRectF(screen.left(), screen.bottom() - bar_h, screen.width(), bar_h)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(p.divider))
        painter.drawRect(taskbar.adjusted(1, 0, -1, -1))

        if self._window is not None:
            ww = min(self._window[0] * scale, screen.width())
            wh = min(self._window[1] * scale, screen.height() - bar_h)
            work = QRectF(screen.left(), screen.top(), screen.width(), screen.height() - bar_h)
            win = QRectF(0, 0, ww, wh)
            if self._anchor == "left":
                win.moveTopLeft(work.topLeft())
                win.moveTop(work.center().y() - wh / 2)
            else:  # center / keep：“保持原位”没有固定位置，示意图按居中画
                win.moveCenter(work.center())
            painter.setPen(QPen(QColor(t.accent.fill), 1.5))
            painter.setBrush(QColor(t.accent.selection))
            painter.drawRoundedRect(win.adjusted(0.75, 0.75, -0.75, -0.75), r - 1, r - 1)
            # 标题栏：窗口顶部一条细线，让矩形读起来像“窗口”而不是色块
            title_h = max(3.0, min(8.0, wh * 0.08))
            painter.setPen(QPen(QColor(t.accent.fill), 1))
            painter.drawLine(
                QPointF(win.left() + 1, win.top() + title_h),
                QPointF(win.right() - 1, win.top() + title_h),
            )
        painter.end()


# --------------------------------------------------------------------------- 高度风格


class HeightStyleGlyph(QWidget, ThemeAware):
    """高度风格示意图：``aspect`` / ``ratio`` / ``full``，选中时用强调色。"""

    def __init__(self, style: str, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._style = style
        self._active = False
        self._theme = theme_manager().theme
        self.setFixedSize(SPACE["xxl"] * 2 + SPACE["lg"], SPACE["xxl"] + SPACE["lg"])
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self._watch_theme()

    def set_active(self, active: bool) -> None:
        self._active = active
        self.update()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        t, p = self._theme, self._theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        r = float(RADIUS["control"])
        screen = QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5)
        painter.setPen(QPen(QColor(p.control_stroke_strong), SIZE["stroke"]))
        painter.setBrush(QColor(p.control_alt))
        painter.drawRoundedRect(screen, r, r)

        stroke = t.accent.fill if self._active else flatten(p.text_secondary, p.window)
        fill = t.accent.selection if self._active else p.subtle_hover
        pad = 4.0
        work = screen.adjusted(pad, pad, -pad, -pad)
        if self._style == "full":
            win = QRectF(0, 0, work.width() * 0.5, work.height())
            win.moveCenter(work.center())
            rects = [(win, False)]
        elif self._style == "ratio":
            h = work.height() * 0.72
            win = QRectF(0, 0, h * 1.6, h)
            win.moveCenter(work.center())
            rects = [(win, False)]
        else:  # aspect：一窄一宽两个窗口，示意“越宽越接近 16:10”
            narrow = QRectF(0, 0, work.width() * 0.3, work.height() * 0.78)
            narrow.moveTopLeft(QPointF(work.left() + 2, work.center().y() - narrow.height() / 2))
            wide = QRectF(0, 0, work.width() * 0.56, work.height() * 0.62)
            wide.moveTopLeft(QPointF(work.right() - wide.width() - 2, work.top() + 2))
            rects = [(narrow, True), (wide, False)]
        for rect, ghost in rects:
            pen = QPen(QColor(stroke), 1.25)
            if ghost:
                pen.setStyle(Qt.PenStyle.DashLine)
            painter.setPen(pen)
            painter.setBrush(Qt.BrushStyle.NoBrush if ghost else QColor(fill))
            painter.drawRoundedRect(rect, 2, 2)
        if self._style == "ratio":
            # 对角线：示意“宽高比锁定”
            pen = QPen(QColor(stroke), 1)
            pen.setStyle(Qt.PenStyle.DotLine)
            painter.setPen(pen)
            win = rects[0][0]
            painter.drawLine(win.bottomLeft(), win.topRight())
        painter.end()


class StyleOptionCard(QAbstractButton, ThemeAware):
    """可选卡片（单选）：图示 + 标题 + 说明，右上角一个 Fluent 单选圆点。

    ``set_horizontal(True)`` 时改成“图示在左、文字在右”，窄窗口里三张卡片竖排时更紧凑。
    """

    def __init__(
        self, key: str, title: str, description: str, parent: QWidget | None = None
    ) -> None:
        super().__init__(parent)
        self.key = key
        self.setCheckable(True)
        self.setAutoExclusive(True)
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.setAccessibleName(title)
        self._hover = False
        self._theme = theme_manager().theme
        self.glyph = HeightStyleGlyph(key)
        self.title_label = text_label(title, "section", wrap=True)
        self.description_label = text_label(description, "caption", wrap=True)
        for child in (self.title_label, self.description_label):
            child.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)

        self._texts = QBoxLayout(QBoxLayout.Direction.TopToBottom)
        self._texts.setSpacing(SPACE["xxs"])
        self._texts.addWidget(self.title_label)
        self._texts.addWidget(self.description_label)
        self._texts.addStretch(1)
        self._layout = QBoxLayout(QBoxLayout.Direction.TopToBottom, self)
        # 右侧留出单选圆点的位置
        self._layout.setContentsMargins(
            SPACE["lg"], SPACE["lg"], SPACE["lg"] + SPACE["lg"], SPACE["lg"]
        )
        self._layout.setSpacing(SPACE["md"])
        self._layout.addWidget(self.glyph, 0, Qt.AlignmentFlag.AlignLeft)
        self._layout.addLayout(self._texts, 1)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Preferred)
        self.toggled.connect(self.glyph.set_active)
        self._watch_theme()

    def set_horizontal(self, horizontal: bool) -> None:
        self._layout.setDirection(
            QBoxLayout.Direction.LeftToRight if horizontal else QBoxLayout.Direction.TopToBottom
        )
        self._layout.setAlignment(
            self.glyph,
            Qt.AlignmentFlag.AlignTop if horizontal else Qt.AlignmentFlag.AlignLeft,
        )

    def sizeHint(self) -> QSize:  # noqa: N802
        return self._layout.sizeHint()

    def minimumSizeHint(self) -> QSize:  # noqa: N802
        return self._layout.minimumSize()

    def hasHeightForWidth(self) -> bool:  # noqa: N802
        return True

    def heightForWidth(self, width: int) -> int:  # noqa: N802
        return self._layout.totalHeightForWidth(width)

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def enterEvent(self, event: object) -> None:  # noqa: N802
        self._hover = True
        self.update()
        super().enterEvent(event)  # type: ignore[arg-type]

    def leaveEvent(self, event: object) -> None:  # noqa: N802
        self._hover = False
        self.update()
        super().leaveEvent(event)  # type: ignore[arg-type]

    def keyPressEvent(self, event: object) -> None:  # noqa: N802
        key = event.key()  # type: ignore[attr-defined]
        if key in (Qt.Key.Key_Space, Qt.Key.Key_Return, Qt.Key.Key_Enter):
            self.click()
            return
        super().keyPressEvent(event)  # type: ignore[arg-type]

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        t, p = self._theme, self._theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        r = float(RADIUS["card"])
        rect = QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5)
        checked = self.isChecked()
        painter.setBrush(QColor(p.card_hover if self._hover and not checked else p.card))
        if checked:
            # 选中：2 px 强调色描边（向内收 1 px，保证描边不被裁掉）
            painter.setPen(QPen(QColor(t.accent.fill), SIZE["focus_stroke"]))
            painter.drawRoundedRect(rect.adjusted(0.5, 0.5, -0.5, -0.5), r, r)
        else:
            painter.setPen(QPen(QColor(p.card_stroke), SIZE["stroke"]))
            painter.drawRoundedRect(rect, r, r)

        # 右上角单选圆点（Fluent RadioButton：20 px 外圈，选中时实心强调色 + 白心）
        d = float(SIZE["toggle_h"])
        dot = QRectF(rect.right() - SPACE["md"] - d, rect.top() + SPACE["md"], d, d)
        if checked:
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(QColor(t.accent.fill))
            painter.drawEllipse(dot)
            painter.setBrush(QColor(t.accent.on_fill))
            inner = d * 0.4
            painter.drawEllipse(dot.center(), inner / 2, inner / 2)
        else:
            painter.setPen(QPen(QColor(p.control_stroke_strong), SIZE["stroke"]))
            painter.setBrush(QColor(p.control_alt))
            painter.drawEllipse(dot.adjusted(0.5, 0.5, -0.5, -0.5))

        if self.hasFocus():
            painter.setPen(QPen(QColor(t.accent.text), SIZE["focus_stroke"]))
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.drawRoundedRect(rect.adjusted(-1, -1, 1, 1).adjusted(1, 1, -1, -1), r, r)
        painter.end()


# --------------------------------------------------------------------------- 三档宽度条


class WidthRangeDelegate(QStyledItemDelegate):
    """站点规则表“宽度范围”列：在共用的 0–2400 坐标轴上画出三档宽度。

    数据放在 ``Qt.UserRole``：``(compact, viewport, saturation)``。
    最窄 → 推荐 段用 ``accent.selection``，推荐 → 饱和 段用 ``accent.fill``，刻度用次要文字色。
    用委托绘制而不是 ``setCellWidget``：单元格控件在滚动 / 重排时容易错位重叠。
    """

    def paint(
        self,
        painter: QPainter,
        option: QStyleOptionViewItem,
        index: QModelIndex | QPersistentModelIndex,
    ) -> None:
        # 先让样式画选中 / 悬停底色（不画文字）
        opt = QStyleOptionViewItem(option)
        self.initStyleOption(opt, index)
        opt.text = ""
        widget = opt.widget  # type: ignore[attr-defined]
        style = widget.style() if widget is not None else None
        if style is not None:
            style.drawControl(QStyle.ControlElement.CE_ItemViewItem, opt, painter, widget)

        values = index.data(Qt.ItemDataRole.UserRole)
        if not isinstance(values, tuple) or len(values) != 3:
            return
        compact, viewport, saturation = (int(v) for v in values)
        theme = theme_manager().theme
        p = theme.p
        rect = QRectF(option.rect).adjusted(SPACE["md"], 0, -SPACE["md"], 0)  # type: ignore[attr-defined]
        axis_max = max(WIDTH_AXIS_MAX, saturation)

        def x_of(value: int) -> float:
            return rect.left() + rect.width() * min(1.0, max(0.0, value / axis_max))

        track_h = 4.0
        top = rect.center().y() - track_h / 2
        painter.save()
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(p.divider))
        painter.drawRoundedRect(QRectF(rect.left(), top, rect.width(), track_h), 2, 2)
        xc, xv, xs = x_of(compact), x_of(viewport), x_of(saturation)
        painter.setBrush(QColor(theme.accent.selection))
        painter.drawRect(QRectF(xc, top, max(0.0, xv - xc), track_h))
        painter.setBrush(QColor(theme.accent.fill))
        painter.drawRoundedRect(QRectF(xv, top, max(2.0, xs - xv), track_h), 2, 2)
        painter.setPen(QPen(QColor(flatten(p.text_secondary, p.window)), 1))
        for x in (xc, xv, xs):
            painter.drawLine(QPointF(x, top - 4), QPointF(x, top + track_h + 4))
        painter.restore()

    def sizeHint(
        self, option: QStyleOptionViewItem, index: QModelIndex | QPersistentModelIndex
    ) -> QSize:
        hint = super().sizeHint(option, index)
        return QSize(SPACE["xxl"] * 4, hint.height())


__all__ = [
    "WIDTH_AXIS_MAX",
    "ContentLayer",
    "ElidedLabel",
    "HeightStyleGlyph",
    "IconLabel",
    "ScreenPreview",
    "StatusDot",
    "StyleOptionCard",
    "WidthRangeDelegate",
    "breakable_path",
]


# --------------------------------------------------------------------------- 图标标签


class IconLabel(QLabel, ThemeAware):
    """主题感知的小图标（``wm.ui.icons``）。

    颜色按 ``tone``：``secondary`` / ``accent`` / 语义色（``success`` …）。
    """

    def __init__(
        self,
        name: str,
        size: int = SIZE["icon"],
        tone: str = "secondary",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._name = name
        self._size = size
        self._tone = tone
        self.setFixedSize(size, size)
        self._watch_theme()

    def set_icon(self, name: str, tone: str | None = None) -> None:
        self._name = name
        if tone is not None:
            self._tone = tone
        self.on_theme_changed(theme_manager().theme)

    def on_theme_changed(self, theme: Theme) -> None:
        p = theme.p
        if self._tone == "secondary":
            color = flatten(p.text_secondary, p.window)
        elif self._tone == "accent":
            color = flatten(theme.accent.text, p.window)
        else:
            color = _tone_color(theme, self._tone)
        self.setPixmap(icons.pixmap(self._name, color, self._size, dpr=self.devicePixelRatioF()))
