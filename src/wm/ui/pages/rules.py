"""页面 3：规则与探测策略（Rules & Probing）。

本页把“窗口高度风格 / 探测反馈”做成可编辑卡片，并把后端内置的站点规则、终端与多窗格
策略透明化呈现——全部基于现有只读模块（``wm.sites`` / ``wm.settings``），零后端改动。

四态设计：

- **正常态**：风格卡片选中态清晰，站点规则表可按类型筛选或搜索；
- **空态**：站点规则搜索无匹配时显示轻量“无匹配规则”提示；
- **探测中态**：顶部提示条说明“修改将在下一次探测时生效”；
- **异常态**：宽高比 / 倒计时越界由数值框自动钳位，``Settings.validate()`` 兜底。
"""

from __future__ import annotations

from PySide6.QtCore import QEvent, QRectF, Qt, Signal
from PySide6.QtGui import QEnterEvent, QPainter, QPaintEvent, QPen
from PySide6.QtWidgets import (
    QAbstractButton,
    QComboBox,
    QDoubleSpinBox,
    QHBoxLayout,
    QHeaderView,
    QLineEdit,
    QSizePolicy,
    QSpinBox,
    QVBoxLayout,
    QWidget,
)

from wm import settings as settings_mod
from wm.settings import Settings
from wm.sites import ALL_RULES, SiteKind, SiteRule
from wm.ui.pages.base import PageBase
from wm.ui.tables import make_table, read_only_table, table_item
from wm.ui.tokens import (
    RADIUS_LG,
    SPACE_MD,
    SPACE_SM,
    TYPE_CAPTION,
    active_palette,
    make_font,
    qcolor,
)
from wm.ui.visuals import HeightStyleGlyph, WidthRangeBar
from wm.ui.widgets import (
    Banner,
    Card,
    GlyphWidget,
    KeycapRow,
    StatusPill,
    ToggleSwitch,
    label,
)

# SiteKind → 中文与胶囊语义色
KIND_LABELS: dict[SiteKind, str] = {
    SiteKind.VIDEO: "视频页",
    SiteKind.MEDIA_GRID: "图文网格",
    SiteKind.TEXT_FEED: "文字信息流",
    SiteKind.CODE: "代码托管",
    SiteKind.UNKNOWN: "通用兜底",
}
KIND_TONES: dict[SiteKind, str] = {
    SiteKind.VIDEO: "info",
    SiteKind.MEDIA_GRID: "accent",
    SiteKind.TEXT_FEED: "neutral",
    SiteKind.CODE: "warning",
    SiteKind.UNKNOWN: "neutral",
}
# 高度策略说明：视频页高度随宽度插值，其余用满工作区高度
KIND_HEIGHT_HINT: dict[SiteKind, str] = {
    SiteKind.VIDEO: "高度随宽度插值",
}
# 风格卡片在标签里没有括号说明时用的兜底副标题
_STYLE_HINTS: dict[str, str] = {
    "aspect": "宽越大越接近 16:10",
    "ratio": "用下面的数值（宽 ÷ 高）",
    "full": "高度用满工作区",
}


def _split_label(text: str) -> tuple[str, str]:
    """把 ``协调比例（默认，宽越大越接近 16:10）`` 拆成 ``(标题, 说明)``。"""
    if "（" in text and text.endswith("）"):
        head, _, rest = text.partition("（")
        return head, rest[:-1]
    return text, ""


