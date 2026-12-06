"""概览页：服务是否健康、快捷键是否可用、刚才做了什么。

信息层级（从上到下，越靠上越“要紧”）：

1. 状态 Hero 卡：品牌图标 + 一句话状态 + 状态徽章 + 暂停 / 恢复；下方一行键帽提示“怎么用”。
2. 异常信息条：有快捷键注册失败时才出现，带“去修改”直达通用页。
3. 三张 KPI 卡：已记住的应用 / 全局快捷键 / 最近一次探测（3 / 2 / 1 列随窗口宽度变化）。
4. 快捷键状态：只读列表，键帽 + 注册状态徽章。
5. 最近探测记录表。

页面只读 ``PanelBackend`` 的快照；按钮动作通过构造参数里的回调交还给窗口。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import Qt
from PySide6.QtGui import QBrush, QColor
from PySide6.QtWidgets import QGridLayout, QHBoxLayout, QLabel, QVBoxLayout, QWidget

from wm import settings as settings_mod
from wm.status import HotkeyStatus, ProbeRecord, RuntimeStatus
from wm.ui import panel_format as pf
from wm.ui.app_icon import render_app_icon
from wm.ui.pages.common import (
    TIER_NARROW,
    grid_columns,
    make_table,
    reflow_grid,
    table_height_for_rows,
    table_item,
)
from wm.ui.pages.visuals import IconLabel
from wm.ui.theme import Theme, flatten
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import SIZE, SPACE
from wm.ui.widgets import (
    Badge,
    Button,
    Card,
    Divider,
    EmptyState,
    IconButton,
    InfoBar,
    KeyCaps,
    Page,
    ProgressRing,
    ThemeAware,
    set_props,
    text_label,
)

# 运行状态 → (徽章文字, tone, Hero 标题)
STATE_RUNNING = ("运行中", "success", "正在后台运行")
STATE_PAUSED = ("已暂停", "caution", "已暂停，快捷键暂不响应")
STATE_PROBING = ("正在探测", "accent", "正在探测窗口尺寸…")

# 探测结果 → 结果列文字的语义色
_RESULT_TONES = {"ok": "success", "no_feasible": "caution", "failed": "critical"}

# 记录表最多同时显示的行数（再多就在表格内滚动，避免把页面拉得很长）
RECORDS_VISIBLE_ROWS = 6

RECORD_HEADERS = ["时间", "应用", "结果", "尺寸变化", "耗时", "步数"]
_COL_APP, _COL_RESULT, _COL_ELAPSED, _COL_STEPS = 1, 2, 4, 5


def runtime_state(status: RuntimeStatus) -> tuple[str, str, str]:
    """运行状态快照 → ``(徽章文字, tone, Hero 标题)``；暂停优先于探测中。"""
    if status.paused:
        return STATE_PAUSED
    if status.probing:
        return STATE_PROBING
    return STATE_RUNNING


class _KpiCard(Card):
    """KPI 卡：小图标 + 标题 / 大号数值 / 一行说明（可选右上角链接按钮）。"""

    def __init__(self, icon: str, title: str) -> None:
        super().__init__()
        self.body.setSpacing(SPACE["xs"])
        head = QHBoxLayout()
        head.setContentsMargins(0, 0, 0, 0)
        head.setSpacing(SPACE["sm"])
        head.addWidget(IconLabel(icon))
        head.addWidget(text_label(title, "caption"), 1)
        self.head = head
        # 标题行固定为一个控件高：带“查看”按钮和不带按钮的卡片，数值能在同一水平线上
        head_host = QWidget()
        head_host.setFixedHeight(SIZE["control_h"])
        head_host.setLayout(head)
        self.value = text_label(pf.EMPTY_TEXT, "title")
        self.caption = text_label("", "caption", wrap=True)
        self.body.addWidget(head_host)
        self.body.addWidget(self.value)
        self.body.addWidget(self.caption)
        self.body.addStretch(1)

    def add_link(self, button: QWidget) -> None:
        self.head.addWidget(button, 0, Qt.AlignmentFlag.AlignVCenter)


class OverviewPage(Page, ThemeAware):
    """概览页。"""

    def __init__(
        self,
        *,
        on_toggle_pause: Callable[[], None],
        on_navigate: Callable[[str], None],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__("概览", "运行状态、快捷键和最近的探测结果", parent)
        self._on_navigate = on_navigate
        self._tier = ""
        self._paused_icon: bool | None = None
        self._hotkeys_signature: object = None
        self._records: list[ProbeRecord] = []
        self._records_signature: object = None
        self.info_labels: dict[str, QLabel] = {}

        self._build_hero(on_toggle_pause)
        self._build_alert()
        self._build_kpis()
        self._build_hotkeys()
        self._build_records()
        self._watch_theme()

    # ------------------------------------------------------------------ 构建

    def _build_hero(self, on_toggle_pause: Callable[[], None]) -> None:
        hero = Card(padding=SPACE["xl"])
        hero.body.setSpacing(SPACE["lg"])
        top = QHBoxLayout()
        top.setSpacing(SPACE["lg"])

        self._app_icon = QLabel()
        self._app_icon.setFixedSize(SPACE["xxl"] + SPACE["lg"], SPACE["xxl"] + SPACE["lg"])
        top.addWidget(self._app_icon, 0, Qt.AlignmentFlag.AlignTop)

        texts = QVBoxLayout()
        texts.setSpacing(SPACE["xs"])
        self.hero_title = text_label(STATE_RUNNING[2], "subtitle", wrap=True)
        texts.addWidget(self.hero_title)
        meta = QHBoxLayout()
        meta.setSpacing(SPACE["sm"])
        self.light_label = Badge(STATE_RUNNING[0], STATE_RUNNING[1])
        meta.addWidget(self.light_label)
        self.probe_ring = ProgressRing(16)
        self.probe_ring.set_value(None)
        self.probe_ring.setVisible(False)
        meta.addWidget(self.probe_ring)
        meta.addSpacing(SPACE["xs"])
        meta.addWidget(text_label("已运行", "caption"))
        uptime = text_label(pf.EMPTY_TEXT, "caption")
        self.info_labels["uptime"] = uptime
        meta.addWidget(uptime)
        meta.addStretch(1)
        texts.addLayout(meta)
        top.addLayout(texts, 1)

        self.pause_btn = Button("暂停", icon="pause", on_click=on_toggle_pause)
        top.addWidget(self.pause_btn, 0, Qt.AlignmentFlag.AlignVCenter)
        hero.body.addLayout(top)
        hero.body.addWidget(Divider())

        # “怎么用”：一行键帽提示，比一段说明文字更快被看懂
        usage = QHBoxLayout()
        usage.setSpacing(SPACE["sm"])
        usage.addWidget(text_label("按", "secondary"))
        self._fit_caps = KeyCaps(settings_mod.DEFAULT_HOTKEYS["fit"])
        usage.addWidget(self._fit_caps)
        usage.addWidget(text_label("适配当前窗口", "secondary"))
        self._undo_hint = QWidget()
        undo_row = QHBoxLayout(self._undo_hint)
        undo_row.setContentsMargins(SPACE["md"], 0, 0, 0)
        undo_row.setSpacing(SPACE["sm"])
        self._undo_caps = KeyCaps(settings_mod.DEFAULT_HOTKEYS["undo"])
        undo_row.addWidget(self._undo_caps)
        undo_row.addWidget(text_label("撤销", "secondary"))
        usage.addWidget(self._undo_hint)
        usage.addStretch(1)
        hero.body.addLayout(usage)
        self.add(hero)

    def _build_alert(self) -> None:
        self.hotkey_alert = InfoBar("critical", "有快捷键注册失败")
        go = Button("去修改", on_click=lambda: self._on_navigate("general"))
        self.hotkey_alert.add_action(go)
        # 信息条连同它上方的间距一起显隐，隐藏时 Hero 与 KPI 之间不会多出一道空隙
        self._alert_host = QWidget()
        host = QVBoxLayout(self._alert_host)
        host.setContentsMargins(0, SPACE["sm"], 0, 0)
        host.addWidget(self.hotkey_alert)
        self._alert_host.setVisible(False)
        self.add(self._alert_host)

    def _build_kpis(self) -> None:
        self.kpi_profiles = _KpiCard("library", "已记住的应用")
        self.kpi_profiles.add_link(
            IconButton(
                "chevron_right", "打开配置库", on_click=lambda: self._on_navigate("profiles")
            )
        )
        self.info_labels["count"] = self.kpi_profiles.value
        self.kpi_hotkeys = _KpiCard("keyboard", "全局快捷键")
        self.kpi_recent = _KpiCard("clock", "最近一次探测")
        self._kpis = [self.kpi_profiles, self.kpi_hotkeys, self.kpi_recent]
        self._kpi_grid = QGridLayout()
        self._kpi_grid.setContentsMargins(0, 0, 0, 0)
        self._kpi_grid.setHorizontalSpacing(SPACE["sm"])
        self._kpi_grid.setVerticalSpacing(SPACE["sm"])
        reflow_grid(self._kpi_grid, self._kpis, 3)
        self.spacing(SPACE["sm"])
        self.add(self._kpi_grid)

    def _build_hotkeys(self) -> None:
        self.section("快捷键")
        self._hotkey_card = Card(padding=0)
        self._hotkey_card.body.setSpacing(0)
        self.hotkey_rows: dict[str, tuple[KeyCaps, Badge]] = {}
        self.add(self._hotkey_card)

    def _build_records(self) -> None:
        self.section("最近探测")
        card = Card(padding=SPACE["xs"])
        self.records_table = make_table(RECORD_HEADERS, stretch_column=_COL_APP)
        self.records_table.setSelectionMode(self.records_table.SelectionMode.NoSelection)
        self.records_table.setFixedHeight(table_height_for_rows(self.records_table, 1))
        self.records_empty = EmptyState(
            "clock",
            "还没有探测记录",
            "用快捷键适配任意窗口后，每一次探测的结果都会出现在这里。",
        )
        card.body.addWidget(self.records_table)
        card.body.addWidget(self.records_empty)
        self.add(card)

    # ------------------------------------------------------------------ 响应式

    def set_tier(self, tier: str) -> None:
        if tier == self._tier:
            return
        self._tier = tier
        reflow_grid(self._kpi_grid, self._kpis, grid_columns(tier))
        narrow = tier == TIER_NARROW
        # 窄窗口只留最关键的列；隐藏的信息仍在 tooltip / 其他页能看到
        self.records_table.setColumnHidden(_COL_STEPS, narrow)
        self.records_table.setColumnHidden(_COL_ELAPSED, narrow)
        self._undo_hint.setVisible(not narrow)

    # ------------------------------------------------------------------ 数据

    def update_status(self, status: RuntimeStatus) -> None:
        text, tone, title = runtime_state(status)
        self.light_label.setText(text)
        if self.light_label.property("tone") != tone:
            self.light_label.set_tone(tone)
        self.hero_title.setText(title)
        self.probe_ring.setVisible(status.probing and not status.paused)
        self.pause_btn.setText("恢复" if status.paused else "暂停")
        if self._paused_icon != status.paused:
            self._paused_icon = status.paused
            self._render_app_icon()
            self.pause_btn.set_icon("play" if status.paused else "pause")
        self.info_labels["uptime"].setText(pf.format_duration(status.uptime_s))
        self.info_labels["count"].setText(str(status.profile_count))

        signature = tuple(status.hotkeys)
        if signature != self._hotkeys_signature:
            self._hotkeys_signature = signature
            self._fill_hotkeys(status.hotkeys)

    def set_profile_stats(self, total: int, manual: int) -> None:
        if total == 0:
            self.kpi_profiles.caption.setText("适配过的窗口会按应用记住尺寸")
        elif manual:
            self.kpi_profiles.caption.setText(f"其中 {manual} 个是手动保存的")
        else:
            self.kpi_profiles.caption.setText("全部来自自动探测")

    def _fill_hotkeys(self, hotkeys: list[HotkeyStatus]) -> None:
        body = self._hotkey_card.body
        while body.count():
            item = body.takeAt(0)
            widget = item.widget() if item is not None else None
            if widget is not None:
                widget.hide()
                widget.deleteLater()
        self.hotkey_rows.clear()
        failed: list[str] = []
        by_action = {hk.action: hk for hk in hotkeys}
        for i, hk in enumerate(hotkeys):
            if i:
                body.addWidget(Divider())
            label = settings_mod.HOTKEY_LABELS.get(hk.action, hk.action)
            row = QWidget()
            line = QHBoxLayout(row)
            line.setContentsMargins(SPACE["lg"], SPACE["md"], SPACE["lg"], SPACE["md"])
            line.setSpacing(SPACE["md"])
            title = text_label(label, wrap=True)
            line.addWidget(title, 1)
            caps = KeyCaps(hk.combo)
            line.addWidget(caps)
            badge = Badge("已注册", "success") if hk.registered else Badge("注册失败", "critical")
            badge.setMinimumWidth(SPACE["xxl"] * 2 + SPACE["lg"])
            line.addWidget(badge)
            body.addWidget(row)
            self.hotkey_rows[hk.action] = (caps, badge)
            if not hk.registered:
                failed.append(f"{label}（{hk.combo}）")
        if "fit" in by_action:
            self._fit_caps.set_combo(by_action["fit"].combo)
        if "undo" in by_action:
            self._undo_caps.set_combo(by_action["undo"].combo)

        total = len(hotkeys)
        ok = total - len(failed)
        self.kpi_hotkeys.value.setText(f"{ok} / {total}")
        self.kpi_hotkeys.caption.setText(
            f"{len(failed)} 个注册失败，可能被其他程序占用" if failed else "全部注册成功"
        )
        set_props(self.kpi_hotkeys.caption, role="error" if failed else "caption")
        self._alert_host.setVisible(bool(failed))
        if failed:
            self.hotkey_alert.set_text(
                "有快捷键注册失败",
                "、".join(failed) + " 可能已被其他程序占用，换一个组合即可。",
            )

    def update_records(self, records: list[ProbeRecord]) -> None:
        signature = tuple(records)
        if signature == self._records_signature:
            return
        self._records_signature = signature
        self._records = list(records)
        self._render_records()

    def _render_records(self) -> None:
        records = self._records
        theme = self._theme_now()
        table = self.records_table
        table.setRowCount(len(records))
        for row, rec in enumerate(records):
            result = table_item(pf.format_status(rec.status))
            tone = _RESULT_TONES.get(rec.status)
            if tone is not None:
                color = {
                    "success": theme.p.success,
                    "caution": theme.p.caution,
                    "critical": theme.p.critical,
                }[tone]
                result.setForeground(QBrush(QColor(flatten(color, theme.p.window))))
            cells = [
                table_item(pf.format_timestamp(rec.timestamp)),
                table_item(rec.app_name),
                result,
                table_item(pf.format_size_change(rec.original_size, rec.best_size)),
                table_item(pf.format_elapsed(rec.elapsed_s)),
                table_item(pf.format_steps(rec.steps)),
            ]
            for col, item in enumerate(cells):
                table.setItem(row, col, item)
        table.setFixedHeight(
            table_height_for_rows(table, max(1, min(len(records), RECORDS_VISIBLE_ROWS)))
        )
        table.setVisible(bool(records))
        self.records_empty.setVisible(not records)

        if records:
            latest = records[0]
            self.kpi_recent.value.setText(pf.format_status(latest.status))
            change = pf.format_size_change(latest.original_size, latest.best_size)
            self.kpi_recent.caption.setText(f"{latest.app_name} · {change}")
        else:
            self.kpi_recent.value.setText(pf.EMPTY_TEXT)
            self.kpi_recent.caption.setText("还没有探测过任何窗口")

    # ------------------------------------------------------------------ 主题

    def _theme_now(self) -> Theme:
        return theme_manager().theme

    def _render_app_icon(self) -> None:
        size = self._app_icon.width()
        dpr = self.devicePixelRatioF()
        pm = render_app_icon(round(size * dpr), paused=bool(self._paused_icon))
        pm.setDevicePixelRatio(dpr)
        self._app_icon.setPixmap(pm)

    def on_theme_changed(self, theme: Theme) -> None:
        del theme
        self._render_app_icon()
        if self._records:
            self._render_records()  # 结果列的语义色随主题变化


__all__ = ["OverviewPage", "runtime_state"]
