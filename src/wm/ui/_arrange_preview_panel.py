"""排布预览的幽灵框绘制与底部提示面板。"""

from __future__ import annotations

from collections.abc import Callable, Sequence

from PySide6.QtCore import QRect, QRectF, Qt, Signal
from PySide6.QtGui import (
    QColor,
    QFontMetrics,
    QPainter,
    QPaintEvent,
    QPen,
)
from PySide6.QtWidgets import QGridLayout, QHBoxLayout, QLabel, QSizePolicy, QVBoxLayout, QWidget

from wm.types import (
    LayoutCandidate,
    Rect,
)
from wm.ui._arrange_preview_common import (
    APPLY_LABEL,
    CANCEL_LABEL,
    CANDIDATE_BADGE,
    COST_LABELS,
    FOCUS_RING,
    GHOST_RADIUS,
    GHOST_STROKE,
    HINT_COLUMNS,
    HUD_CONTENT_WIDTH,
    HUD_MAX_WIDTH,
    KEY_HINTS,
    LABEL_INSET,
    RELAX_LABEL,
    SELECTED_LABEL,
    STACK_INSET,
    TITLE,
    TOTAL_COST_LABEL,
    UNMEASURED_LABEL,
    WHY_COLUMNS,
    GhostBox,
    _font,
    hud_window_flags,
)
from wm.ui.theme import Theme
from wm.ui.tokens import RADIUS, SIZE, SPACE, TYPE
from wm.ui.widgets import Badge, Button, FluentWindow, KeyCaps, text_label

# --------------------------------------------------------------------------- 绘制