class HeightStyleCard(QAbstractButton):
    """高度风格单选卡片：微型示意图 + 标题 + 说明，选中态用强调色描边 + 浅底。"""

    def __init__(
        self,
        key: str,
        title: str,
        description: str,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._key = key
        self._hover = False
        self.setCheckable(True)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setMinimumSize(150, 136)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)

        layout = QVBoxLayout(self)
        layout.setContentsMargins(SPACE_MD, SPACE_MD, SPACE_MD, SPACE_MD)
        layout.setSpacing(SPACE_SM)
        self._glyph = HeightStyleGlyph(key, self)
        self._title = label(title, "body")
        self._title.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._desc = label(description, "caption")
        self._desc.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._desc.setWordWrap(True)
        layout.addWidget(self._glyph, 0, Qt.AlignmentFlag.AlignHCenter)
        layout.addWidget(self._title)
        layout.addWidget(self._desc)
        layout.addStretch(1)

    def key(self) -> str:
        return self._key

    def setChecked(self, checked: bool) -> None:  # noqa: N802 - Qt 命名
        super().setChecked(checked)
        self._glyph.set_active(checked)
        self.update()

    def enterEvent(self, event: QEnterEvent) -> None:  # noqa: N802 - Qt 命名
        self._hover = True
        self.update()
        super().enterEvent(event)

    def leaveEvent(self, event: QEvent) -> None:  # noqa: N802 - Qt 命名
        self._hover = False
        self.update()
        super().leaveEvent(event)

    def refresh_theme(self) -> None:
        self._glyph.set_active(self.isChecked())
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        rect = QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5)
        checked = self.isChecked()
        if checked:
            painter.setPen(QPen(qcolor(palette.accent), 1.5))
            painter.setBrush(qcolor(palette.accent_subtle))
        elif self._hover:
            painter.setPen(QPen(qcolor(palette.border_strong), 1.0))
            painter.setBrush(qcolor(palette.surface_hover))
        else:
            painter.setPen(QPen(qcolor(palette.border_default), 1.0))
            painter.setBrush(qcolor(palette.surface))
        painter.drawRoundedRect(rect, RADIUS_LG, RADIUS_LG)
        if self.hasFocus():
            pen = QPen(qcolor(palette.accent), 1.0)
            pen.setStyle(Qt.PenStyle.DashLine)
            painter.setPen(pen)
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.drawRoundedRect(
                rect.adjusted(2.5, 2.5, -2.5, -2.5), RADIUS_LG - 2, RADIUS_LG - 2
            )
        painter.end()


