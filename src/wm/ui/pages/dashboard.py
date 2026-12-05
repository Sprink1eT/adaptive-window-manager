"""页面 1：概览与状态（Dashboard）。

四态设计：

- **正常态**：状态文案 + KPI 三卡 + 热键键帽表 + 最近探测记录，1 秒静默刷新；
- **空态**：没有探测记录时，记录区显示居中引导（带当前“适配”键帽）；
- **探测中态**：Hero 换成“正在探测”，并叠加一条细长 indeterminate 进度条；
- **异常态**：任一热键未注册时显示红色警告条；后端刷新异常由壳层捕获并保留上次快照。

页面只读 ``PanelBackend``，所有按钮回调都通过构造参数交回壳层，页面本身不持有窗口状态。
"""

from __future__ import annotations

import logging
from collections.abc import Callable

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QGridLayout, QHBoxLayout, QHeaderView, QVBoxLayout, QWidget

from wm import settings as settings_mod
from wm.prober import area_reduction_pct
from wm.status import HotkeyStatus, PanelBackend, ProbeRecord, RuntimeStatus
from wm.types import Rect
from wm.ui import panel_format as pf
from wm.ui.pages.base import PageBase
from wm.ui.tables import make_table, read_only_table, table_item
from wm.ui.tokens import (
    SPACE_MD,
    SPACE_SM,
    TYPE_CAPTION,
    active_palette,
    make_font,
    resolve_color,
    to_qss,
)
from wm.ui.widgets import (
    Banner,
    Card,
    EmptyState,
    IndeterminateBar,
    KeycapRow,
    PathLabel,
    StatusPill,
    label,
    make_button,
)

logger = logging.getLogger(__name__)

# 探测结果 → 胶囊语义色（“已适配”用成功色，出错用危险色，其余保持中性）
_STATUS_TONES: dict[str, str] = {
    "ok": "success",
    "cancelled": "neutral",
    "no_feasible": "warning",
    "minimized": "info",
    "failed": "danger",
}