class _PreviewArt:
    """幽灵框的全部绘制（真实浮层和图库预览共用一份代码，保证截图就是真实效果）。"""

    def __init__(self) -> None:
        self.f_name = _font("body_strong")
        self.f_caption = _font("caption")

    def paint(
        self,
        painter: QPainter,
        boxes: Sequence[tuple[GhostBox, QRectF]],
        selected_hwnd: int | None,
        theme: Theme,
    ) -> None:
        """画全部幽灵框。``boxes`` 是 (数据, 画布矩形) 列表，矩形已换算成画布坐标。"""
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setRenderHint(QPainter.RenderHint.TextAntialiasing, True)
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
        self,
        painter: QPainter,
        rect: QRectF,
        box: GhostBox,
        selected: bool,
        theme: Theme,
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
        reserve = self._unmeasured_width() + SPACE["xs"] if box.unmeasured else 0.0
        self._paint_label(painter, rect, box, theme, reserve)
        if box.unmeasured:
            self._paint_unmeasured(painter, rect, theme)
        painter.restore()

    # -- 标签 --------------------------------------------------------------

    def _unmeasured_width(self) -> float:
        metrics = QFontMetrics(self.f_caption)
        return metrics.horizontalAdvance(UNMEASURED_LABEL) + 2 * SPACE["sm"]

    def _paint_label(
        self,
        painter: QPainter,
        rect: QRectF,
        box: GhostBox,
        theme: Theme,
        reserve_right: float,
    ) -> None:
        """左上角的不透明标签：应用名（半粗）+ 角色小字。

        为什么标签要自己的底色：幽灵框是半透明强调色压在任意壁纸上，文字直接画上去对比度
        没法保证；用 ``flyout`` 底色垫一层，任何壁纸上都读得清。
        """
        p = theme.p
        inner = rect.adjusted(LABEL_INSET, LABEL_INSET, -LABEL_INSET, -LABEL_INSET)
        avail_w = inner.width() - reserve_right
        if avail_w < SPACE["xxl"] or inner.height() < TYPE["caption"].line:
            return  # 幽灵框太小：只画框，不塞文字（宁可不画，也不要画一坨截断的字）
        pad_x, pad_y = SPACE["sm"], SPACE["xs"]
        text_w = max(1, int(avail_w - 2 * pad_x))
        name_metrics = QFontMetrics(self.f_name)
        # 用 QRect 版 boundingRect：返回按 text_w 折行后的实际宽高
        name_box = name_metrics.boundingRect(
            QRect(0, 0, text_w, 0), Qt.TextFlag.TextWordWrap, box.app_name
        )
        name_h = name_box.height()
        sub_h = TYPE["caption"].line
        chip_h: float = name_h + sub_h + 2 * pad_y
        if chip_h > inner.height():
            # 高度只够一行：应用名退化成单行省略号，角色小字不画
            sub_h = 0
            name_h = name_metrics.height()
            chip_h = min(inner.height(), name_h + 2 * pad_y)
        name_w = min(text_w, name_box.width())
        sub_w = QFontMetrics(self.f_caption).horizontalAdvance(box.subtitle)
        chip_w = min(avail_w, max(name_w, sub_w) + 2 * pad_x)
        chip = QRectF(inner.left(), inner.top(), chip_w, chip_h)

        painter.save()
        painter.setPen(QPen(QColor(p.flyout_stroke), SIZE["stroke"]))
        painter.setBrush(QColor(p.flyout))
        painter.drawRoundedRect(
            chip.adjusted(0.5, 0.5, -0.5, -0.5), float(GHOST_RADIUS), float(GHOST_RADIUS)
        )
        painter.setClipRect(chip.adjusted(1, 1, -1, -1))
        painter.setPen(QColor(p.text))
        painter.setFont(self.f_name)
        name_rect = QRectF(chip.left() + pad_x, chip.top() + pad_y, chip_w - 2 * pad_x, name_h)
        if sub_h:
            painter.drawText(
                name_rect,
                Qt.TextFlag.TextWordWrap | Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignTop,
                box.app_name,
            )
        else:
            painter.drawText(
                name_rect,
                Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter,
                name_metrics.elidedText(
                    box.app_name, Qt.TextElideMode.ElideRight, int(name_rect.width())
                ),
            )
        if sub_h:
            painter.setFont(self.f_caption)
            painter.setPen(QColor(p.text_secondary))
            painter.drawText(
                QRectF(chip.left() + pad_x, name_rect.bottom(), chip_w - 2 * pad_x, sub_h),
                Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter,
                box.subtitle,
            )
        painter.restore()

    def _paint_unmeasured(self, painter: QPainter, rect: QRectF, theme: Theme) -> None:
        """右上角“未测量”胶囊：包络还是估计值，提醒这个窗口的尺寸没有实测依据。"""
        p = theme.p
        height = float(TYPE["caption"].line)
        width = self._unmeasured_width()
        pill = QRectF(rect.right() - LABEL_INSET - width, rect.top() + LABEL_INSET, width, height)
        painter.save()
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(p.caution_bg))
        painter.drawRoundedRect(pill, height / 2, height / 2)
        painter.setFont(self.f_caption)
        painter.setPen(QColor(p.caution))
        painter.drawText(pill, Qt.AlignmentFlag.AlignCenter, UNMEASURED_LABEL)
        painter.restore()


# --------------------------------------------------------------------------- 底部提示面板


