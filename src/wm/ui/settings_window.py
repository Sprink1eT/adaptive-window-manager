"""设置面板：常驻托盘程序的主界面（运行状态 / 已记住的尺寸 / 快捷键 / 选项）。

设计要点：

- 面板只依赖 ``wm.status.PanelBackend`` 协议，不直接碰 winapi / store，
  所以 Linux offscreen 下用假 backend 就能完整测试。
- 关闭按钮只“隐藏”：托盘程序要常驻，销毁窗口后再打开还得重建，状态也丢了。
- 刷新用 1 秒 ``QTimer``，且只在窗口可见时运行；表格内容没变化就不重建，
  避免每秒闪烁、也避免丢掉用户当前的选中行。
- 快捷键页和选项页的修改在点“应用”前只存在于控件里，切换标签不会丢。
"""

from __future__ import annotations

import logging
from collections.abc import Callable
from typing import Any

from PySide6.QtCore import Qt, QTimer
from PySide6.QtGui import QCloseEvent, QHideEvent, QShowEvent
from PySide6.QtWidgets import (
    QAbstractItemView,
    QCheckBox,
    QComboBox,
    QDoubleSpinBox,
    QGridLayout,
    QGroupBox,
    QHBoxLayout,
    QHeaderView,
    QKeySequenceEdit,
    QLabel,
    QLineEdit,
    QMessageBox,
    QPushButton,
    QSpinBox,
    QTableWidget,
    QTableWidgetItem,
    QTabWidget,
    QVBoxLayout,
    QWidget,
)

from wm import settings as settings_mod
from wm.hotkey import MOD_ALT, MOD_CONTROL, MOD_WIN, parse_hotkey
from wm.settings import Settings
from wm.status import HotkeyStatus, PanelBackend, ProbeRecord, RuntimeStatus
from wm.types import Profile
from wm.ui import panel_format as pf
from wm.ui.theme import DEFAULT_ACCENT, is_dark_mode, read_accent_color

logger = logging.getLogger(__name__)

WINDOW_TITLE = "自适应窗口管理器 · 设置"
REFRESH_INTERVAL_MS = 1000
STATUS_CLEAR_MS = 6000

MSG_NO_WINDOW = "该应用当前没有打开的窗口"
MSG_SAVED = "已保存"
MSG_REPROBE_STARTED = "已开始重新探测"
MSG_DEFAULTS_LOADED = "已恢复默认值，点击“应用”后生效"
MSG_FIX_HOTKEYS = "快捷键有问题，请先在“快捷键”页修正"
MSG_EMPTY_ALL = "还没有记住任何应用的尺寸。\n用快捷键适配一个窗口后，结果会出现在这里。"
MSG_EMPTY_FILTERED = "没有匹配的结果，换个关键词试试。"

_SORT_ROLE = Qt.ItemDataRole.UserRole + 1
_INDEX_ROLE = Qt.ItemDataRole.UserRole


class _SortItem(QTableWidgetItem):
    """按 ``_SORT_ROLE`` 里的数值排序的表格项（默认按文字排序会把 "900" 排在 "1200" 后面）。"""

    def __lt__(self, other: QTableWidgetItem) -> bool:
        mine = self.data(_SORT_ROLE)
        theirs = other.data(_SORT_ROLE)
        if mine is not None and theirs is not None:
            try:
                return bool(mine < theirs)
            except TypeError:
                pass
        return super().__lt__(other)


def _make_table(headers: list[str]) -> QTableWidget:
    """统一风格的只读表格。"""
    table = QTableWidget(0, len(headers))
    table.setHorizontalHeaderLabels(headers)
    table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
    table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
    table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
    table.setAlternatingRowColors(True)
    table.setShowGrid(False)
    table.verticalHeader().setVisible(False)
    table.horizontalHeader().setHighlightSections(False)
    return table


def _item(text: str, sort_key: Any = None, tooltip: str = "") -> QTableWidgetItem:
    item = _SortItem(text)
    if sort_key is not None:
        item.setData(_SORT_ROLE, sort_key)
    if tooltip:
        item.setToolTip(tooltip)
    return item


