"""规则与策略页：窗口高度风格、探测反馈、内置站点规则（只读）。

- 高度风格做成三张带图示的单选卡片（比下拉框更直观：一眼看出“协调 / 占满 / 固定比例”的区别）；
  宽、中窗口三列并排，窄窗口改成竖排的横向卡片。
- 站点规则表直接读 ``wm.sites.ALL_RULES``，可搜索、可按类型筛选；
  “宽度范围”列用委托画三档宽度条（窄窗口隐藏该列，数字列仍完整）。
- 本页控件的改动只在点“应用”后生效，改动时通过 ``on_changed`` 通知窗口显示“未应用”标记。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QButtonGroup,
    QComboBox,
    QDoubleSpinBox,
    QGridLayout,
    QHBoxLayout,
    QHeaderView,
    QLineEdit,
    QSpinBox,
    QWidget,
)

from wm import settings as settings_mod
from wm.sites import ALL_RULES, SiteKind, SiteRule
from wm.ui import texts
from wm.ui.pages.common import (
    TIER_NARROW,
    make_table,
    reflow_grid,
    table_height_for_rows,
    table_item,
)
from wm.ui.pages.visuals import WIDTH_AXIS_MAX, StyleOptionCard, WidthRangeDelegate
from wm.ui.tokens import SPACE
from wm.ui.widgets import Card, EmptyState, InfoBar, Page, SettingCard, ToggleSwitch, text_label

# 高度风格卡片的文案（顺序即显示顺序；“固定比例”放最后，紧挨着它的数值设置）
STYLE_OPTIONS: list[tuple[str, str, str]] = [
    ("aspect", "协调比例", "默认。窗口越宽，高度越接近 16:10 的观感"),
    ("full", "占满屏幕高度", "高度用满工作区，只调整宽度"),
    ("ratio", "固定宽高比", "按下方设定的“宽 ÷ 高”计算高度"),
]

KIND_LABELS: dict[SiteKind, str] = {
    SiteKind.VIDEO: "视频播放页",
    SiteKind.MEDIA_GRID: "图文网格",
    SiteKind.TEXT_FEED: "文字信息流",
    SiteKind.CODE: "代码托管",
    SiteKind.UNKNOWN: "通用兜底",
}

RULE_HEADERS = ["站点", "类型", "最窄 · 推荐 · 饱和", "宽度范围", "高度"]
COL_SITE, COL_KIND, COL_WIDTHS, COL_RANGE, COL_HEIGHT = range(5)


def height_policy_text(rule: SiteRule) -> str:
    return "随宽度插值" if rule.kind is SiteKind.VIDEO else "占满工作区"


def filter_rules(rules: tuple[SiteRule, ...], needle: str, kind: str = "all") -> list[SiteRule]:
    """按站点 id / 类型名搜索并按类型筛选站点规则（纯函数）。"""
    needle = needle.strip().lower()
    result: list[SiteRule] = []
    for rule in rules:
        if kind != "all" and rule.kind.value != kind:
            continue
        haystack = f"{rule.site_id} {KIND_LABELS.get(rule.kind, '')}".lower()
        if needle in haystack:
            result.append(rule)
    return result


class RulesPage(Page):
    """规则与策略页。"""

    def __init__(self, *, on_changed: Callable[[], None], parent: QWidget | None = None) -> None:
        super().__init__(
            "规则与策略", "决定适配后窗口有多高、探测时怎样反馈，以及浏览器的站点预设。", parent
        )
        self._on_changed = on_changed
        self._tier = ""
        self._build_height_style()
        self._build_feedback()
        self._build_arrange()
        self._build_site_rules()

    # ------------------------------------------------------------------ 高度风格

    def _build_height_style(self) -> None:
        self.section("窗口高度风格")
        self.style_cards: dict[str, StyleOptionCard] = {}
        self._style_group = QButtonGroup(self)
        self._style_group.setExclusive(True)
        for key, title, desc in STYLE_OPTIONS:
            card = StyleOptionCard(key, title, desc)
            card.clicked.connect(lambda _c=False: self._on_style_clicked())
            self._style_group.addButton(card)
            self.style_cards[key] = card
        self.style_cards["aspect"].setChecked(True)
        self._style_grid = QGridLayout()
        self._style_grid.setContentsMargins(0, 0, 0, SPACE["xs"])
        self._style_grid.setSpacing(SPACE["sm"])
        reflow_grid(self._style_grid, list(self.style_cards.values()), 3)
        self.add(self._style_grid)

        self.ratio_spin = QDoubleSpinBox()
        self.ratio_spin.setRange(settings_mod.RATIO_MIN, settings_mod.RATIO_MAX)
        self.ratio_spin.setSingleStep(0.05)
        self.ratio_spin.setDecimals(2)
        self.ratio_spin.valueChanged.connect(lambda _v: self._on_changed())
        self.ratio_card = SettingCard(
            "固定宽高比", "宽 ÷ 高，例如 1.60 即 16:10。仅在“固定宽高比”风格下生效", icon="ruler"
        )
        self.ratio_card.title_label.setWordWrap(True)
        self.ratio_card.add_control(self.ratio_spin)
        self.add(self.ratio_card)

    def height_style(self) -> str:
        for key, card in self.style_cards.items():
            if card.isChecked():
                return key
        return "aspect"

    def set_height_style(self, key: str) -> None:
        card = self.style_cards.get(key) or self.style_cards["aspect"]
        card.setChecked(True)
        self._sync_ratio_enabled()

    def _on_style_clicked(self) -> None:
        self._sync_ratio_enabled()
        self._on_changed()

    def _sync_ratio_enabled(self) -> None:
        """宽高比数值只在“固定宽高比”风格下有意义，其他风格置灰避免误解。"""
        enabled = self.height_style() == "ratio"
        self.ratio_spin.setEnabled(enabled)
        self.ratio_card.title_label.setEnabled(enabled)

    # ------------------------------------------------------------------ 探测反馈

    def _build_feedback(self) -> None:
        self.section("探测反馈")
        self.timeout_spin = QSpinBox()
        self.timeout_spin.setRange(2, 60)
        self.timeout_spin.setSuffix(" 秒")
        self.timeout_spin.valueChanged.connect(lambda _v: self._on_changed())
        timeout_card = SettingCard(
            "结果卡片停留时间", "探测完成后结果卡片显示多久；倒计时内可以撤销或微调", icon="timer"
        )
        timeout_card.title_label.setWordWrap(True)
        timeout_card.add_control(self.timeout_spin)
        self.add(timeout_card)
        self.spacing(SPACE["xs"])

        self.overlay_check = ToggleSwitch(True)
        self.overlay_check.toggled.connect(lambda _c: self._on_changed())
        overlay_card = SettingCard(
            "探测时显示进度浮层", "在目标窗口周围显示探测进度，可随时按 Esc 取消", icon="layers"
        )
        overlay_card.title_label.setWordWrap(True)
        overlay_card.add_control(self.overlay_check)
        self.add(overlay_card)
        self.spacing(SPACE["xs"])

        self.video_hint_check = ToggleSwitch(True)
        self.video_hint_check.toggled.connect(lambda _c: self._on_changed())
        video_card = SettingCard(
            "视频黑边提示",
            "前台浏览器或播放器在播视频且出现持续黑边时，弹出卡片询问是否按视频比例适配（Ctrl+Alt+V）",
            icon="resize",
        )
        video_card.title_label.setWordWrap(True)
        video_card.add_control(self.video_hint_check)
        self.add(video_card)

    # ------------------------------------------------------------------ 能力 B：多窗口排布

    def _build_arrange(self) -> None:
        self.section("多窗口排布（能力 B）")
        self.arrange_enabled_check = ToggleSwitch(True)
        self.arrange_enabled_check.toggled.connect(lambda _c: self._on_changed())
        arrange_card = SettingCard(
            "启用多窗口自动排布",
            "按快捷键（默认 Ctrl+Alt+L）一键排布当前桌面多个窗口；关闭后将停用该快捷键与托盘入口",
            icon="layers",
        )
        arrange_card.title_label.setWordWrap(True)
        arrange_card.add_control(self.arrange_enabled_check)
        self.add(arrange_card)

    # ------------------------------------------------------------------ 站点规则

    def _build_site_rules(self) -> None:
        self.section("浏览器站点规则")
        card = Card(padding=SPACE["lg"])
        card.body.setSpacing(SPACE["md"])
        intro = text_label(
            "浏览器按站点套用预设宽度，不逐档探测。数值是 100% 缩放下的网页视口像素，只读。",
            "secondary",
            wrap=True,
        )
        card.body.addWidget(intro)

        toolbar = QHBoxLayout()
        toolbar.setSpacing(SPACE["sm"])
        self.rule_search = QLineEdit()
        self.rule_search.setPlaceholderText(texts.A11Y_RULE_SEARCH)
        self.rule_search.setAccessibleName(texts.A11Y_RULE_SEARCH)
        self.rule_search.setClearButtonEnabled(True)
        self.rule_search.textChanged.connect(lambda _t: self.render_rules())
        self.kind_combo = QComboBox()
        self.kind_combo.setAccessibleName(texts.A11Y_RULE_KIND)
        self.kind_combo.addItem("全部类型", "all")
        for kind, label in KIND_LABELS.items():
            self.kind_combo.addItem(label, kind.value)
        self.kind_combo.currentIndexChanged.connect(lambda _i: self.render_rules())
        toolbar.addWidget(self.rule_search, 1)
        toolbar.addWidget(self.kind_combo)
        card.body.addLayout(toolbar)

        self.rules_table = make_table(RULE_HEADERS, stretch_column=COL_RANGE)
        self.rules_table.setSelectionMode(self.rules_table.SelectionMode.NoSelection)
        self.rules_table.setItemDelegateForColumn(COL_RANGE, WidthRangeDelegate(self.rules_table))
        self.rules_table.setVerticalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.rules_empty = EmptyState("search", "没有匹配的站点规则", "换个关键词或类型试试。")
        self.rules_empty.setVisible(False)
        card.body.addWidget(self.rules_table)
        card.body.addWidget(self.rules_empty)
        self.legend = text_label(
            f"宽度范围：坐标轴 0–{WIDTH_AXIS_MAX} px；浅色段为最窄 → 推荐，深色段为推荐 → 饱和"
            "（再宽只会增加两侧留白）。",
            "caption",
            wrap=True,
        )
        card.body.addWidget(self.legend)
        self.add(card)

        self.spacing(SPACE["sm"])
        note = InfoBar(
            "neutral",
            "",
            "手动保存的尺寸（“记住当前窗口尺寸”快捷键）始终优先于站点预设和自动探测。",
        )
        self.add(note)
        self.render_rules()

    def render_rules(self) -> None:
        shown = filter_rules(
            ALL_RULES, self.rule_search.text(), str(self.kind_combo.currentData() or "all")
        )
        table = self.rules_table
        table.setRowCount(len(shown))
        for row, rule in enumerate(shown):
            widths = f"{rule.compact_width} · {rule.viewport_width} · {rule.saturation_width}"
            bar = table_item(
                "",
                tooltip=(
                    f"最窄 {rule.compact_width}，推荐 {rule.viewport_width}，"
                    f"饱和 {rule.saturation_width}"
                ),
            )
            bar.setData(
                Qt.ItemDataRole.UserRole,
                (rule.compact_width, rule.viewport_width, rule.saturation_width),
            )
            cells = [
                table_item(rule.site_id),
                table_item(KIND_LABELS.get(rule.kind, rule.kind.value)),
                table_item(widths),
                bar,
                table_item(height_policy_text(rule)),
            ]
            for col, item in enumerate(cells):
                table.setItem(row, col, item)
        table.setFixedHeight(table_height_for_rows(table, max(1, len(shown))))
        table.setVisible(bool(shown))
        self.rules_empty.setVisible(not shown)

    # ------------------------------------------------------------------ 响应式

    def set_tier(self, tier: str) -> None:
        if tier == self._tier:
            return
        self._tier = tier
        narrow = tier == TIER_NARROW
        cards = list(self.style_cards.values())
        reflow_grid(self._style_grid, cards, 1 if narrow else 3)
        for card in cards:
            card.set_horizontal(narrow)
        header = self.rules_table.horizontalHeader()
        self.rules_table.setColumnHidden(COL_RANGE, narrow)
        # 宽度条隐藏后让“站点”列接手剩余宽度，表格右侧不留一块空白
        header.setSectionResizeMode(
            COL_SITE,
            QHeaderView.ResizeMode.Stretch if narrow else QHeaderView.ResizeMode.ResizeToContents,
        )
        self.legend.setVisible(not narrow)


__all__ = ["KIND_LABELS", "STYLE_OPTIONS", "RulesPage", "filter_rules", "height_policy_text"]