class _HudPanel(FluentWindow):
    """底部提示面板：候选序号、选中窗口、键位说明、“为什么这样排”与应用 / 取消按钮。

    继承 ``FluentWindow`` 是为了拿到 Mica：Win11 上是系统材质，Win10 / 截图环境退回纯色
    ``window``。面板同样不抢焦点（``WindowDoesNotAcceptFocus``），按钮可点但不接受焦点。
    """

    apply_requested = Signal()
    cancel_requested = Signal()

    def __init__(self) -> None:
        super().__init__(None, backdrop=True)
        self.setWindowFlags(hud_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 排布预览")
        self._max_width = HUD_CONTENT_WIDTH + 2 * SPACE["lg"]
        self._content = HUD_CONTENT_WIDTH
        self._selected_full = ""

        self._title_label = text_label(TITLE, "section")
        self._candidate_badge = Badge(CANDIDATE_BADGE.format(index=1, count=1), "accent")
        self._relax_badge = Badge("", "caution")
        self._relax_badge.setVisible(False)
        self._selected_label = text_label("", "caption")
        self._cancel_btn = self._make_button(CANCEL_LABEL, "standard", self.cancel_requested.emit)
        self._apply_btn = self._make_button(APPLY_LABEL, "primary", self.apply_requested.emit)

        head = QHBoxLayout()
        head.setContentsMargins(0, 0, 0, 0)
        head.setSpacing(SPACE["sm"])
        head.addWidget(self._title_label)
        head.addWidget(self._candidate_badge)
        head.addWidget(self._relax_badge)
        head.addStretch(1)
        head.addWidget(self._selected_label)
        head.addWidget(self._cancel_btn)
        head.addWidget(self._apply_btn)

        self._why = self._build_why()
        self._why.setVisible(False)
        self._hints = self._build_hints()

        root = QVBoxLayout(self)
        root.setContentsMargins(SPACE["lg"], SPACE["md"], SPACE["lg"], SPACE["md"])
        root.setSpacing(SPACE["md"])
        root.addLayout(head)
        root.addWidget(self._why)
        root.addWidget(self._hints)
        self._relayout()

    # -- 构造辅助 ----------------------------------------------------------

    @staticmethod
    def _make_button(text: str, variant: str, slot: Callable[[], None]) -> Button:
        btn = Button(text, variant, on_click=slot)
        # 不接受焦点：点击按钮不会把键盘焦点从用户正在用的窗口拉过来，也不会出现焦点框
        btn.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        btn.setCursor(Qt.CursorShape.PointingHandCursor)
        return btn

    def _build_hints(self) -> QWidget:
        """键位说明：每项是“键帽 + 短说明”，各项按列左对齐。

        键帽和说明放在同一个水平布局里（间距 ``xs + xxs``），键帽之间用 ``KeyCaps`` 自带的
        ``xs`` 间距——上一版键帽互相重叠，就是因为把键帽塞进固定宽度的格子里、被布局压到
        最小尺寸；这里按内容定宽，并且面板宽度会跟着这一行的自然宽度走（见 ``_relayout``），
        窄屏时重排成更少的列，绝不挤压键帽。
        """
        host = QWidget()
        grid = QGridLayout(host)
        grid.setContentsMargins(0, 0, 0, 0)
        grid.setHorizontalSpacing(SPACE["md"])
        grid.setVerticalSpacing(SPACE["sm"])
        self._hint_items: list[QWidget] = []
        for row, items in enumerate(KEY_HINTS):
            for col, (combo, label, tip) in enumerate(items):
                item = QWidget()
                item.setToolTip(tip)
                line = QHBoxLayout(item)
                line.setContentsMargins(0, 0, 0, 0)
                line.setSpacing(SPACE["xs"] + SPACE["xxs"])
                caps = KeyCaps(combo)
                caps.setSizePolicy(QSizePolicy.Policy.Fixed, QSizePolicy.Policy.Fixed)
                line.addWidget(caps)
                line.addWidget(text_label(label, "caption"))
                grid.addWidget(item, row, col, Qt.AlignmentFlag.AlignLeft)
                self._hint_items.append(item)
        self._hint_columns = HINT_COLUMNS
        grid.setColumnStretch(HINT_COLUMNS, 1)
        return host

    def _reflow_hints(self, columns: int) -> None:
        """把键位说明重排成 ``columns`` 列（只移动控件，不重建）。"""
        if columns == self._hint_columns:
            return
        grid = self._hints.layout()
        assert isinstance(grid, QGridLayout)
        for item in self._hint_items:
            grid.removeWidget(item)
        for col in range(grid.columnCount()):
            grid.setColumnStretch(col, 0)
        for index, item in enumerate(self._hint_items):
            grid.addWidget(item, index // columns, index % columns, Qt.AlignmentFlag.AlignLeft)
        grid.setColumnStretch(columns, 1)
        self._hint_columns = columns

    def _build_why(self) -> QWidget:
        """“为什么这样排”：求解器的一句解释 + 各代价分项（按数值从大到小）。"""
        host = QWidget()
        grid = QGridLayout(host)
        grid.setContentsMargins(0, 0, 0, 0)
        grid.setHorizontalSpacing(SPACE["md"])
        grid.setVerticalSpacing(SPACE["xs"])
        self._why_text = text_label("", "caption", wrap=True)
        grid.addWidget(self._why_text, 0, 0, 1, WHY_COLUMNS)
        self._cost_grid = QGridLayout()
        self._cost_grid.setContentsMargins(0, 0, 0, 0)
        self._cost_grid.setHorizontalSpacing(SPACE["md"])
        self._cost_grid.setVerticalSpacing(SPACE["xxs"])
        grid.addLayout(self._cost_grid, 1, 0, 1, WHY_COLUMNS)
        self._cost_labels: dict[str, tuple[QLabel, QLabel]] = {
            key: (text_label(name, "caption"), text_label("", "mono"))
            for key, name in COST_LABELS.items()
        }
        self._total_labels = (text_label(TOTAL_COST_LABEL, "section"), text_label("", "mono"))
        return host

    # -- 只读状态（测试用） ------------------------------------------------

    @property
    def why_visible(self) -> bool:
        return not self._why.isHidden()

    @property
    def why_text(self) -> str:
        return self._why_text.text()

    @property
    def candidate_text(self) -> str:
        return self._candidate_badge.text()

    @property
    def selected_text(self) -> str:
        return self._selected_label.text()

    def hint_items(self) -> list[QWidget]:
        """键位说明里的每一项（测试用：检查键帽与文字不重叠）。"""
        return list(self._hint_items)

    # -- 内容 --------------------------------------------------------------

    def set_max_width(self, width: int) -> None:
        """面板允许的最大宽度（工作区宽度减去两侧留白，且不超过页面内容列上限）。"""
        self._max_width = max(1, min(width, HUD_MAX_WIDTH))
        self._relayout()

    def set_content(
        self,
        *,
        index: int,
        count: int,
        candidate: LayoutCandidate | None,
        selected: GhostBox | None,
    ) -> None:
        self._candidate_badge.setText(CANDIDATE_BADGE.format(index=index + 1, count=count))
        relax = candidate.relaxation_level if candidate is not None else 0
        self._relax_badge.setVisible(relax > 0)
        if relax > 0:
            self._relax_badge.setText(f"{RELAX_LABEL} {relax} 级")
        self._selected_full = SELECTED_LABEL.format(name=selected.app_name) if selected else ""
        if candidate is not None:
            self._why_text.setText(candidate.explanation)
            self._fill_costs(candidate)
        self._relayout()

    def set_why_visible(self, visible: bool) -> None:
        self._why.setVisible(visible)
        self._relayout()

    def _fill_costs(self, candidate: LayoutCandidate) -> None:
        """按数值从大到小重排代价分项（只移动控件，不重建）。"""
        grid = self._cost_grid
        items = sorted(candidate.cost_breakdown.items(), key=lambda kv: (-kv[1], kv[0]))
        for name_label, value_label in self._cost_labels.values():
            for widget in (name_label, value_label):
                grid.removeWidget(widget)
                widget.setVisible(False)
        for index, (key, value) in enumerate(items):
            name_label, value_label = self._cost_labels.get(
                key, (text_label(key, "caption"), text_label("", "mono"))
            )
            self._cost_labels[key] = (name_label, value_label)
            value_label.setText(f"{value:.2f}")
            row, col = index // 2, (index % 2) * 2
            grid.addWidget(name_label, row, col, Qt.AlignmentFlag.AlignLeft)
            grid.addWidget(value_label, row, col + 1, Qt.AlignmentFlag.AlignRight)
            name_label.setVisible(True)
            value_label.setVisible(True)
        total_name, total_value = self._total_labels
        for widget in (total_name, total_value):
            grid.removeWidget(widget)
        total_value.setText(f"{candidate.total_cost:.2f}")
        row = (len(items) + 1) // 2
        grid.addWidget(total_name, row, 0, Qt.AlignmentFlag.AlignLeft)
        grid.addWidget(total_value, row, 1, Qt.AlignmentFlag.AlignRight)

    def _relayout(self) -> None:
        """按可用宽度定面板宽度：键位说明放不下就重排成更少的列，文字在这个宽度里换行。

        面板宽度跟着键位说明的自然宽度走（不小于 ``HUD_CONTENT_WIDTH``、不超过可用宽度），
        所以键帽永远不会被布局压到最小尺寸——上一版键帽互相重叠就是这么来的。
        """
        avail = max(1, self._max_width - 2 * SPACE["lg"])
        for columns in (HINT_COLUMNS, 3, 2):
            self._reflow_hints(columns)
            if self._hints.sizeHint().width() <= avail:
                break
        natural = self._hints.sizeHint().width()
        content = min(avail, max(HUD_CONTENT_WIDTH, natural))
        self._content = content
        self._why_text.setFixedWidth(content)
        self.setFixedWidth(content + 2 * SPACE["lg"])
        self._apply_selected()
        self.adjustSize()

    def _apply_selected(self) -> None:
        """“选中：xxx”。应用名极长时省略并把全文放进 tooltip，绝不把标题行撑破。"""
        fixed = (
            self._title_label.sizeHint().width()
            + self._candidate_badge.sizeHint().width()
            + self._cancel_btn.sizeHint().width()
            + self._apply_btn.sizeHint().width()
            + 5 * SPACE["sm"]
        )
        if not self._relax_badge.isHidden():
            fixed += self._relax_badge.sizeHint().width() + SPACE["sm"]
        cap = max(SPACE["xxl"], self._content - fixed)
        metrics = QFontMetrics(self._selected_label.font())
        shown = metrics.elidedText(self._selected_full, Qt.TextElideMode.ElideRight, cap)
        self._selected_label.setText(shown)
        self._selected_label.setToolTip(self._selected_full if shown != self._selected_full else "")

    def place(self, area: Rect) -> None:
        """把面板放到工作区（逻辑坐标）底部居中，离下边 ``SPACE["lg"]``。"""
        self.set_max_width(area.width - 2 * SPACE["lg"])
        self._relayout()
        x = area.x + (area.width - self.width()) // 2
        y = area.y + area.height - self.height() - SPACE["lg"]
        self.move(max(area.x, x), max(area.y, y))

    # -- 绘制 --------------------------------------------------------------

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        """圆角底：Mica 生效时擦成透明让系统材质透出来，否则画纯色 ``window``。

        和 ``FluentWindow`` 的区别只有圆角：面板是无边框浮层，方角会和 Win11 的圆角窗口
        打架；Win11 上圆角由 DWM 负责（``effects.enable_backdrop`` 里设了圆角偏好）。
        """
        del event
        p = self._theme.p
        radius = float(RADIUS["window"])
        body = QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5)
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        if self.backdrop_active:
            painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_Source)
            painter.fillRect(self.rect(), Qt.GlobalColor.transparent)
            painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_SourceOver)
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(QColor(p.layer))
            painter.drawRoundedRect(body, radius, radius)
        else:
            painter.setPen(QPen(QColor(p.flyout_stroke), SIZE["stroke"]))
            painter.setBrush(QColor(p.window))
            painter.drawRoundedRect(body, radius, radius)
        painter.end()