def build_stylesheet(dark: bool, accent: str) -> str:
    """按亮 / 暗主题生成样式表。

    为什么自己写而不是完全依赖系统：Qt 在 Windows 上对暗色主题的支持并不完整
    （标签页、表格常常仍是亮色），显式指定颜色才能保证和 toast 卡片风格一致。
    """
    if dark:
        bg, panel, text, sub = "#202020", "#2B2B2B", "#FFFFFF", "#B8B8B8"
        border, button, hover, alt = "#454545", "#3A3A3A", "#4A4A4A", "#262626"
    else:
        bg, panel, text, sub = "#F3F3F3", "#FFFFFF", "#1A1A1A", "#5C5C5C"
        border, button, hover, alt = "#D6D6D6", "#FFFFFF", "#EDEDED", "#F7F7F7"
    return f"""
    QWidget#SettingsWindow {{ background: {bg}; color: {text}; }}
    QWidget#SettingsWindow QLabel {{ color: {text}; }}
    QWidget#SettingsWindow QLabel[role="secondary"] {{ color: {sub}; }}
    QTabWidget::pane {{ border: 1px solid {border}; background: {bg}; top: -1px; }}
    QTabBar::tab {{ padding: 8px 18px; color: {sub}; background: transparent; }}
    QTabBar::tab:selected {{ color: {text}; border-bottom: 2px solid {accent}; }}
    QGroupBox {{ border: 1px solid {border}; border-radius: 6px; margin-top: 12px;
        padding: 10px; color: {text}; background: {panel}; }}
    QGroupBox::title {{ subcontrol-origin: margin; left: 10px; padding: 0 4px; color: {sub}; }}
    QTableWidget {{ background: {panel}; alternate-background-color: {alt}; color: {text};
        border: 1px solid {border}; selection-background-color: {accent};
        selection-color: #FFFFFF; }}
    QHeaderView::section {{ background: {bg}; color: {sub}; border: none; padding: 5px; }}
    QPushButton {{ background: {button}; color: {text}; border: 1px solid {border};
        border-radius: 4px; padding: 5px 14px; }}
    QPushButton:hover {{ background: {hover}; }}
    QPushButton:disabled {{ color: {sub}; }}
    QPushButton[primary="true"] {{ background: {accent}; color: #FFFFFF; border: none; }}
    QPushButton[primary="true"]:hover {{ background: {accent}; }}
    QLineEdit, QComboBox, QKeySequenceEdit {{
        background: {panel}; color: {text}; border: 1px solid {border};
        border-radius: 4px; padding: 3px 6px; }}
    QSpinBox, QDoubleSpinBox {{ background: {panel}; color: {text}; }}
    QCheckBox {{ color: {text}; }}
    QWidget#SettingsWindow QLabel[role="error"] {{ color: #E5484D; }}
    """


