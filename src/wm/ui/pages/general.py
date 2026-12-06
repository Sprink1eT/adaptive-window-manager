"""通用与快捷键页：全局快捷键录制、开机自启、数据与日志、关于。

快捷键行的交互（参照 PowerToys）：平时右侧显示键帽 + 注册状态徽章；点“更改”后键帽换成录制框，
按下新组合键后自动回到键帽显示。校验错误写在该行的说明位置（红字），不另起一行。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QKeySequenceEdit, QLabel, QWidget

import wm
from wm import settings as settings_mod
from wm.status import HotkeyStatus
from wm.ui import panel_format as pf
from wm.ui.pages.common import TIER_NARROW
from wm.ui.pages.visuals import breakable_path
from wm.ui.tokens import SPACE
from wm.ui.widgets import (
    Badge,
    Button,
    IconButton,
    InfoBar,
    KeyCaps,
    Page,
    SettingCard,
    ToggleSwitch,
    set_props,
)

# 录制框宽度：放得下 “Ctrl+Alt+Shift+F” 这类最长组合（4 px 栅格）
RECORDER_WIDTH = 176


class HotkeyCard(SettingCard):
    """一条全局快捷键：标题 …… [键帽 / 录制框] [状态徽章] [更改] [恢复默认]。"""

    def __init__(self, action: str, title: str, on_changed: Callable[[str], None]) -> None:
        # 不放左侧图标：四行都是键盘图标只是噪音，省下的宽度留给窄窗口里的标题
        super().__init__(title, "")
        self.action = action
        self._on_changed = on_changed
        self.title_label.setWordWrap(True)

        self.caps = KeyCaps("")
        self.edit = QKeySequenceEdit()
        # 只取一个组合：全局热键不支持“和弦”（Ctrl+K, Ctrl+C）
        set_max = getattr(self.edit, "setMaximumSequenceLength", None)
        if set_max is not None:
            set_max(1)
        self.edit.setFixedWidth(RECORDER_WIDTH)
        self.edit.setVisible(False)
        self.edit.keySequenceChanged.connect(self._on_sequence_changed)
        self.edit.editingFinished.connect(self.stop_recording)

        self.badge = Badge("", "neutral")
        self.badge.setVisible(False)
        self.change_btn = Button("更改", icon="edit", on_click=self.start_recording)
        # 窄窗口用的纯图标版本（与“恢复默认”同为无底图标按钮，视觉上成对）
        self.change_icon_btn = IconButton("edit", "更改快捷键", on_click=self.start_recording)
        self.change_icon_btn.setVisible(False)
        self.reset_btn = IconButton("undo", "恢复默认快捷键")

        self.add_control(self.caps)
        self.add_control(self.edit)
        self.add_control(self.badge)
        self.add_control(self.change_btn)
        self.add_control(self.change_icon_btn)
        self.add_control(self.reset_btn)

    @property
    def error_label(self) -> QLabel:
        """校验错误显示在说明位置（红字）。"""
        return self.description_label

    def combo(self) -> str:
        return pf.sequence_to_combo(self.edit.keySequence())

    def set_combo(self, combo: str) -> None:
        self.edit.setKeySequence(pf.combo_to_sequence(combo))
        self.caps.set_combo(combo)

    def start_recording(self) -> None:
        self.caps.setVisible(False)
        self.edit.setVisible(True)
        self.edit.setFocus(Qt.FocusReason.OtherFocusReason)
        self.change_btn.setEnabled(False)
        self.change_icon_btn.setEnabled(False)

    def stop_recording(self) -> None:
        self.edit.setVisible(False)
        self.caps.setVisible(True)
        self.change_btn.setEnabled(True)
        self.change_icon_btn.setEnabled(True)

    def set_compact(self, compact: bool) -> None:
        """窄窗口：“更改”按钮只留图标（文字进 tooltip），给标题和键帽让出宽度。"""
        recording = not self.edit.isHidden()
        self.change_btn.setVisible(not compact)
        self.change_icon_btn.setVisible(compact)
        self.change_btn.setEnabled(not recording)
        self.change_icon_btn.setEnabled(not recording)

    def set_error(self, error: str) -> None:
        self.set_description(error)
        set_props(self.description_label, role="error" if error else "caption")

    def set_status(self, status: HotkeyStatus | None) -> None:
        """按注册状态显示徽章；控件里的组合和已注册的不同时显示“未应用”。"""
        if status is None:
            self.badge.setVisible(False)
            return
        if self.combo() != status.combo:
            text, tone = "未应用", "accent"
        elif status.registered:
            text, tone = "已注册", "success"
        else:
            text, tone = "注册失败", "critical"
        self.badge.setText(text)
        if self.badge.property("tone") != tone:
            self.badge.set_tone(tone)
        self.badge.setVisible(True)

    def _on_sequence_changed(self) -> None:
        self.caps.set_combo(self.combo())
        self._on_changed(self.action)


class GeneralPage(Page):
    """通用与快捷键页。"""

    def __init__(
        self,
        *,
        on_hotkey_changed: Callable[[str], None],
        on_reset_hotkey: Callable[[str], None],
        on_open_log: Callable[[], None],
        on_open_data_dir: Callable[[], None],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__("通用与快捷键", "全局快捷键、启动方式，以及数据保存在哪里。", parent)
        self._statuses: dict[str, HotkeyStatus] = {}

        self.section("全局快捷键")
        hint = InfoBar(
            "neutral",
            "",
            "点“更改”后直接按下新的组合键。必须包含 Ctrl、Alt 或 Win，修改后点底部的“应用”生效。",
        )
        self.add(hint)
        self.spacing(SPACE["xs"])
        self.hotkey_cards: dict[str, HotkeyCard] = {}
        for i, (name, label) in enumerate(settings_mod.HOTKEY_LABELS.items()):
            card = HotkeyCard(name, label, on_hotkey_changed)
            card.reset_btn.clicked.connect(lambda _c=False, n=name: on_reset_hotkey(n))
            if i:
                self.spacing(SPACE["xs"])
            self.add(card)
            self.hotkey_cards[name] = card

        self.section("启动")
        self.autostart_check = ToggleSwitch(False)
        autostart = SettingCard(
            "开机自动启动", "登录 Windows 后在托盘常驻，随时按快捷键使用", icon="power"
        )
        autostart.title_label.setWordWrap(True)
        autostart.add_control(self.autostart_check)
        self.add(autostart)

        self.section("数据与日志")
        self.db_card = SettingCard("尺寸配置库", "", icon="folder")
        self.db_card.add_control(Button("打开数据目录", on_click=on_open_data_dir))
        self.add(self.db_card)
        self.spacing(SPACE["xs"])
        self.log_card = SettingCard("运行日志", "", icon="file")
        self.log_card.add_control(Button("打开日志", on_click=on_open_log))
        self.add(self.log_card)

        self.section("关于")
        about = SettingCard(
            "自适应窗口管理器",
            f"版本 {wm.__version__} · 所有数据只保存在本机，不联网",
            icon="info",
        )
        self.add(about)

    # ------------------------------------------------------------------ 数据

    @property
    def db_label(self) -> QLabel:
        return self.db_card.description_label

    @property
    def log_label(self) -> QLabel:
        return self.log_card.description_label

    def set_paths(self, db_path: str, log_path: str) -> None:
        # 路径没有空格，普通自动换行断不开；插入零宽空格让它能在分隔符处折行
        for card, path in ((self.db_card, db_path), (self.log_card, log_path)):
            text = breakable_path(path)
            if card.description_label.text() != text:
                card.set_description(text)
                card.description_label.setToolTip(path)

    def set_hotkey_statuses(self, statuses: list[HotkeyStatus]) -> None:
        self._statuses = {s.action: s for s in statuses}
        self.refresh_badges()

    def refresh_badges(self) -> None:
        for name, card in self.hotkey_cards.items():
            card.set_status(self._statuses.get(name))

    def set_tier(self, tier: str) -> None:
        for card in self.hotkey_cards.values():
            card.set_compact(tier == TIER_NARROW)


__all__ = ["GeneralPage", "HotkeyCard"]