class RulesPage(PageBase):
    """规则与探测策略页。"""

    changed = Signal()

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__("规则与策略", "窗口高度风格、探测反馈与内置站点规则", parent)
        self._mono = make_font(TYPE_CAPTION, mono=True)
        self._style_cards: dict[str, HeightStyleCard] = {}
        self._rules: tuple[SiteRule, ...] = ALL_RULES
        self._syncing = False

        self._build_probing_banner()
        self._build_style_card()
        self._build_feedback_card()
        self._build_site_rules()
        self._build_builtin_notes()
        self.set_style("aspect")

    # ------------------------------------------------------------------ 构建

    def _build_probing_banner(self) -> None:
        self._probing_banner = Banner(
            "当前正在执行探测，修改后的策略将在下一次探测时生效",
            "info",
        )
        self._probing_banner.setVisible(False)
        self.body().addWidget(self._probing_banner)

    def _build_style_card(self) -> None:
        card = Card("窗口高度风格", "决定适配后窗口有多高")
        row = QHBoxLayout()
        row.setSpacing(SPACE_MD)
        for key in settings_mod.HEIGHT_STYLES:
            title, description = _split_label(settings_mod.HEIGHT_STYLE_LABELS[key])
            style_card = HeightStyleCard(key, title, description or _STYLE_HINTS.get(key, ""))
            style_card.toggled.connect(lambda _checked, k=key: self._on_card_toggled(k))
            row.addWidget(style_card, 1)
            self._style_cards[key] = style_card
        card.add_layout(row)

        ratio_row = QHBoxLayout()
        ratio_row.setSpacing(SPACE_SM)
        ratio_row.addWidget(label("固定宽高比（宽 ÷ 高）", "body"))
        self._ratio_spin = QDoubleSpinBox()
        self._ratio_spin.setRange(settings_mod.RATIO_MIN, settings_mod.RATIO_MAX)
        self._ratio_spin.setSingleStep(0.05)
        self._ratio_spin.setDecimals(2)
        self._ratio_spin.valueChanged.connect(lambda _value: self.changed.emit())
        ratio_row.addWidget(self._ratio_spin)
        ratio_row.addWidget(label("仅在“固定宽高比”风格下生效", "caption"))
        ratio_row.addStretch(1)
        card.add_layout(ratio_row)
        self.body().addWidget(card)

    def _build_feedback_card(self) -> None:
        card = Card("探测交互反馈", "结果提示与进度浮层")
        timeout_row = QHBoxLayout()
        timeout_row.setSpacing(SPACE_SM)
        timeout_row.addWidget(label("结果提示卡片倒计时", "body"))
        self._timeout_spin = QSpinBox()
        self._timeout_spin.setRange(2, 60)
        self._timeout_spin.setSuffix(" 秒")
        self._timeout_spin.valueChanged.connect(lambda _value: self.changed.emit())
        timeout_row.addWidget(self._timeout_spin)
        timeout_row.addWidget(label("倒计时结束后自动保留结果", "caption"))
        timeout_row.addStretch(1)
        card.add_layout(timeout_row)

        overlay_row = QHBoxLayout()
        overlay_row.setSpacing(SPACE_SM)
        overlay_row.addWidget(label("探测时显示进度浮层", "body"))
        self._overlay_check = ToggleSwitch()
        self._overlay_check.toggled.connect(lambda _checked: self.changed.emit())
        overlay_row.addWidget(self._overlay_check)
        overlay_row.addWidget(label("关闭后只在目标窗口外画边框", "caption"))
        overlay_row.addStretch(1)
        card.add_layout(overlay_row)
        self.body().addWidget(card)

    def _build_site_rules(self) -> None:
        card = Card("内置浏览器站点规则", "只读 · 96 DPI 视口像素")
        toolbar = QHBoxLayout()
        toolbar.setSpacing(SPACE_SM)
        self._rule_search = QLineEdit()
        self._rule_search.setPlaceholderText("搜索站点 id…")
        self._rule_search.setClearButtonEnabled(True)
        self._rule_search.textChanged.connect(lambda _text: self._render_rules())
        self._kind_combo = QComboBox()
        self._kind_combo.addItem("全部类型", "all")
        for kind in KIND_LABELS:
            self._kind_combo.addItem(KIND_LABELS[kind], kind.value)
        self._kind_combo.currentIndexChanged.connect(lambda _index: self._render_rules())
        toolbar.addWidget(self._rule_search, 1)
        toolbar.addWidget(self._kind_combo)
        card.add_layout(toolbar)

        self._rules_table = make_table(
            ["站点", "类型", "三档宽度（最窄 / 推荐 / 饱和）", "高度策略"],
            row_height=48,
        )
        read_only_table(self._rules_table)
        header = self._rules_table.horizontalHeader()
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(2, QHeaderView.ResizeMode.Stretch)
        header.setSectionResizeMode(3, QHeaderView.ResizeMode.ResizeToContents)
        self._rules_table.setMinimumHeight(180)
        card.add(self._rules_table)

        self._rules_empty = label("没有匹配的站点规则", "caption")
        self._rules_empty.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._rules_empty.setVisible(False)
        card.add(self._rules_empty)
        self.body().addWidget(card)
        self._render_rules()

    def _build_builtin_notes(self) -> None:
        card = Card("内置多窗格与终端策略", "只读说明")
        notes: list[tuple[str, str]] = [
            ("终端（Windows Terminal / Claude Code / Codex）按 120 列估算宽度。", ""),
            ("桌面多栏应用自动识别布局断点，并保底窗格宽 560 px（96 DPI），永不缩掉已有窗格。", ""),
            ("手动保存始终优先于自动探测结果。", "Ctrl+Alt+S"),
        ]
        self._save_keys: KeycapRow | None = None
        for text, keycaps in notes:
            row = QHBoxLayout()
            row.setSpacing(SPACE_SM)
            row.addWidget(GlyphWidget("info", 14, "text_muted"), 0, Qt.AlignmentFlag.AlignTop)
            note = label(text, "body")
            note.setWordWrap(True)
            row.addWidget(note, 1)
            if keycaps:
                self._save_keys = KeycapRow(keycaps)
                row.addWidget(self._save_keys, 0, Qt.AlignmentFlag.AlignTop)
            card.add_layout(row)
        self.body().addWidget(card)

    # ------------------------------------------------------------------ 数据

    def _render_rules(self) -> None:
        """按搜索词 + 类型筛选渲染站点规则表。"""
        needle = self._rule_search.text().strip().lower()
        kind_key = str(self._kind_combo.currentData())
        shown = [
            rule
            for rule in self._rules
            if (kind_key == "all" or rule.kind.value == kind_key) and needle in rule.site_id.lower()
        ]
        table = self._rules_table
        table.setRowCount(len(shown))
        for row, rule in enumerate(shown):
            table.setItem(row, 0, table_item(rule.site_id, font=self._mono))
            table.setItem(row, 1, table_item(KIND_LABELS.get(rule.kind, rule.kind.value)))
            table.setItem(
                row,
                2,
                table_item(
                    f"{rule.compact_width} / {rule.viewport_width} / {rule.saturation_width}"
                ),
            )
            table.setItem(row, 3, table_item(KIND_HEIGHT_HINT.get(rule.kind, "占满工作区高度")))
            table.setCellWidget(
                row,
                1,
                StatusPill(KIND_LABELS.get(rule.kind, ""), KIND_TONES.get(rule.kind, "neutral")),
            )
            table.setCellWidget(
                row,
                2,
                WidthRangeBar(rule.compact_width, rule.viewport_width, rule.saturation_width),
            )
        empty = not shown
        table.setVisible(not empty)
        self._rules_empty.setVisible(empty)

    def current_style(self) -> str:
        """当前选中的高度风格键。"""
        for key, card in self._style_cards.items():
            if card.isChecked():
                return key
        return "aspect"

    def set_style(self, key: str) -> None:
        """选中某个高度风格（未知键退回 ``aspect``）。"""
        target = key if key in self._style_cards else "aspect"
        self._syncing = True
        try:
            for name, card in self._style_cards.items():
                card.setChecked(name == target)
        finally:
            self._syncing = False
        self._sync_ratio_enabled()

    def preferences(self) -> tuple[str, float, int, bool]:
        """收集本页可编辑项：``(风格, 宽高比, 倒计时秒, 是否显示进度浮层)``。"""
        return (
            self.current_style(),
            round(self._ratio_spin.value(), 2),
            self._timeout_spin.value(),
            self._overlay_check.isChecked(),
        )

    def load_preferences(self, settings: Settings) -> None:
        """把 ``Settings`` 装进控件。"""
        self.set_style(settings.height_style)
        self._ratio_spin.setValue(settings.custom_ratio)
        self._timeout_spin.setValue(settings.toast_timeout_s)
        self._overlay_check.setChecked(settings.show_progress_overlay)
        self._sync_ratio_enabled()

    def set_probing(self, probing: bool) -> None:
        """探测中态：显示 / 隐藏顶部提示条。"""
        self._probing_banner.setVisible(probing)

    def set_save_hotkey(self, combo: str) -> None:
        """说明卡片里的“手动保存”键帽跟随当前设置。"""
        if self._save_keys is not None:
            self._save_keys.set_combo(combo)

    # ------------------------------------------------------------------ 内部

    def _on_card_toggled(self, key: str) -> None:
        """单选：点哪张选中哪张，其余取消（不用 autoExclusive，避免跨父级失效）。"""
        if self._syncing:
            return
        card = self._style_cards.get(key)
        if card is None:
            return
        if card.isChecked():
            self._syncing = True
            try:
                for name, other in self._style_cards.items():
                    if name != key:
                        other.setChecked(False)
            finally:
                self._syncing = False
        elif not any(item.isChecked() for item in self._style_cards.values()):
            card.setChecked(True)  # 至少保留一个选中项
        self._sync_ratio_enabled()
        self.changed.emit()

    def _sync_ratio_enabled(self) -> None:
        """宽高比数值只在“固定宽高比”风格下有意义，其他风格置灰避免误解。"""
        self._ratio_spin.setEnabled(self.current_style() == "ratio")

    # ------------------------------------------------------------------ 兼容旧属性名

    @property
    def style_cards(self) -> dict[str, HeightStyleCard]:
        return self._style_cards

    @property
    def ratio_spin(self) -> QDoubleSpinBox:
        return self._ratio_spin

    @property
    def timeout_spin(self) -> QSpinBox:
        return self._timeout_spin

    @property
    def overlay_check(self) -> ToggleSwitch:
        return self._overlay_check


__all__ = ["HeightStyleCard", "KIND_LABELS", "RulesPage"]