class SettingsWindow(QWidget):
    """设置面板顶层窗口。"""

    def __init__(self, backend: PanelBackend) -> None:
        super().__init__()
        self._backend = backend
        self._paused = False
        self._profiles: list[Profile] = []
        self._status_signature: object = None
        self._records_signature: object = None
        # 开机自启的“最后一次已知状态”，失败回滚时用它还原勾选
        self._autostart_state = False

        self.setObjectName("SettingsWindow")
        self.setWindowTitle(WINDOW_TITLE)
        self.resize(860, 600)

        self._tabs = QTabWidget()
        self._tabs.addTab(self._build_status_tab(), "运行状态")
        self._tabs.addTab(self._build_profiles_tab(), "已记住的尺寸")
        self._tabs.addTab(self._build_hotkeys_tab(), "快捷键")
        self._tabs.addTab(self._build_options_tab(), "选项")

        self._status_bar = QLabel("")
        self._status_bar.setProperty("role", "secondary")
        self._defaults_btn = QPushButton("恢复默认设置")
        self._apply_btn = QPushButton("应用")
        self._apply_btn.setProperty("primary", True)
        bottom = QHBoxLayout()
        bottom.addWidget(self._status_bar, 1)
        bottom.addWidget(self._defaults_btn)
        bottom.addWidget(self._apply_btn)

        layout = QVBoxLayout(self)
        layout.addWidget(self._tabs, 1)
        layout.addLayout(bottom)

        self._defaults_btn.clicked.connect(self._on_restore_defaults)
        self._apply_btn.clicked.connect(self._on_apply)

        self._status_clear_timer = QTimer(self)
        self._status_clear_timer.setSingleShot(True)
        self._status_clear_timer.timeout.connect(lambda: self._status_bar.setText(""))

        # 只在可见时运行，隐藏到托盘后不占 CPU
        self._timer = QTimer(self)
        self._timer.setInterval(REFRESH_INTERVAL_MS)
        self._timer.timeout.connect(self.refresh_status)

        self._load_settings_into_widgets(self._backend.get_settings())
        self._apply_theme()
        self.refresh_status()
        self.refresh_profiles()
        # 开机自启只在启动时从后端读一次；之后以用户操作为准，避免定时刷新冲掉勾选
        self._autostart_state = self._backend.runtime_status().autostart_enabled
        self._set_autostart_checked(self._autostart_state)

    # ------------------------------------------------------------------ 公共 API

    def show_and_raise(self) -> None:
        """显示、取消最小化并置前（托盘“打开设置”调用）。"""
        self._apply_theme()
        self.refresh_profiles()
        if self.isMinimized():
            self.setWindowState(self.windowState() & ~Qt.WindowState.WindowMinimized)
        self.show()
        self.raise_()
        self.activateWindow()
        self.refresh_status()

    def refresh_status(self) -> None:
        """刷新“运行状态”页；内容没变就不重建表格。"""
        try:
            status = self._backend.runtime_status()
            records = self._backend.recent_records()
        except Exception:  # 刷新失败不能让定时器弹异常框
            logger.exception("刷新运行状态失败")
            return
        self._update_status(status)
        self._update_records(records)

    def refresh_profiles(self) -> None:
        """重新读取已记住的尺寸并按搜索框过滤显示。"""
        try:
            self._profiles = list(self._backend.list_profiles())
        except Exception:
            logger.exception("读取已记住的尺寸失败")
            self._profiles = []
        self._render_profiles()

    def show_message(self, text: str) -> None:
        """在底部状态栏显示一条几秒后自动消失的提示。"""
        self._status_bar.setText(text)
        self._status_clear_timer.start(STATUS_CLEAR_MS)

    def collect_settings(self) -> Settings:
        """把快捷键页 + 选项页的控件内容收集成 ``Settings``。"""
        hotkeys = {
            name: pf.sequence_to_combo(edit.keySequence())
            for name, edit in self._hotkey_edits.items()
        }
        return Settings(
            hotkeys=hotkeys,
            height_style=str(self._style_combo.currentData()),
            custom_ratio=round(self._ratio_spin.value(), 2),
            toast_timeout_s=self._timeout_spin.value(),
            show_progress_overlay=self._overlay_check.isChecked(),
        )

    def validate_hotkeys(self) -> bool:
        """校验快捷键页：合法、带修饰键、互不重复；错误显示在对应行下方。"""
        seen: dict[tuple[int, int], str] = {}
        ok = True
        for name, edit in self._hotkey_edits.items():
            combo = pf.sequence_to_combo(edit.keySequence())
            error = ""
            if not combo:
                error = "请设置一个快捷键"
            else:
                try:
                    parsed = parse_hotkey(combo)
                except ValueError as exc:
                    error = f"不能使用这个组合：{exc}"
                else:
                    if not parsed[0] & (MOD_CONTROL | MOD_ALT | MOD_WIN):
                        error = (
                            "必须包含 Ctrl、Alt 或 Win 之一（只用 Shift 会让该字母无法正常输入）"
                        )
                    elif parsed in seen:
                        other = settings_mod.HOTKEY_LABELS.get(seen[parsed], seen[parsed])
                        error = f"与“{other}”重复，请换一个组合"
                    else:
                        seen[parsed] = name
            self._hotkey_errors[name].setText(error)
            self._hotkey_errors[name].setVisible(bool(error))
            ok = ok and not error
        return ok

    # ------------------------------------------------------------------ 窗口事件

    def closeEvent(self, event: QCloseEvent) -> None:  # noqa: N802
        """关闭 = 隐藏：托盘程序要常驻。"""
        event.ignore()
        self.hide()

    def showEvent(self, event: QShowEvent) -> None:  # noqa: N802
        super().showEvent(event)
        self._timer.start()

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802
        super().hideEvent(event)
        self._timer.stop()

    # ------------------------------------------------------------------ 主题

    def _apply_theme(self) -> None:
        try:
            dark = is_dark_mode()
            accent = read_accent_color()
        except Exception:
            dark, accent = False, DEFAULT_ACCENT
        self._accent = accent
        self.setStyleSheet(build_stylesheet(dark, accent))

    # ------------------------------------------------------------------ 运行状态页

    def _build_status_tab(self) -> QWidget:
        page = QWidget()
        self._light_label = QLabel("● 正在探测")
        font = self._light_label.font()
        font.setPointSize(20)
        font.setBold(True)
        self._light_label.setFont(font)
        self._pause_btn = QPushButton("暂停")
        self._pause_btn.clicked.connect(self._on_toggle_pause)
        head = QHBoxLayout()
        head.addWidget(self._light_label)
        head.addStretch(1)
        head.addWidget(self._pause_btn)

        self._hotkey_status_table = _make_table(["动作", "组合键", "状态"])
        self._hotkey_status_table.setSelectionMode(QAbstractItemView.SelectionMode.NoSelection)
        self._hotkey_status_table.horizontalHeader().setSectionResizeMode(
            QHeaderView.ResizeMode.Stretch
        )
        self._hotkey_status_table.setMaximumHeight(34 + 30 * len(settings_mod.HOTKEY_LABELS))
        hk_box = QGroupBox("快捷键")
        QVBoxLayout(hk_box).addWidget(self._hotkey_status_table)

        self._info_labels: dict[str, QLabel] = {}
        info_box = QGroupBox("基本信息")
        grid = QGridLayout(info_box)
        for row, (key, title) in enumerate(
            [
                ("count", "已记住应用数"),
                ("uptime", "已运行时长"),
                ("db", "数据库路径"),
                ("log", "日志路径"),
            ]
        ):
            caption = QLabel(title)
            caption.setProperty("role", "secondary")
            value = QLabel("")
            value.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
            grid.addWidget(caption, row, 0)
            grid.addWidget(value, row, 1)
            self._info_labels[key] = value
        grid.setColumnStretch(1, 1)

        self._records_table = _make_table(["时间", "应用", "结果", "尺寸变化", "耗时", "步数"])
        self._records_table.setSelectionMode(QAbstractItemView.SelectionMode.NoSelection)
        header = self._records_table.horizontalHeader()
        header.setSectionResizeMode(QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(3, QHeaderView.ResizeMode.Stretch)
        self._records_table.setMinimumHeight(140)
        rec_box = QGroupBox("最近探测记录")
        QVBoxLayout(rec_box).addWidget(self._records_table)

        open_log = QPushButton("打开日志")
        open_log.clicked.connect(lambda: self._safe_call(self._backend.open_log))
        open_dir = QPushButton("打开数据目录")
        open_dir.clicked.connect(lambda: self._safe_call(self._backend.open_data_dir))
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        buttons.addWidget(open_log)
        buttons.addWidget(open_dir)

        layout = QVBoxLayout(page)
        layout.addLayout(head)
        layout.addWidget(hk_box)
        layout.addWidget(info_box)
        layout.addWidget(rec_box, 1)
        layout.addLayout(buttons)
        return page

    def _safe_call(self, func: Callable[[], None]) -> None:
        try:
            func()
        except Exception:
            logger.exception("调用失败")
            self.show_message("操作失败，详情见日志")

    def _update_status(self, status: RuntimeStatus) -> None:
        self._paused = status.paused
        if status.paused:
            text, color = "● 已暂停", "#D18B00"
        elif status.probing:
            text, color = "● 正在探测", self._accent
        else:
            text, color = "● 运行中", "#2E9B4F"
        self._light_label.setText(text)
        self._light_label.setStyleSheet(f"color: {color};")
        self._pause_btn.setText("恢复" if status.paused else "暂停")

        self._info_labels["count"].setText(f"{status.profile_count} 个")
        self._info_labels["uptime"].setText(pf.format_duration(status.uptime_s))
        self._info_labels["db"].setText(status.db_path)
        self._info_labels["log"].setText(status.log_path)

        signature = tuple(status.hotkeys)
        if signature != self._status_signature:
            self._status_signature = signature
            self._fill_hotkey_status(status.hotkeys)

    def _fill_hotkey_status(self, hotkeys: list[HotkeyStatus]) -> None:
        table = self._hotkey_status_table
        table.setRowCount(len(hotkeys))
        for row, hk in enumerate(hotkeys):
            table.setItem(row, 0, _item(settings_mod.HOTKEY_LABELS.get(hk.action, hk.action)))
            table.setItem(row, 1, _item(hk.combo))
            if hk.registered:
                state = _item("✓ 已注册")
            else:
                state = _item("✗ 注册失败，可能被其他程序占用")
                state.setForeground(Qt.GlobalColor.red)
            table.setItem(row, 2, state)

    def _update_records(self, records: list[ProbeRecord]) -> None:
        signature = tuple(records)
        if signature == self._records_signature:
            return
        self._records_signature = signature
        table = self._records_table
        table.setRowCount(len(records))
        for row, rec in enumerate(records):
            table.setItem(row, 0, _item(pf.format_timestamp(rec.timestamp)))
            table.setItem(row, 1, _item(rec.app_name))
            table.setItem(row, 2, _item(pf.format_status(rec.status)))
            table.setItem(row, 3, _item(pf.format_size_change(rec.original_size, rec.best_size)))
            table.setItem(row, 4, _item(pf.format_elapsed(rec.elapsed_s)))
            table.setItem(row, 5, _item(pf.format_steps(rec.steps)))

    def _on_toggle_pause(self) -> None:
        self._safe_call(lambda: self._backend.set_paused(not self._paused))
        self.refresh_status()

    # ------------------------------------------------------------------ 已记住的尺寸页

    def _build_profiles_tab(self) -> QWidget:
        page = QWidget()
        self._search = QLineEdit()
        self._search.setPlaceholderText("搜索应用名、窗口类或站点规则…")
        self._search.setClearButtonEnabled(True)
        self._search.textChanged.connect(lambda _text: self._render_profiles())

        self._profile_table = _make_table(
            ["应用", "站点/标题规则", "分辨率@DPI", "尺寸", "来源", "更新时间"]
        )
        header = self._profile_table.horizontalHeader()
        header.setSectionResizeMode(QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.Stretch)
        header.setSortIndicatorShown(True)
        self._profile_table.itemSelectionChanged.connect(self._update_profile_buttons)

        self._empty_label = QLabel("")
        self._empty_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._empty_label.setProperty("role", "secondary")

        self._reprobe_btn = QPushButton("重新探测")
        self._delete_btn = QPushButton("删除")
        self._refresh_btn = QPushButton("刷新")
        self._reprobe_btn.clicked.connect(self._on_reprobe)
        self._delete_btn.clicked.connect(self._on_delete)
        self._refresh_btn.clicked.connect(self.refresh_profiles)
        buttons = QHBoxLayout()
        buttons.addWidget(self._reprobe_btn)
        buttons.addWidget(self._delete_btn)
        buttons.addStretch(1)
        buttons.addWidget(self._refresh_btn)

        layout = QVBoxLayout(page)
        layout.addWidget(self._search)
        layout.addWidget(self._profile_table, 1)
        layout.addWidget(self._empty_label, 1)
        layout.addLayout(buttons)
        self._sorted_once = False
        self._update_profile_buttons()
        return page

    def _filtered_profiles(self) -> list[tuple[int, Profile]]:
        needle = self._search.text().strip().lower()
        result: list[tuple[int, Profile]] = []
        for index, profile in enumerate(self._profiles):
            key = profile.key
            haystack = f"{key.process_name} {key.class_name} {key.title_rule or ''}".lower()
            if needle in haystack:
                result.append((index, profile))
        return result

    def _render_profiles(self) -> None:
        table = self._profile_table
        shown = self._filtered_profiles()
        table.setSortingEnabled(False)
        table.setRowCount(len(shown))
        for row, (index, profile) in enumerate(shown):
            key = profile.key
            first = _item(key.process_name, key.process_name.lower(), f"窗口类：{key.class_name}")
            first.setData(_INDEX_ROLE, index)
            table.setItem(row, 0, first)
            table.setItem(row, 1, _item(key.title_rule or pf.EMPTY_TEXT, key.title_rule or ""))
            table.setItem(
                row,
                2,
                _item(
                    pf.format_resolution_dpi(key.resolution, key.dpi),
                    (key.resolution[0] * key.resolution[1], key.dpi),
                ),
            )
            table.setItem(
                row,
                3,
                _item(
                    pf.format_size((profile.width, profile.height)),
                    profile.width * profile.height,
                ),
            )
            table.setItem(
                row, 4, _item(pf.format_source(profile.source.value), profile.source.value)
            )
            table.setItem(
                row,
                5,
                _item(pf.format_timestamp(profile.updated_at), profile.updated_at),
            )
        table.setSortingEnabled(True)
        if not self._sorted_once:
            # 默认最近更新的在最上面；之后尊重用户点的表头
            table.sortByColumn(5, Qt.SortOrder.DescendingOrder)
            self._sorted_once = True

        empty = not shown
        table.setVisible(not empty)
        self._empty_label.setVisible(empty)
        if empty:
            self._empty_label.setText(MSG_EMPTY_FILTERED if self._profiles else MSG_EMPTY_ALL)
        self._update_profile_buttons()

    def _selected_profile(self) -> Profile | None:
        row = self._profile_table.currentRow()
        if row < 0:
            return None
        if not self._profile_table.selectedItems():
            return None
        item = self._profile_table.item(row, 0)
        if item is None:
            return None
        index = item.data(_INDEX_ROLE)
        if not isinstance(index, int) or not 0 <= index < len(self._profiles):
            return None
        return self._profiles[index]

    def _update_profile_buttons(self) -> None:
        has = self._selected_profile() is not None
        self._reprobe_btn.setEnabled(has)
        self._delete_btn.setEnabled(has)

    def _on_reprobe(self) -> None:
        profile = self._selected_profile()
        if profile is None:
            return
        try:
            started = self._backend.reprobe_profile(profile)
        except Exception:
            logger.exception("重新探测失败")
            self.show_message("重新探测失败，详情见日志")
            return
        self.show_message(MSG_REPROBE_STARTED if started else MSG_NO_WINDOW)

    def _on_delete(self) -> None:
        profile = self._selected_profile()
        if profile is None:
            return
        name = profile.key.process_name
        rule = f"（{profile.key.title_rule}）" if profile.key.title_rule else ""
        answer = QMessageBox.question(
            self,
            "删除已记住的尺寸",
            f"确定要删除“{name}”{rule}记住的尺寸吗？\n下次适配时会重新探测。",
            QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
            QMessageBox.StandardButton.No,
        )
        if answer != QMessageBox.StandardButton.Yes:
            return
        try:
            self._backend.delete_profile(profile)
        except Exception:
            logger.exception("删除失败")
            self.show_message("删除失败，详情见日志")
            return
        self.refresh_profiles()
        self.show_message("已删除")

    # ------------------------------------------------------------------ 快捷键页

    def _build_hotkeys_tab(self) -> QWidget:
        page = QWidget()
        layout = QVBoxLayout(page)
        hint = QLabel(
            "点击输入框后按下新的组合键。全局快捷键必须包含 Ctrl / Alt / Shift / Win 之一。"
        )
        hint.setProperty("role", "secondary")
        layout.addWidget(hint)

        self._hotkey_edits: dict[str, QKeySequenceEdit] = {}
        self._hotkey_errors: dict[str, QLabel] = {}
        for name, label in settings_mod.HOTKEY_LABELS.items():
            edit = QKeySequenceEdit()
            # 只取一个组合：全局热键不支持“和弦”（Ctrl+K, Ctrl+C）
            set_max = getattr(edit, "setMaximumSequenceLength", None)
            if set_max is not None:
                set_max(1)
            edit.setMinimumWidth(220)
            reset = QPushButton("恢复默认")
            reset.clicked.connect(lambda _checked=False, n=name: self._reset_hotkey(n))
            error = QLabel("")
            error.setProperty("role", "error")
            error.setVisible(False)
            row = QHBoxLayout()
            title = QLabel(label)
            title.setMinimumWidth(180)
            row.addWidget(title)
            row.addWidget(edit)
            row.addWidget(reset)
            row.addStretch(1)
            layout.addLayout(row)
            layout.addWidget(error)
            self._hotkey_edits[name] = edit
            self._hotkey_errors[name] = error
            edit.editingFinished.connect(self.validate_hotkeys)
        layout.addStretch(1)
        return page

    def _reset_hotkey(self, name: str) -> None:
        self._hotkey_edits[name].setKeySequence(
            pf.combo_to_sequence(settings_mod.DEFAULT_HOTKEYS[name])
        )
        self.validate_hotkeys()

    # ------------------------------------------------------------------ 选项页

    def _build_options_tab(self) -> QWidget:
        page = QWidget()
        layout = QVBoxLayout(page)

        self._style_combo = QComboBox()
        for key in settings_mod.HEIGHT_STYLES:
            self._style_combo.addItem(settings_mod.HEIGHT_STYLE_LABELS[key], key)
        self._ratio_spin = QDoubleSpinBox()
        self._ratio_spin.setRange(settings_mod.RATIO_MIN, settings_mod.RATIO_MAX)
        self._ratio_spin.setSingleStep(0.05)
        self._ratio_spin.setDecimals(2)
        self._timeout_spin = QSpinBox()
        self._timeout_spin.setRange(2, 60)
        self._timeout_spin.setSuffix(" 秒")
        self._overlay_check = QCheckBox("探测时显示进度浮层")
        self._autostart_check = QCheckBox("开机自动启动")

        grid = QGridLayout()
        grid.addWidget(QLabel("窗口高度风格"), 0, 0)
        grid.addWidget(self._style_combo, 0, 1)
        grid.addWidget(QLabel("固定宽高比（宽 ÷ 高）"), 1, 0)
        grid.addWidget(self._ratio_spin, 1, 1)
        grid.addWidget(QLabel("结果卡片倒计时"), 2, 0)
        grid.addWidget(self._timeout_spin, 2, 1)
        grid.setColumnStretch(2, 1)
        layout.addLayout(grid)
        layout.addWidget(self._overlay_check)
        layout.addWidget(self._autostart_check)
        layout.addStretch(1)

        self._style_combo.currentIndexChanged.connect(self._sync_ratio_enabled)
        self._autostart_check.toggled.connect(self._on_autostart_toggled)
        return page

    def _sync_ratio_enabled(self) -> None:
        """宽高比数值只在“固定宽高比”风格下有意义，其他风格置灰避免误解。"""
        self._ratio_spin.setEnabled(self._style_combo.currentData() == "ratio")

    def _set_autostart_checked(self, checked: bool) -> None:
        # 程序改勾选时屏蔽信号，否则会反过来触发 set_autostart
        blocked = self._autostart_check.blockSignals(True)
        self._autostart_check.setChecked(checked)
        self._autostart_check.blockSignals(blocked)

    def _on_autostart_toggled(self, checked: bool) -> None:
        try:
            ok = self._backend.set_autostart(checked)
        except Exception:
            logger.exception("设置开机自启失败")
            ok = False
        if ok:
            self._autostart_state = checked
            return
        self._set_autostart_checked(self._autostart_state)
        self.show_message("设置开机自启失败，请检查权限或杀毒软件拦截")

    def _load_settings_into_widgets(self, settings: Settings) -> None:
        """把 Settings 放进控件（不包含开机自启，它不属于 Settings）。"""
        settings = Settings.from_dict(settings.to_dict())  # 过一遍 validate，不改传入对象
        for name, edit in self._hotkey_edits.items():
            edit.setKeySequence(pf.combo_to_sequence(settings.hotkeys.get(name, "")))
            self._hotkey_errors[name].setVisible(False)
        index = self._style_combo.findData(settings.height_style)
        self._style_combo.setCurrentIndex(max(index, 0))
        self._ratio_spin.setValue(settings.custom_ratio)
        self._timeout_spin.setValue(settings.toast_timeout_s)
        self._overlay_check.setChecked(settings.show_progress_overlay)
        self._sync_ratio_enabled()

    # ------------------------------------------------------------------ 底部按钮

    def _on_restore_defaults(self) -> None:
        self._load_settings_into_widgets(Settings())
        self.show_message(MSG_DEFAULTS_LOADED)

    def _on_apply(self) -> None:
        if not self.validate_hotkeys():
            self._tabs.setCurrentIndex(2)
            self.show_message(MSG_FIX_HOTKEYS)
            return
        try:
            failed = self._backend.apply_settings(self.collect_settings())
        except Exception:
            logger.exception("应用设置失败")
            self.show_message("保存失败，详情见日志")
            return
        if failed:
            names = "、".join(settings_mod.HOTKEY_LABELS.get(n, n) for n in failed)
            self.show_message(f"以下快捷键注册失败（可能被占用）：{names}")
        else:
            self.show_message(MSG_SAVED)
        self.refresh_status()
