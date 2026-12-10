"""通用与快捷键页：全局快捷键录制、开机自启、数据与日志、关于。

快捷键行的交互（参照 PowerToys）：平时右侧显示键帽 + 注册状态徽章；点“更改”后键帽换成录制框，
按下新组合键后自动回到键帽显示。校验错误写在该行的说明位置（红字），不另起一行。
"""

from __future__ import annotations

from collections.abc import Callable
from functools import partial

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QAccessible, QAccessibleEvent, QColor, QPainter, QPaintEvent, QPen
from PySide6.QtWidgets import QHBoxLayout, QLabel, QWidget

import wm
from wm import privacy
from wm import settings as settings_mod
from wm.status import HotkeyProbe, HotkeyStatus
from wm.ui import panel_format as pf
from wm.ui.danger import DangerAction
from wm.ui.pages.common import TIER_NARROW
from wm.ui.pages.visuals import breakable_path
from wm.ui.theme import Theme
from wm.ui.tokens import RADIUS, SIZE, SPACE
from wm.ui.widgets import (
    Badge,
    Button,
    Card,
    HotkeyRecorder,
    IconButton,
    InfoBar,
    KeyCaps,
    Page,
    SegmentedControl,
    SettingCard,
    ToggleSwitch,
    set_props,
)
from wm.ui.widgets.base import ThemeAware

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
        self.edit = HotkeyRecorder(action, title)
        self._probe: Callable[[str, str], HotkeyProbe] = lambda _combo, _action: HotkeyProbe.OK
        self._suggest: Callable[[str, str], list[str]] = lambda _combo, _action: []
        self._swap: Callable[[str, str], None] = lambda _action, _combo: None
        self._candidate = ""
        self._find_other: Callable[[str, str], str] = lambda _action, _combo: ""
        self._before_record: Callable[[str], None] = lambda _action: None
        self.can_record: Callable[[], bool] = lambda: True
        self._updating = False
        # 只取一个组合：全局热键不支持“和弦”（Ctrl+K, Ctrl+C）
        set_max = getattr(self.edit, "setMaximumSequenceLength", None)
        if set_max is not None:
            set_max(1)
        self.edit.setFixedWidth(RECORDER_WIDTH)
        self.edit.setVisible(False)
        self.edit.keySequenceChanged.connect(self._on_sequence_changed)
        self.edit.sequenceCaptured.connect(self._on_sequence_changed)
        self.edit.recordingEnded.connect(self.stop_recording)

        self.badge = Badge("", "neutral")
        self.badge.setVisible(False)
        self.change_btn = Button("更改", icon="edit", on_click=self.start_recording)
        self.change_btn.setAccessibleName(f"更改{title}快捷键")
        self.change_btn.setObjectName(f"hotkey.change.{action}")
        # 窄窗口用的纯图标版本（与“恢复默认”同为无底图标按钮，视觉上成对）
        self.change_icon_btn = IconButton("edit", "更改快捷键", on_click=self.start_recording)
        self.change_icon_btn.setAccessibleName(f"更改{title}快捷键")
        self.change_icon_btn.setObjectName(f"hotkey.change_compact.{action}")
        self.change_icon_btn.setVisible(False)
        self.reset_btn = IconButton("undo", f"还原{title}默认快捷键")
        self.reset_btn.setObjectName(f"hotkey.reset.{action}")
        self.accept_btn = Button("确认", on_click=self.accept_candidate)
        self.accept_btn.setObjectName(f"hotkey.accept.{action}")
        self.accept_btn.setAccessibleName(f"确认{title}快捷键")
        self.swap_btn = Button("与它互换", on_click=self.swap_candidate)
        self.swap_btn.setObjectName(f"hotkey.swap.{action}")
        self.swap_btn.setAccessibleName(f"互换{title}快捷键")
        self.suggestion_btns = [
            Button("", on_click=partial(self.accept_suggestion, i)) for i in range(3)
        ]
        for i, button in enumerate(self.suggestion_btns):
            button.setObjectName(f"hotkey.suggestion.{action}.{i}")
        self._suggestions: list[str] = []
        self._clear_candidate()

        self.add_control(self.caps)
        self.add_control(self.edit)
        self.add_control(self.badge)
        self.add_control(self.change_btn)
        self.add_control(self.change_icon_btn)
        self.add_control(self.reset_btn)
        self.action_layout = QHBoxLayout()
        self.action_layout.setContentsMargins(SPACE["lg"], 0, SPACE["lg"], 0)
        self.action_layout.setSpacing(SPACE["sm"])
        self.action_layout.addWidget(self.accept_btn)
        self.action_layout.addWidget(self.swap_btn)
        for button in self.suggestion_btns:
            self.action_layout.addWidget(button)
        self.action_layout.addStretch(1)

    @property
    def error_label(self) -> QLabel:
        """校验错误显示在说明位置（红字）。"""
        return self.description_label

    def combo(self) -> str:
        return pf.sequence_to_combo(self.edit.keySequence())

    def set_combo(self, combo: str) -> None:
        self._clear_candidate()
        self._updating = True
        try:
            self.edit.setKeySequence(pf.combo_to_sequence(combo))
            self.caps.set_combo(combo)
        finally:
            self._updating = False

    def start_recording(self) -> None:
        self._clear_candidate()
        self._before_record(self.action)
        if not self.can_record() or not self.edit.start():
            return
        self.caps.setVisible(False)
        self.edit.setVisible(True)
        try:
            self.edit.setFocus(Qt.FocusReason.OtherFocusReason)
            focused = self.edit.hasFocus()
        except Exception:
            focused = False
        if not focused:
            self.edit.finish(cancel=True)
            if not self.edit._resume_failed:
                self.edit._report("无法获取键盘焦点，请先激活设置窗口")
            return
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
        if error:
            QAccessible.updateAccessibility(
                QAccessibleEvent(self.description_label, QAccessible.Event.Alert)
            )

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

    def configure(
        self,
        probe: Callable[[str, str], HotkeyProbe],
        suggest: Callable[[str, str], list[str]],
        swap: Callable[[str, str], None],
        suspend: Callable[[], None],
        resume: Callable[[], list[str]],
        report: Callable[[str], None],
    ) -> None:
        self._probe, self._suggest, self._swap = probe, suggest, swap
        self.edit.configure(suspend, resume, report)

    def _clear_candidate(self) -> None:
        if self._candidate:
            self.set_error("")
        self._candidate = ""
        self._suggestions = []
        self.accept_btn.hide()
        self.swap_btn.hide()
        for button in self.suggestion_btns:
            button.hide()

    def _on_sequence_changed(self) -> None:
        if self._updating or self.edit.handling_key:
            return
        if not self.edit._recording:
            combo = self.combo()
            if combo != self.caps.combo:
                self.caps.set_combo(combo)
                self._on_changed(self.action)
            return
        candidate = self.combo()
        try:
            result = self._probe(candidate, self.action)
            self._candidate = candidate
            messages = {
                HotkeyProbe.OK: "组合键可用，请确认",
                HotkeyProbe.INVALID: "无效组合，请包含 Ctrl、Alt 或 Win 和一个按键",
                HotkeyProbe.EXTERNAL: "已被系统或其他程序占用（Windows 不告诉我们是谁）",
                HotkeyProbe.INTERNAL: "与已有快捷键冲突，可与它互换",
                HotkeyProbe.ERROR: "无法检测组合键，请重试",
            }
            message = messages[result]
            if result is HotkeyProbe.INTERNAL:
                other = self._find_other(self.action, candidate)
                if other:
                    message = f"与“{other}”冲突，可与它互换"
            self.set_error(f"{candidate}：{message}")
            self.accept_btn.setVisible(result is HotkeyProbe.OK)
            self.swap_btn.setVisible(result is HotkeyProbe.INTERNAL)
            if result is HotkeyProbe.EXTERNAL:
                self._suggestions = self._suggest(candidate, self.action)
                for button, combo in zip(self.suggestion_btns, self._suggestions, strict=False):
                    button.setText(combo)
                    button.setAccessibleName(f"采用推荐快捷键 {combo}")
                    button.show()
        except Exception:
            self.set_error("检测快捷键失败，请重试")
        finally:
            self._updating = True
            self.edit.finish(cancel=True)
            self._updating = False

    def accept_candidate(self) -> None:
        if not self._candidate:
            return
        self._before_record(self.action)
        try:
            result = self._probe(self._candidate, self.action)
        except Exception:
            result = HotkeyProbe.ERROR
        if result is not HotkeyProbe.OK:
            self._clear_candidate()
            self.set_error("快捷键状态已变化，请重新录制")
            return
        candidate = self._candidate
        self.set_combo(candidate)
        self._clear_candidate()
        self.set_error("")
        self._on_changed(self.action)

    def accept_suggestion(self, index: int) -> None:
        if index < len(self._suggestions):
            self._candidate = self._suggestions[index]
            self.accept_candidate()

    def swap_candidate(self) -> None:
        if self._candidate:
            self._swap(self.action, self._candidate)
            self._clear_candidate()