class DashboardPage(PageBase):
    """概览与状态页。"""

    def __init__(
        self,
        backend: PanelBackend,
        *,
        on_open_page: Callable[[str], None],
        on_message: Callable[[str], None],
        on_refresh: Callable[[], None],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(
            "概览与状态",
            "服务是否健康、热键是否冲突、刚才做了什么",
            parent,
        )
        self._backend = backend
        self._on_open_page = on_open_page
        self._on_message = on_message
        self._on_refresh = on_refresh
        self._paused = False
        self._last_status: RuntimeStatus | None = None
        self._status_signature: object = None
        self._records_signature: object = None
        # 表格里的尺寸 / 耗时 / 时间统一等宽，数字纵向对齐才好扫视
        self._mono = make_font(TYPE_CAPTION, mono=True)

        self._build_hero()
        self._build_banner()
        self._build_kpis()
        self._build_hotkeys()
        self._build_records()
        self._build_diagnostics()

    # ------------------------------------------------------------------ 构建

    def _build_hero(self) -> None:
        card = Card()
        row = QHBoxLayout()
        row.setSpacing(SPACE_MD)

        left = QVBoxLayout()
        left.setSpacing(SPACE_SM // 2)
        # 状态文案里的“●”就是大号状态圆点，颜色随状态切换（运行中 / 探测中 / 已暂停）
        self._light_label = label("● 运行中", "hero_status")
        meta = QHBoxLayout()
        meta.setSpacing(SPACE_SM)
        meta.addWidget(label("已运行", "caption"))
        self._uptime_label = label(pf.EMPTY_TEXT, "mono")
        meta.addWidget(self._uptime_label)
        self._autostart_pill = StatusPill("开机自启未开启", "neutral")
        meta.addWidget(self._autostart_pill)
        meta.addStretch(1)
        left.addWidget(self._light_label)
        left.addLayout(meta)

        self._pause_btn = make_button("暂停", "secondary")
        self._pause_btn.clicked.connect(self._on_toggle_pause)

        row.addLayout(left, 1)
        row.addWidget(self._pause_btn, 0, Qt.AlignmentFlag.AlignVCenter)
        card.add_layout(row)

        self._probe_bar = IndeterminateBar()
        self._probe_bar.setVisible(False)
        card.add(self._probe_bar)
        self.body().addWidget(card)

    def _build_banner(self) -> None:
        self._banner = Banner(
            "部分快捷键注册失败，可能被其他程序占用，请前往「通用与快捷键」修改",
            "danger",
        )
        goto = make_button("前往设置", "ghost")
        goto.clicked.connect(lambda: self._on_open_page("settings"))
        self._banner.add_action(goto)
        self._banner.setVisible(False)
        self.body().addWidget(self._banner)

    def _build_kpis(self) -> None:
        row = QHBoxLayout()
        row.setSpacing(SPACE_MD)

        count_card, self._count_value, count_extra = self._make_kpi("已记住配置")
        self._count_caption = label("按应用缓存的窗口尺寸", "caption")
        # 辅助说明必须允许换行：否则在 820×540 最小尺寸下会把 KPI 行撑出页面宽度
        self._count_caption.setWordWrap(True)
        count_extra.addWidget(self._count_caption)
        view_all = make_button("查看全部", "ghost")
        view_all.clicked.connect(lambda: self._on_open_page("profiles"))
        count_card.add_header_widget(view_all)

        hotkey_card, self._hotkey_value, hotkey_extra = self._make_kpi("全局热键")
        self._hotkey_pill = StatusPill("全部已注册", "success")
        hotkey_extra.addWidget(self._hotkey_pill)

        recent_card, self._recent_value, recent_extra = self._make_kpi("最近探测")
        self._recent_caption = label("暂无成功记录", "caption")
        self._recent_caption.setWordWrap(True)
        recent_extra.addWidget(self._recent_caption)

        row.addWidget(count_card, 1)
        row.addWidget(hotkey_card, 1)
        row.addWidget(recent_card, 1)
        self.body().addLayout(row)

    def _make_kpi(self, title: str) -> tuple[Card, QWidget, QHBoxLayout]:
        """KPI 卡：大号数值 + 一行辅助说明（说明行可放胶囊或文字）。"""
        card = Card(title)
        value = label(pf.EMPTY_TEXT, "kpi_value")
        extra = QHBoxLayout()
        extra.setContentsMargins(0, 0, 0, 0)
        extra.setSpacing(SPACE_SM)
        card.add(value)
        card.add_layout(extra)
        return card, value, extra

    def _build_hotkeys(self) -> None:
        card = Card("快捷键状态", "全局热键注册情况")
        self._hotkey_status_table = make_table(["动作", "组合键", "状态"])
        read_only_table(self._hotkey_status_table)
        header = self._hotkey_status_table.horizontalHeader()
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(2, QHeaderView.ResizeMode.ResizeToContents)
        card.add(self._hotkey_status_table)
        self.body().addWidget(card)

    def _build_records(self) -> None:
        card = Card("最近探测记录", "最新在前")
        self._records_table = make_table(["时间", "应用", "结果", "尺寸变化", "耗时", "步数"])
        read_only_table(self._records_table)
        header = self._records_table.horizontalHeader()
        header.setSectionResizeMode(QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(3, QHeaderView.ResizeMode.Stretch)
        self._records_table.setMinimumHeight(140)
        self._records_empty = EmptyState(
            "还没有探测记录",
            "按快捷键适配任意窗口后，探测记录会显示在这里",
            icon="records",
            keycaps="Ctrl+Alt+F",
        )
        self._records_empty.setVisible(False)
        card.add(self._records_table)
        card.add(self._records_empty)
        self.body().addWidget(card, 1)

    def _build_diagnostics(self) -> None:
        card = Card("诊断与快捷入口")
        grid = QGridLayout()
        grid.setHorizontalSpacing(SPACE_MD)
        grid.setVerticalSpacing(SPACE_SM)
        self._db_path = PathLabel("")
        self._log_path = PathLabel("")
        grid.addWidget(label("数据库", "caption"), 0, 0)
        grid.addWidget(self._db_path, 0, 1)
        grid.addWidget(label("日志", "caption"), 1, 0)
        grid.addWidget(self._log_path, 1, 1)
        grid.setColumnStretch(1, 1)
        card.add_layout(grid)

        buttons = QHBoxLayout()
        buttons.setSpacing(SPACE_SM)
        buttons.addStretch(1)
        self._open_log_btn = make_button("打开日志", "secondary")
        self._open_log_btn.clicked.connect(lambda: self._safe_call(self._backend.open_log))
        self._open_dir_btn = make_button("打开数据目录", "secondary")
        self._open_dir_btn.clicked.connect(lambda: self._safe_call(self._backend.open_data_dir))
        buttons.addWidget(self._open_log_btn)
        buttons.addWidget(self._open_dir_btn)
        card.add_layout(buttons)
        self.body().addWidget(card)

    # ------------------------------------------------------------------ 数据刷新

    def update_status(self, status: RuntimeStatus) -> None:
        """刷新 Hero / KPI / 热键表；热键表内容没变就不重建（避免每秒闪烁）。"""
        self._last_status = status
        self._paused = status.paused
        palette = active_palette()
        if status.paused:
            text, tone = "● 已暂停", "warning"
        elif status.probing:
            text, tone = "● 正在探测", "accent"
        else:
            text, tone = "● 运行中", "success"
        self._light_label.setText(text)
        self._light_label.setStyleSheet(f"color: {to_qss(resolve_color(palette, tone))};")
        self._pause_btn.setText("恢复" if status.paused else "暂停")

        # 探测中态：叠加一条细长进度条（隐藏时必须停掉定时器）
        self._probe_bar.setVisible(status.probing)
        if status.probing:
            self._probe_bar.start()
        else:
            self._probe_bar.stop()

        self._uptime_label.setText(pf.format_duration(status.uptime_s))
        self._count_value.setText(f"{status.profile_count} 个")
        self._autostart_pill.setText(
            "开机自启已开启" if status.autostart_enabled else "开机自启未开启"
        )
        self._autostart_pill.set_tone("success" if status.autostart_enabled else "neutral")

        total = len(status.hotkeys)
        registered = sum(1 for hk in status.hotkeys if hk.registered)
        conflicts = registered != total
        self._hotkey_value.setText(f"{registered}/{total} 正常")
        self._hotkey_pill.setText("存在冲突" if conflicts else "全部已注册")
        self._hotkey_pill.set_tone("danger" if conflicts else "success")
        self._banner.setVisible(conflicts)

        signature = tuple(status.hotkeys)
        if signature != self._status_signature:
            self._status_signature = signature
            self._fill_hotkey_status(status.hotkeys)

    def _fill_hotkey_status(self, hotkeys: list[HotkeyStatus]) -> None:
        table = self._hotkey_status_table
        table.setRowCount(len(hotkeys))
        for row, hk in enumerate(hotkeys):
            state = "✓ 已注册" if hk.registered else "✗ 注册失败，可能被其他程序占用"
            table.setItem(row, 0, table_item(settings_mod.HOTKEY_LABELS.get(hk.action, hk.action)))
            table.setItem(row, 1, table_item(hk.combo))
            table.setItem(row, 2, table_item(state))
            # 单元格文字保留给测试与读屏，视觉上用键帽 / 胶囊覆盖
            table.setCellWidget(row, 1, KeycapRow(hk.combo))
            table.setCellWidget(row, 2, StatusPill(state, "success" if hk.registered else "danger"))
        table.setFixedHeight(34 + 34 * max(1, len(hotkeys)) + 2)

    def update_records(self, records: list[ProbeRecord]) -> None:
        """刷新最近探测记录；内容没变就不重建。"""
        signature = tuple(records)
        if signature == self._records_signature:
            return
        self._records_signature = signature
        table = self._records_table
        table.setRowCount(len(records))
        for row, rec in enumerate(records):
            status_text = pf.format_status(rec.status)
            table.setItem(row, 0, table_item(pf.format_timestamp(rec.timestamp), font=self._mono))
            table.setItem(row, 1, table_item(rec.app_name))
            table.setItem(row, 2, table_item(status_text))
            table.setItem(
                row,
                3,
                table_item(
                    pf.format_size_change(rec.original_size, rec.best_size),
                    font=self._mono,
                ),
            )
            table.setItem(row, 4, table_item(pf.format_elapsed(rec.elapsed_s), font=self._mono))
            table.setItem(row, 5, table_item(pf.format_steps(rec.steps), font=self._mono))
            table.setCellWidget(
                row, 2, StatusPill(status_text, _STATUS_TONES.get(rec.status, "neutral"))
            )

        empty = not records
        table.setVisible(not empty)
        self._records_empty.setVisible(empty)
        self._update_recent_kpi(records)

    def _update_recent_kpi(self, records: list[ProbeRecord]) -> None:
        """“最近探测”KPI：取最近一条成功记录，展示耗时与面积缩减。"""
        last = next(
            (r for r in records if r.status == "ok" and r.original_size and r.best_size),
            None,
        )
        if last is None or last.original_size is None or last.best_size is None:
            self._recent_value.setText(pf.EMPTY_TEXT)
            self._recent_caption.setText("暂无成功记录")
            return
        self._recent_value.setText(pf.format_elapsed(last.elapsed_s))
        original = Rect(0, 0, last.original_size[0], last.original_size[1])
        best = Rect(0, 0, last.best_size[0], last.best_size[1])
        pct = round(area_reduction_pct(original, best))
        if pct > 0:
            change = f"面积缩减 {pct}%"
        elif pct < 0:
            change = f"面积增加 {-pct}%"
        else:
            change = "面积不变"
        self._recent_caption.setText(f"{last.app_name} · {change}")

    def set_fit_hotkey(self, combo: str) -> None:
        """空态引导里的键帽跟随当前“适配”快捷键。"""
        self._records_empty.set_keycaps(combo)

    def refresh_theme(self) -> None:
        """换主题后重画依赖内联颜色的部分（Hero 状态色）。"""
        if self._last_status is not None:
            self.update_status(self._last_status)

    # ------------------------------------------------------------------ 交互

    def _on_toggle_pause(self) -> None:
        self._safe_call(lambda: self._backend.set_paused(not self._paused))
        self._on_refresh()

    def _safe_call(self, func: Callable[[], None]) -> None:
        try:
            func()
        except Exception:  # noqa: BLE001 - 后端异常不能弹窗打断用户
            logger.exception("调用后端失败")
            self._on_message("操作失败，详情见日志")

    # ------------------------------------------------------------------ 兼容旧属性名

    @property
    def light_label(self) -> QWidget:
        return self._light_label

    @property
    def pause_button(self) -> QWidget:
        return self._pause_btn

    @property
    def hotkey_status_table(self) -> QWidget:
        return self._hotkey_status_table

    @property
    def records_table(self) -> QWidget:
        return self._records_table

    @property
    def info_labels(self) -> dict[str, QWidget]:
        """旧面板的“基本信息”四行（数量 / 时长 / 数据库 / 日志），测试与脚本仍在引用。"""
        return {
            "count": self._count_value,
            "uptime": self._uptime_label,
            "db": self._db_path,
            "log": self._log_path,
        }

    @property
    def open_log_button(self) -> QWidget:
        return self._open_log_btn

    @property
    def open_data_dir_button(self) -> QWidget:
        return self._open_dir_btn