class DangerCard(Card, ThemeAware):
    """随主题更新的危险操作容器。"""

    def __init__(self) -> None:
        super().__init__()
        self.setObjectName("dangerSection")
        self._watch_theme()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        width = SIZE["stroke"]
        painter.setPen(QPen(QColor(self._theme.p.critical), width))
        painter.setBrush(QColor(self._theme.p.critical_bg))
        rect = QRectF(self.rect()).adjusted(width / 2, width / 2, -width / 2, -width / 2)
        painter.drawRoundedRect(rect, RADIUS["card"], RADIUS["card"])


class GeneralPage(Page):
    """通用与快捷键页。"""

    def __init__(
        self,
        *,
        on_hotkey_changed: Callable[[str], None],
        on_reset_hotkey: Callable[[str], None],
        on_open_log: Callable[[], None],
        on_open_data_dir: Callable[[], None],
        on_changed: Callable[[], None] = lambda: None,
        on_inventory: Callable[[], None] = lambda: None,
        on_danger: Callable[[DangerAction], None] = lambda _action: None,
        on_begin_recording: Callable[[], bool] = lambda: True,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__("通用与快捷键", "全局快捷键、启动方式，以及数据保存在哪里。", parent)
        self._statuses: dict[str, HotkeyStatus] = {}

        self.section("全局快捷键")
        self.migration_notice = InfoBar(
            "neutral", "快捷键已更新", "旧版叠放切换快捷键已迁移到新的默认组合。"
        )
        self.migration_notice.hide()
        self.add(self.migration_notice)
        preset = SettingCard("键盘类型", "默认快捷键适用于主键区")
        self.keyboard_preset = SegmentedControl(
            [("standard", "标准"), ("compact_75", "75% 及以下")]
        )
        self.keyboard_preset.setObjectName("hotkey.keyboard_preset")
        self.keyboard_preset.setAccessibleName("键盘类型")
        preset.add_control(self.keyboard_preset)
        self.add(preset)
        reset = SettingCard("重置快捷键", "将所有快捷键还原为默认值")
        self.reset_all_btn = Button("重置全部快捷键")
        self.reset_all_btn.setObjectName("hotkey.reset_all")
        self.reset_all_btn.setAccessibleName("重置全部快捷键")
        reset.add_control(self.reset_all_btn)
        self.add(reset)
        hint = InfoBar(
            "neutral",
            "",
            "点“更改”后直接按下新的组合键。必须包含 Ctrl、Alt 或 Win，确认后立即生效。"
            "若按下后直接触发了其他软件，说明该组合已被外部程序占用，请换一组键。",
        )
        self.add(hint)
        self.spacing(SPACE["xs"])
        self.hotkey_cards: dict[str, HotkeyCard] = {}
        for i, (name, label) in enumerate(settings_mod.HOTKEY_LABELS.items()):
            card = HotkeyCard(name, label, on_hotkey_changed)
            card.can_record = on_begin_recording
            card._find_other = self._conflict_label
            card._before_record = self._finish_other_recorders
            card.reset_btn.clicked.connect(lambda _c=False, n=name: on_reset_hotkey(n))
            if i:
                self.spacing(SPACE["xs"])
            self.add(card)
            self.add(card.action_layout)
            self.hotkey_cards[name] = card

        self.section("排布动画")
        style = SettingCard("动画风格", "渲染效果将在后续版本提供")
        self.motion_style = SegmentedControl(
            [("off", "关闭"), ("grid", "简洁网格"), ("drafting", "制图拟物")]
        )
        self.motion_style.setAccessibleName("动画风格")
        self.motion_style.currentChanged.connect(lambda _key: on_changed())
        style.add_control(self.motion_style)
        self.add(style)
        speed = SettingCard("动画速度", "影响动画时长，不影响窗口落位")
        self.motion_style_speed = SegmentedControl(
            [("fast", "快速"), ("normal", "适中"), ("lavish", "华丽")]
        )
        self.motion_style_speed.setAccessibleName("动画速度")
        self.motion_style_speed.currentChanged.connect(lambda _key: on_changed())
        speed.add_control(self.motion_style_speed)
        self.add(speed)

        self.section("启动")
        self.autostart_check = ToggleSwitch(False)
        autostart = SettingCard(
            "开机自动启动", "登录 Windows 后在托盘常驻，随时按快捷键使用", icon="power"
        )
        autostart.title_label.setWordWrap(True)
        autostart.add_control(self.autostart_check)
        self.add(autostart)
        self.launch_animation_check = ToggleSwitch(False)
        self.launch_animation_check.toggled.connect(lambda _checked: on_changed())
        launch = SettingCard("每次启动都播放开场动画", "开机自动启动时不会播放")
        launch.add_control(self.launch_animation_check)
        self.add(launch)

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

        self._build_privacy(on_changed, on_inventory)
        self._build_danger(on_danger)

    def _build_privacy(
        self, on_changed: Callable[[], None], on_inventory: Callable[[], None]
    ) -> None:
        self.section(privacy.PRIVACY_SECTION_TITLE)
        self.add(
            InfoBar(
                "neutral",
                privacy.PRIVACY_SUMMARY,
                privacy.PRIVACY_DETAIL + "隐私应用不会截图或上传。",
            )
        )
        retention = SettingCard(privacy.PRIVACY_RETENTION_TITLE, privacy.PRIVACY_RETENTION_DESC)
        self.retention = SegmentedControl([("30", "30 天"), ("90", "90 天"), ("0", "永久")])
        self.retention.setObjectName("privacy.retention")
        self.retention.setAccessibleName(privacy.PRIVACY_RETENTION_TITLE)
        self.retention.currentChanged.connect(lambda _key: on_changed())
        retention.add_control(self.retention)
        self.add(retention)
        inventory = SettingCard(privacy.PRIVACY_INSPECT_TITLE, privacy.PRIVACY_INSPECT_DESC)
        inventory_btn = Button(privacy.PRIVACY_INSPECT_BTN, on_click=on_inventory)
        inventory_btn.setObjectName("privacy.inventory")
        inventory.add_control(inventory_btn)
        self.add(inventory)

    def _build_danger(self, on_danger: Callable[[DangerAction], None]) -> None:
        self.section("危险区")
        danger = DangerCard()
        danger.setAccessibleName("危险区")
        danger.setAccessibleDescription("以下操作不可撤销，请确认影响范围后再执行。")
        danger.body.addWidget(InfoBar("critical", "不可撤销的操作", "执行前请仔细阅读影响范围。"))
        for action, title, description, button_text in (
            (
                DangerAction.RESET_SETTINGS,
                "恢复默认设置",
                "恢复所有设置，此操作无法撤销。",
                "恢复默认",
            ),
            (
                DangerAction.CLEAR_LEARNING,
                "清除已学习的偏好与尺寸缓存",
                "删除学习数据和尺寸缓存，此操作无法撤销。",
                "清除缓存",
            ),
            (
                DangerAction.CLEAR_ALL_DATA,
                "清除全部本地数据",
                "删除本地数据并恢复默认设置，此操作无法撤销。",
                "清除全部",
            ),
        ):
            card = SettingCard(title, description)
            button = Button(button_text, "danger", on_click=partial(on_danger, action))
            button.setObjectName(f"danger.{action.value}")
            button.setAccessibleName(title)
            card.add_control(button)
            danger.body.addWidget(card)
        self.add(danger)

    def _finish_other_recorders(self, action: str) -> None:
        for name, card in self.hotkey_cards.items():
            if name != action:
                card.edit.finish(cancel=True)

    def _conflict_label(self, action: str, combo: str) -> str:
        from wm.hotkey import parse_hotkey

        try:
            key = parse_hotkey(combo)
            return next(
                settings_mod.HOTKEY_LABELS[name]
                for name, card in self.hotkey_cards.items()
                if name != action and parse_hotkey(card.combo()) == key
            )
        except (ValueError, StopIteration):
            return ""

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
