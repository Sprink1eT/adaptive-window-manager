"""设置面板测试：offscreen 下用假 backend 驱动，不需要真实窗口 / Windows。"""

from __future__ import annotations

import os
from pathlib import Path
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest  # noqa: E402
from PySide6.QtCore import QCoreApplication, QEvent, Qt  # noqa: E402
from PySide6.QtGui import (
    QCloseEvent,  # noqa: E402
    QResizeEvent,  # noqa: E402
)
from PySide6.QtWidgets import QApplication, QDialog, QPushButton  # noqa: E402

from wm.settings import DEFAULT_HOTKEYS, Settings  # noqa: E402
from wm.status import HotkeyStatus, ProbeRecord, RuntimeStatus  # noqa: E402
from wm.types import Anchor, Profile, ProfileKey, ProfileSource  # noqa: E402
from wm.ui import panel_format as pf  # noqa: E402
from wm.ui.pages.common import (  # noqa: E402
    BREAK_MEDIUM,
    BREAK_WIDE,
    grid_columns,
    layout_tier,
    master_detail_side_by_side,
    nav_compact,
)
from wm.ui.pages.profiles import COL_SIZE, filter_profiles, split_message  # noqa: E402
from wm.ui.pages.rules import filter_rules  # noqa: E402
from wm.ui.settings_window import (  # noqa: E402
    MSG_EMPTY_ALL,
    MSG_EMPTY_FILTERED,
    MSG_NO_WINDOW,
    SettingsWindow,
    gallery_screens,
)
from wm.ui.widgets import ConfirmDialog  # noqa: E402


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


def _profile(
    name: str,
    title: str | None = None,
    w: int = 1200,
    h: int = 800,
    source: ProfileSource = ProfileSource.AUTO,
) -> Profile:
    key = ProfileKey(name, f"{name}Class", title, (2560, 1440), 144)
    return Profile(key, w, h, Anchor.KEEP, source, 0.9, 1_700_000_000.0)


class FakeBackend:
    """实现 PanelBackend 协议的假对象，记录所有调用。"""

    def __init__(self) -> None:
        self.paused = False
        self.profiles = [
            _profile("msedge.exe", "github.com", 1300, 900),
            _profile("WeChat.exe", None, 900, 700, ProfileSource.MANUAL),
            _profile("Code.exe", None, 1500, 1000),
        ]
        self.settings = Settings()
        self.applied: list[Settings] = []
        self.apply_result: list[str] = []
        self.reprobe_result = True
        self.autostart_ok = True
        self.autostart_calls: list[bool] = []
        self.deleted: list[Profile] = []
        self.calls: list[str] = []
        self.records = [
            ProbeRecord(1_700_000_000.0, "微信", "ok", (1600, 1000), (900, 700), 2.5, 9),
            ProbeRecord(1_700_000_100.0, "记事本", "cancelled", (800, 600), None, 1.0, 2),
        ]
        self.hotkeys = [
            HotkeyStatus("fit", "Ctrl+Alt+F", True),
            HotkeyStatus("undo", "Ctrl+Alt+Z", False),
        ]
        self.probing = False

    def runtime_status(self) -> RuntimeStatus:
        return RuntimeStatus(
            paused=self.paused,
            probing=self.probing,
            hotkeys=list(self.hotkeys),
            profile_count=len(self.profiles),
            uptime_s=3725,
            db_path="C:/data/profiles.db",
            log_path="C:/data/app.log",
            autostart_enabled=False,
        )

    def recent_records(self) -> list[ProbeRecord]:
        return list(self.records)

    def set_paused(self, paused: bool) -> None:
        self.paused = paused

    def list_profiles(self) -> list[Profile]:
        return list(self.profiles)

    def delete_profile(self, profile: Profile) -> None:
        self.deleted.append(profile)
        self.profiles.remove(profile)

    def reprobe_profile(self, profile: Profile) -> bool:
        return self.reprobe_result

    def get_settings(self) -> Settings:
        return self.settings

    def apply_settings(self, settings: Settings) -> list[str]:
        self.applied.append(settings)
        if not self.apply_result:
            self.settings = settings
        return list(self.apply_result)

    def describe_danger(self, action: Any) -> Any:
        from wm.ui.danger import describe

        return describe(
            action,
            settings=self.settings,
            profile_count=len(self.profiles),
            envelope_count=0,
            learning_count=0,
            settings_path=Path("__fake__") / "settings.json",
        )

    def execute_danger(self, action: Any) -> None:
        from wm.ui.danger import DangerAction

        if action in (DangerAction.RESET_SETTINGS, DangerAction.CLEAR_ALL_DATA):
            self.settings = Settings()
        if action in (DangerAction.CLEAR_LEARNING, DangerAction.CLEAR_ALL_DATA):
            self.profiles.clear()

    def privacy_inventory(self) -> list[Any]:
        return []

    def suspend_for_recording(self) -> None:
        self.calls.append("suspend")

    def resume_after_recording(self) -> list[str]:
        self.calls.append("resume")
        return []

    def probe_combo(self, combo: str, **kwargs: object) -> object:
        from wm.status import HotkeyProbe

        return HotkeyProbe.OK

    def suggest_alternatives(self, combo: str, **kwargs: object) -> list[str]:
        return []

    def reset_hotkeys(self, names: object = None) -> list[str]:
        from dataclasses import replace

        from wm.settings import DEFAULT_HOTKEYS

        hotkeys = dict(self.settings.hotkeys)
        for name in names if names is not None else hotkeys:
            hotkeys[name] = DEFAULT_HOTKEYS[name]
        self.settings = replace(self.settings, hotkeys=hotkeys)
        return []

    def set_autostart(self, enabled: bool) -> bool:
        self.autostart_calls.append(enabled)
        return self.autostart_ok

    def open_log(self) -> None:
        self.calls.append("log")

    def open_data_dir(self) -> None:
        self.calls.append("dir")


@pytest.fixture(autouse=True)
def _cleanup_windows(qapp: QApplication) -> Any:
    """每个测试后真正销毁创建过的窗口。

    ``deleteLater`` 要回到事件循环才执行，测试里没有事件循环，窗口会一直活着；
    之后其他测试切换主题时，全局样式表会对这些“僵尸”窗口里的上千个控件重新套样式，非常慢。
    """
    yield
    from shiboken6 import isValid

    for widget in QApplication.topLevelWidgets():
        if isValid(widget) and isinstance(widget, (SettingsWindow, ConfirmDialog)):
            widget.hide()
            widget.deleteLater()
            # 只处理这个窗口自己的延迟删除，不碰其他测试模块遗留的对象
            QCoreApplication.sendPostedEvents(widget, QEvent.Type.DeferredDelete)


@pytest.fixture
def backend() -> FakeBackend:
    return FakeBackend()


@pytest.fixture
def window(qapp: QApplication, backend: FakeBackend) -> Any:
    win = SettingsWindow(backend, backdrop=False)
    yield win
    win.hide()
    win.deleteLater()


def _select_row(win: SettingsWindow, name: str) -> None:
    if not win._profiles_page.select_row_by_name(name):
        raise AssertionError(f"没有找到行 {name}")


def _resize(win: SettingsWindow, width: int, height: int = 600) -> None:
    """offscreen 下不 show 也能触发 resizeEvent：直接 resize 再补发事件。"""
    old = win.size()
    win.resize(width, height)
    win.resizeEvent(QResizeEvent(win.size(), old))


# ---------------------------------------------------------------- 结构 / 导航


def test_window_structure(window: SettingsWindow) -> None:
    assert window.windowTitle() == "自适应窗口管理器 · 设置"
    assert (window.width(), window.height()) == (1040, 700)
    assert (window.minimumWidth(), window.minimumHeight()) == (640, 480)
    assert not window.windowIcon().isNull()
    texts = [window._nav.button(k).text() for k in ("overview", "profiles", "rules", "general")]
    assert texts == ["概览", "配置库", "规则与策略", "通用与快捷键"]
    assert window.current_page_key() == "overview"
    assert window._stack.currentWidget() is window._overview


def test_nav_switches_pages(window: SettingsWindow) -> None:
    window._nav.button("rules").click()
    assert window.current_page_key() == "rules"
    assert window._stack.currentWidget() is window._rules
    window.navigate("profiles", animate=False)
    assert window._nav.current_key() == "profiles"
    assert window._stack.currentWidget() is window._profiles_page
    window.navigate("不存在")  # 未知页面忽略
    assert window.current_page_key() == "profiles"


def test_overview_alert_navigates_to_general(window: SettingsWindow) -> None:
    # FakeBackend 里 undo 注册失败 → 概览出现信息条，“去修改”跳到通用页
    assert not window._overview._alert_host.isHidden()
    assert "撤销上一步" in window._overview.hotkey_alert._message.text()
    go = [
        b for b in window._overview.hotkey_alert.findChildren(QPushButton) if b.text() == "去修改"
    ]
    go[0].click()
    assert window.current_page_key() == "general"


# ---------------------------------------------------------------- 运行状态


def test_status_page_refresh(window: SettingsWindow, backend: FakeBackend) -> None:
    assert window._light_label.text() == "运行中"
    assert window._light_label.property("tone") == "success"
    rows = window._overview.hotkey_rows
    assert set(rows) == {"fit", "undo"}
    assert rows["fit"][0].combo == "Ctrl+Alt+F"
    assert rows["fit"][1].property("tone") == "success"
    assert rows["undo"][1].text() == "注册失败"
    assert rows["undo"][1].property("tone") == "critical"
    assert window._overview.kpi_hotkeys.value.text() == "1 / 2"
    assert window._info_labels["uptime"].text() == "1 小时 2 分"
    assert window._info_labels["count"].text() == "3"
    assert window._info_labels["db"].text().replace("\u200b", "") == "C:/data/profiles.db"
    assert window._info_labels["log"].text().replace("\u200b", "") == "C:/data/app.log"
    assert window._records_table.rowCount() == 2
    assert window._records_table.item(0, 2).text() == "已适配"
    assert "→" in window._records_table.item(0, 3).text()
    assert window._overview.kpi_recent.value.text() == "已适配"
    assert window._nav_header.state_label.text() == "运行中"

    backend.probing = True
    window.refresh_status()
    assert window._light_label.text() == "正在探测"
    assert window._light_label.property("tone") == "accent"
    assert window._nav_header.dot.tone == "accent"
    assert not window._overview.probe_ring.isHidden()


def test_profile_stats_on_overview(window: SettingsWindow) -> None:
    assert "1 个是手动保存" in window._overview.kpi_profiles.caption.text()


def test_records_not_rebuilt_when_unchanged(window: SettingsWindow) -> None:
    item = window._records_table.item(0, 1)
    window.refresh_status()
    assert window._records_table.item(0, 1) is item  # 内容没变就不重建


def test_empty_records_show_empty_state(qapp: QApplication, backend: FakeBackend) -> None:
    backend.records.clear()
    win = SettingsWindow(backend, backdrop=False)
    assert win._records_table.isHidden()
    assert not win._overview.records_empty.isHidden()
    assert win._overview.kpi_recent.value.text() == pf.EMPTY_TEXT


def test_pause_button_toggles(window: SettingsWindow, backend: FakeBackend) -> None:
    window._pause_btn.click()
    assert backend.paused is True
    assert window._light_label.text() == "已暂停"
    assert window._light_label.property("tone") == "caution"
    assert window._pause_btn.text() == "恢复"
    window._pause_btn.click()
    assert backend.paused is False
    assert window._pause_btn.text() == "暂停"


def test_open_buttons_call_backend(window: SettingsWindow, backend: FakeBackend) -> None:
    for btn in window.findChildren(QPushButton):
        if btn.text() in ("打开日志", "打开数据目录"):
            btn.click()
    assert sorted(backend.calls) == ["dir", "log"]


def test_timer_runs_only_while_visible(window: SettingsWindow) -> None:
    assert not window._timer.isActive()
    window.show_and_raise()
    assert window._timer.isActive()
    window.hide()
    assert not window._timer.isActive()


def test_close_only_hides(window: SettingsWindow) -> None:
    window.show_and_raise()
    assert window.isVisible()
    event = QCloseEvent()
    window.closeEvent(event)
    assert not event.isAccepted()
    assert not window.isVisible()
    window.show_and_raise()
    assert window.isVisible()


def test_profiles_table_and_search(window: SettingsWindow) -> None:
    assert window._profile_table.rowCount() == 3
    window._search.setText("edge")
    assert window._profile_table.rowCount() == 1
    window._search.setText("github")  # 站点规则
    assert window._profile_table.rowCount() == 1
    window._search.setText("wechat.execlass")  # 窗口类
    assert window._profile_table.rowCount() == 1
    window._search.setText("不存在")
    assert window._profile_table.rowCount() == 0
    assert not window._profiles_page.empty_state.isHidden()
    assert "没有匹配" in window._empty_label.text()
    window._search.setText("")
    assert window._profile_table.rowCount() == 3
    assert window._profiles_page.empty_state.isHidden()


def test_profiles_source_filter(window: SettingsWindow) -> None:
    window._profiles_page.source_filter.set_current("manual", animate=False)
    assert window._profile_table.rowCount() == 1
    assert window._profile_table.item(0, 0).text() == "WeChat.exe"
    window._profiles_page.source_filter.set_current("auto", animate=False)
    assert window._profile_table.rowCount() == 2
    window._profiles_page.source_filter.set_current("all", animate=False)
    assert window._profile_table.rowCount() == 3


def test_filter_profiles_pure() -> None:
    items = [_profile("a.exe", "github"), _profile("b.exe", None, source=ProfileSource.MANUAL)]
    assert [i for i, _p in filter_profiles(items, "")] == [0, 1]
    assert [i for i, _p in filter_profiles(items, "GITHUB")] == [0]
    assert [i for i, _p in filter_profiles(items, "", "manual")] == [1]
    assert filter_profiles(items, "a.exe", "manual") == []


def test_split_message() -> None:
    assert split_message(MSG_EMPTY_ALL)[0] == "还没有记住任何应用的尺寸"
    assert split_message(MSG_EMPTY_FILTERED) == ("没有匹配的结果", "换个关键词试试。")
    assert split_message("单句") == ("单句", "")


def test_empty_profiles_hint(qapp: QApplication, backend: FakeBackend) -> None:
    backend.profiles.clear()
    win = SettingsWindow(backend, backdrop=False)
    assert win._profile_table.rowCount() == 0
    assert "还没有记住" in win._empty_label.text()
    assert not win._reprobe_btn.isEnabled()
    assert win._profiles_page.detail_card.isHidden()  # 没有配置时不显示详情卡


def test_size_sort_is_numeric(window: SettingsWindow) -> None:
    table = window._profile_table
    table.sortByColumn(COL_SIZE, Qt.SortOrder.AscendingOrder)
    sizes = [table.item(r, COL_SIZE).text() for r in range(table.rowCount())]
    assert sizes == ["900×700", "1300×900", "1500×1000"]


def test_detail_follows_selection(window: SettingsWindow) -> None:
    page = window._profiles_page
    assert not page.detail_placeholder.isHidden()
    _select_row(window, "msedge.exe")
    assert page.detail_placeholder.isHidden()
    assert page.detail_name.text() == "msedge.exe"
    assert page.detail_values["rule"].text() == "github.com"
    assert page.preview_caption.text().startswith("1300×900 · 占屏")
    assert page.detail_source.property("tone") == "neutral"
    _select_row(window, "WeChat.exe")
    assert page.detail_source.text() == "手动"
    assert page.detail_source.property("tone") == "accent"


def test_selection_kept_after_refresh(window: SettingsWindow) -> None:
    _select_row(window, "Code.exe")
    window.refresh_profiles()
    profile = window._selected_profile()
    assert profile is not None and profile.key.process_name == "Code.exe"


def test_selection_follows_profile_when_list_changes(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    """列表前面多了一条：选中项要按“配置”找回，而不是按旧下标错认成别的行。"""
    _select_row(window, "Code.exe")
    backend.profiles.insert(0, _profile("notepad.exe"))
    window.refresh_profiles()
    profile = window._selected_profile()
    assert profile is not None and profile.key.process_name == "Code.exe"
    # 选中项被删掉后不应该“滑”到邻居身上
    backend.profiles = [p for p in backend.profiles if p.key.process_name != "Code.exe"]
    window.refresh_profiles()
    assert window._selected_profile() is None


def test_fast_page_switch_does_not_touch_deleted_effect(
    qapp: QApplication, backend: FakeBackend
) -> None:
    """淡入动画没结束就切页再切回来：旧动画必须被收尾，不能去操作已销毁的效果对象。"""
    win = SettingsWindow(backend, backdrop=False)
    win.show()
    for key in ("profiles", "rules", "profiles", "general", "profiles"):
        win.navigate(key)
    for _ in range(5):
        qapp.processEvents()
    win._finish_fade()
    assert win._stack.currentWidget().graphicsEffect() is None
    win.hide()
    win.deleteLater()


def test_buttons_follow_selection(window: SettingsWindow) -> None:
    assert not window._delete_btn.isEnabled()
    _select_row(window, "msedge.exe")
    assert window._delete_btn.isEnabled()
    assert window._reprobe_btn.isEnabled()


def test_reprobe_feedback(window: SettingsWindow, backend: FakeBackend) -> None:
    _select_row(window, "Code.exe")
    backend.reprobe_result = False
    window._reprobe_btn.click()
    assert window._status_bar.text() == MSG_NO_WINDOW
    backend.reprobe_result = True
    window._reprobe_btn.click()
    assert window._status_bar.text() != MSG_NO_WINDOW


def test_delete_confirm_yes_and_no(
    window: SettingsWindow, backend: FakeBackend, monkeypatch: pytest.MonkeyPatch
) -> None:
    _select_row(window, "WeChat.exe")
    asked: list[tuple[Any, ...]] = []

    def no(*args: Any, **kwargs: Any) -> bool:
        asked.append((args, kwargs))
        return False

    monkeypatch.setattr(ConfirmDialog, "ask", staticmethod(no))
    window._delete_btn.click()
    assert backend.deleted == []
    assert window._profile_table.rowCount() == 3
    assert asked and asked[0][1].get("danger") is True
    assert "WeChat.exe" in asked[0][0][2]

    monkeypatch.setattr(ConfirmDialog, "ask", staticmethod(lambda *a, **k: True))
    window._delete_btn.click()
    assert [p.key.process_name for p in backend.deleted] == ["WeChat.exe"]
    assert window._profile_table.rowCount() == 2


def test_hotkey_edits_loaded(window: SettingsWindow) -> None:
    combos = {n: pf.sequence_to_combo(e.keySequence()) for n, e in window._hotkey_edits.items()}
    assert combos == DEFAULT_HOTKEYS


def test_hotkey_validation(window: SettingsWindow) -> None:
    assert window.validate_hotkeys()
    # 重复
    window._hotkey_edits["save"].setKeySequence(pf.combo_to_sequence("Ctrl+Alt+F"))
    assert not window.validate_hotkeys()
    assert "重复" in window._hotkey_errors["save"].text()
    assert not window._hotkey_errors["save"].isHidden()
    # 无修饰键
    window._hotkey_edits["save"].setKeySequence(pf.combo_to_sequence("F"))
    assert not window.validate_hotkeys()
    assert "修饰键" in window._hotkey_errors["save"].text()
    # 空
    window._hotkey_edits["save"].setKeySequence(pf.combo_to_sequence(""))
    assert not window.validate_hotkeys()
    # 恢复正常
    window._hotkey_edits["save"].setKeySequence(pf.combo_to_sequence("Ctrl+Alt+S"))
    assert window.validate_hotkeys()
    assert window._hotkey_errors["save"].isHidden()


def _activate_recording_window(window: SettingsWindow) -> None:
    window.show()
    window.navigate("general", animate=False)
    window.activateWindow()
    QApplication.processEvents()


def test_hotkey_card_caps_and_recording(window: SettingsWindow) -> None:
    _activate_recording_window(window)
    card = window._general.hotkey_cards["fit"]
    assert card.caps.combo == "Ctrl+Alt+F"
    assert card.edit.isHidden()
    card.change_btn.click()
    assert not card.edit.isHidden()
    assert card.caps.isHidden()
    assert not card.change_btn.isEnabled()
    card.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+G"))
    assert card.caps.combo == "Ctrl+Alt+F"
    card.accept_btn.click()
    assert card.caps.combo == "Ctrl+Alt+G"
    card.stop_recording()
    assert card.edit.isHidden() and not card.caps.isHidden()
    assert card.change_btn.isEnabled()


def test_hotkey_card_badges(window: SettingsWindow) -> None:
    cards = window._general.hotkey_cards
    assert cards["fit"].badge.text() == "已注册"
    assert cards["fit"].badge.property("tone") == "success"
    assert cards["undo"].badge.text() == "注册失败"
    assert cards["undo"].badge.property("tone") == "critical"
    assert cards["save"].badge.isHidden()  # 后端没报这个热键的状态
    cards["fit"].set_combo("Ctrl+Alt+G")
    window._general.refresh_badges()
    assert cards["fit"].badge.text() == "未应用"


def test_ratio_enabled_only_for_ratio_style(window: SettingsWindow) -> None:
    rules = window._rules
    rules.style_cards["aspect"].click()
    assert rules.height_style() == "aspect"
    assert not window._ratio_spin.isEnabled()
    rules.style_cards["ratio"].click()
    assert rules.height_style() == "ratio"
    assert rules.style_cards["ratio"].isChecked()
    assert not rules.style_cards["aspect"].isChecked()  # 单选
    assert window._ratio_spin.isEnabled()
    assert window._ratio_spin.singleStep() == pytest.approx(0.05)


def test_site_rules_table_filter(window: SettingsWindow) -> None:
    from wm.sites import ALL_RULES

    rules = window._rules
    table = rules.rules_table
    assert table.rowCount() == len(ALL_RULES)
    rules.rule_search.setText("bili")
    assert [table.item(r, 0).text() for r in range(table.rowCount())] == [
        "bilibili-video",
        "bilibili",
    ]
    rules.rule_search.setText("")
    rules.kind_combo.setCurrentIndex(rules.kind_combo.findData("video"))
    assert table.rowCount() == 2
    assert table.item(0, 4).text() == "随宽度插值"
    assert table.item(0, 3).data(Qt.ItemDataRole.UserRole) == (1400, 1600, 2270)
    rules.rule_search.setText("github")
    assert table.isHidden()
    assert not rules.rules_empty.isHidden()


def test_filter_rules_pure() -> None:
    from wm.sites import ALL_RULES

    assert len(filter_rules(ALL_RULES, "")) == len(ALL_RULES)
    assert [r.site_id for r in filter_rules(ALL_RULES, "", "code")] == ["github"]
    assert [r.site_id for r in filter_rules(ALL_RULES, "信息流")] == ["x", "weibo"]
    assert filter_rules(ALL_RULES, "zzz") == []


# ---------------------------------------------------------------- 脏标记


def test_autostart_is_not_dirty(window: SettingsWindow) -> None:
    window._autostart_check.setChecked(True)  # 即时生效，不算“未应用”
    assert not window.has_unapplied_changes


def test_reset_single_hotkey(window: SettingsWindow) -> None:
    window._hotkey_edits["fit"].setKeySequence(pf.combo_to_sequence("Ctrl+Shift+G"))
    window._reset_hotkey("fit")
    assert pf.sequence_to_combo(window._hotkey_edits["fit"].keySequence()) == "Ctrl+Alt+F"


def test_autostart_success_and_rollback(window: SettingsWindow, backend: FakeBackend) -> None:
    window._autostart_check.setChecked(True)
    assert backend.autostart_calls == [True]
    assert window._autostart_check.isChecked()

    backend.autostart_ok = False
    window._autostart_check.setChecked(False)
    assert backend.autostart_calls == [True, False]
    assert window._autostart_check.isChecked()  # 回滚
    assert "开机自启" in window._status_bar.text()


def test_show_and_raise_makes_window_visible(window: SettingsWindow) -> None:
    # 不在 offscreen 下真的最小化窗口：该平台插件上 setWindowState 会随机崩溃
    window.show_and_raise()
    assert not window.isMinimized()
    assert window.isVisible()


def test_shift_only_hotkey_is_rejected(window: SettingsWindow) -> None:
    from PySide6.QtGui import QKeySequence

    window._hotkey_edits["fit"].setKeySequence(QKeySequence("Shift+F"))
    assert window.validate_hotkeys() is False


# ---------------------------------------------------------------- 响应式


@pytest.mark.parametrize(
    ("width", "tier"),
    [
        (2560, "wide"),
        (BREAK_WIDE, "wide"),
        (BREAK_WIDE - 1, "medium"),
        (BREAK_MEDIUM, "medium"),
        (BREAK_MEDIUM - 1, "narrow"),
        (640, "narrow"),
        (0, "narrow"),
    ],
)
def test_layout_tier(width: int, tier: str) -> None:
    assert layout_tier(width) == tier


def test_tier_helpers() -> None:
    assert [grid_columns(t) for t in ("wide", "medium", "narrow")] == [3, 2, 1]
    assert grid_columns("narrow", narrow=2) == 2
    assert [nav_compact(t) for t in ("wide", "medium", "narrow")] == [False, True, True]
    assert master_detail_side_by_side("wide")
    assert not master_detail_side_by_side("medium")


def _kpi_columns(win: SettingsWindow) -> int:
    grid = win._overview._kpi_grid
    cols = {grid.getItemPosition(grid.indexOf(card))[1] for card in win._overview._kpis}
    return len(cols)


def test_resize_switches_layout(window: SettingsWindow) -> None:
    from PySide6.QtWidgets import QBoxLayout

    from wm.ui.tokens import SIZE

    page = window._profiles_page
    assert window.layout_tier == "wide"
    assert window._nav.width() == SIZE["nav_width"] and not window._nav.compact
    assert _kpi_columns(window) == 3
    assert page._split.direction() == QBoxLayout.Direction.LeftToRight

    _resize(window, 900)
    assert window.layout_tier == "medium"
    assert window._nav.compact and window._nav.width() == SIZE["nav_width_compact"]
    nav_btn = window._nav.button("profiles")
    assert nav_btn.compact and nav_btn.toolTip() == "配置库"
    assert _kpi_columns(window) == 2
    assert page._split.direction() == QBoxLayout.Direction.TopToBottom

    _resize(window, 700)
    assert window.layout_tier == "narrow"
    assert _kpi_columns(window) == 1
    assert window._records_table.isColumnHidden(5)  # 窄窗口隐藏“步数”
    assert window._general.hotkey_cards["fit"].change_btn.isHidden()
    assert not window._general.hotkey_cards["fit"].change_icon_btn.isHidden()
    assert window._rules.rules_table.isColumnHidden(3)  # 宽度条

    _resize(window, 1200)
    assert window.layout_tier == "wide"
    assert not window._nav.compact and nav_btn.toolTip() == ""
    assert _kpi_columns(window) == 3
    assert not window._records_table.isColumnHidden(5)


def test_no_horizontal_overflow_at_min_width(window: SettingsWindow) -> None:
    """最小宽度下每一页的内容都不比可视宽度更宽（没有被裁掉的控件）。"""
    window.resize(640, 480)
    window.show()
    QApplication.processEvents()
    for key, page in window._pages.items():
        window.navigate(key, animate=False)
        QApplication.processEvents()
        inner = page.widget()
        assert inner.minimumSizeHint().width() <= page.viewport().width(), key
    window.hide()


# ---------------------------------------------------------------- 确认对话框


def test_confirm_dialog_buttons(qapp: QApplication) -> None:
    danger = ConfirmDialog("删除？", "说明文字", "删除", danger=True)
    assert danger.title_label.text() == "删除？"
    assert danger.title_label.property("role") == "subtitle"
    assert danger.confirm_button.property("variant") == "danger"
    assert danger.cancel_button.isDefault() and not danger.confirm_button.isDefault()
    normal = ConfirmDialog("覆盖？", "", "覆盖", danger=False)
    assert normal.confirm_button.property("variant") == "primary"
    assert normal.confirm_button.isDefault()
    assert normal.message_label.isHidden()

    danger.confirm_button.click()
    assert danger.result() == QDialog.DialogCode.Accepted
    normal.cancel_button.click()
    assert normal.result() == QDialog.DialogCode.Rejected


@pytest.mark.parametrize("accept", [True, False])
def test_confirm_dialog_ask(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch, accept: bool
) -> None:
    code = QDialog.DialogCode.Accepted if accept else QDialog.DialogCode.Rejected
    monkeypatch.setattr(ConfirmDialog, "exec", lambda self: code)
    assert ConfirmDialog.ask(None, "标题", "正文", "确定", danger=False) is accept


# ---------------------------------------------------------------- 图库


def test_gallery_screens_build(qapp: QApplication) -> None:
    screens = gallery_screens()
    assert set(screens) == {
        "settings-danger",
        "settings-hold-confirm",
        "settings-overview",
        "settings-profiles",
        "settings-rules",
        "settings-general",
        "settings-hotkey-conflict",
        "settings-empty",
        "settings-narrow",
    }
    narrow = screens["settings-narrow"]()
    assert isinstance(narrow, SettingsWindow)
    assert narrow.width() == 720 and narrow.layout_tier == "narrow"
    profiles = screens["settings-profiles"]()
    assert isinstance(profiles, SettingsWindow)
    assert profiles.current_page_key() == "profiles"
    assert profiles._profile_table.rowCount() == 8
    assert profiles._selected_profile() is not None


def test_video_hint_toggle_round_trips(window: Any, backend: FakeBackend) -> None:
    assert window._video_hint_check.isChecked()
    window._video_hint_check.setChecked(False)
    assert window.collect_settings().video_hint_enabled is False


def test_recording_cancel_and_hide_restore(window: SettingsWindow, backend: FakeBackend) -> None:
    _activate_recording_window(window)
    window.show()
    window.navigate("general", animate=False)
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    assert backend.calls[-1] == "suspend"
    card.edit.finish(cancel=True)
    assert backend.calls[-1] == "resume"
    card.start_recording()
    window._general.hide()
    assert backend.calls[-1] == "resume"


@pytest.mark.parametrize("result", ["ok", "invalid", "external", "internal", "error"])
def test_recording_probe_states(window: SettingsWindow, backend: FakeBackend, result: str) -> None:
    _activate_recording_window(window)
    from wm.status import HotkeyProbe

    backend.probe_combo = lambda _combo, **_kwargs: HotkeyProbe(result)
    backend.suggest_alternatives = lambda _combo, **_kwargs: ["Ctrl+Alt+H"]
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    card.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+Z"))
    assert backend.calls[-1] == "resume"
    assert card.accept_btn.isHidden() != (result == "ok")
    assert card.swap_btn.isHidden() != (result == "internal")
    if result == "external":
        assert "Windows 不告诉我们是谁" in card.error_label.text()
        backend.probe_combo = lambda _combo, **_kwargs: HotkeyProbe.OK
        card.suggestion_btns[0].click()
        assert card.combo() == "Ctrl+Alt+H"
    if result == "internal":
        assert "撤销上一步" in card.error_label.text()
        card.swap_btn.click()
        assert card.combo() == "Ctrl+Alt+Z"
        assert window._general.hotkey_cards["undo"].combo() == "Ctrl+Alt+F"


def test_reset_all_only_hotkeys(window: SettingsWindow, backend: FakeBackend) -> None:
    from dataclasses import replace

    backend.settings = replace(
        backend.settings,
        custom_ratio=1.9,
        hotkeys={**backend.settings.hotkeys, "fit": "Ctrl+Alt+G"},
    )
    window._ratio_spin.setValue(1.9)
    window._reset_all_hotkeys()
    assert backend.settings.hotkeys == DEFAULT_HOTKEYS
    assert backend.settings.custom_ratio == 1.9


def test_migration_notice_consumed(window: SettingsWindow, backend: FakeBackend) -> None:
    from dataclasses import replace

    backend.settings = replace(backend.settings, hotkey_migration_notice=True)
    window._base_settings = backend.settings
    window.navigate("general", animate=False)
    assert not window._general.migration_notice.isHidden()
    assert backend.applied[-1].hotkey_migration_notice is False
    count = len(backend.applied)
    window.navigate("overview", animate=False)
    window.navigate("general", animate=False)
    assert window._general.migration_notice.isHidden()
    assert len(backend.applied) == count


def test_migration_notice_save_failure_is_visible_and_retryable(
    window: SettingsWindow, backend: FakeBackend, monkeypatch: pytest.MonkeyPatch
) -> None:
    from dataclasses import replace

    backend.settings = replace(backend.settings, hotkey_migration_notice=True)
    window._base_settings = backend.settings

    def fail(_settings: Settings) -> list[str]:
        raise OSError("disk full")

    monkeypatch.setattr(backend, "apply_settings", fail)
    window._show_migration_notice()
    assert window._base_settings.hotkey_migration_notice
    assert "保存提示状态失败" in window._status_bar.text()
    assert not window._general.migration_notice.isHidden()


def test_recording_exception_recovers(window: SettingsWindow, backend: FakeBackend) -> None:
    _activate_recording_window(window)

    def fail(_combo: str, **_kwargs: object) -> object:
        raise RuntimeError("probe failed")

    backend.probe_combo = fail
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    card.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+G"))
    assert backend.calls[-1] == "resume"
    assert "检测快捷键失败" in card.error_label.text()


def test_recording_escape_recovers(window: SettingsWindow, backend: FakeBackend) -> None:
    _activate_recording_window(window)
    from PySide6.QtTest import QTest

    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    QTest.keyClick(card.edit, Qt.Key.Key_Escape)
    assert backend.calls[-1] == "resume"
    assert card.combo() == "Ctrl+Alt+F"


def test_recording_with_real_qt_key_events(window: SettingsWindow, backend: FakeBackend) -> None:
    _activate_recording_window(window)
    from PySide6.QtTest import QTest

    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    QTest.keyClick(
        card.edit,
        Qt.Key.Key_G,
        Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.AltModifier,
    )
    assert card._candidate == "Ctrl+Alt+G"
    assert not card.accept_btn.isHidden()
    assert backend.calls[-1] == "resume"


def test_recording_focus_loss_restores(window: SettingsWindow, backend: FakeBackend) -> None:
    _activate_recording_window(window)
    from PySide6.QtGui import QFocusEvent

    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    QApplication.sendEvent(card.edit, QFocusEvent(QEvent.Type.FocusOut))
    assert backend.calls[-1] == "resume"
    assert card.combo() == "Ctrl+Alt+F"


def test_recording_window_close_restores(window: SettingsWindow, backend: FakeBackend) -> None:
    _activate_recording_window(window)
    window.show()
    window.navigate("general", animate=False)
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    window.close()
    assert backend.calls[-1] == "resume"


def test_starting_another_recorder_restores_before_new_suspend(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    _activate_recording_window(window)
    first = window._general.hotkey_cards["fit"]
    second = window._general.hotkey_cards["undo"]
    first.start_recording()
    second.start_recording()
    assert backend.calls[-3:] == ["suspend", "resume", "suspend"]
    assert not first.edit._recording
    assert second.edit._recording
    second.edit.finish(cancel=True)


def test_reset_rejects_conflict_with_unapplied_draft(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    from dataclasses import replace

    backend.settings = replace(
        backend.settings, hotkeys={**backend.settings.hotkeys, "fit": "Ctrl+Alt+G"}
    )
    window._general.hotkey_cards["fit"].set_combo("Ctrl+Alt+G")
    window._general.hotkey_cards["save"].set_combo("Ctrl+Alt+F")
    window._reset_hotkey("fit")
    assert backend.settings.hotkeys["fit"] == "Ctrl+Alt+G"
    assert window._general.hotkey_cards["fit"].combo() == "Ctrl+Alt+G"
    assert "冲突" in window._status_bar.text()


@pytest.mark.parametrize("operation", ["single", "all"])
def test_actions_finish_recording_before_updating_settings(
    window: SettingsWindow, backend: FakeBackend, operation: str
) -> None:
    _activate_recording_window(window)
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    calls = {
        "single": lambda: window._reset_hotkey("fit"),
        "all": window._reset_all_hotkeys,
    }
    calls[operation]()
    assert not card.edit._recording
    assert backend.calls[-1] == "resume"
    assert card.combo() == DEFAULT_HOTKEYS["fit"]


def test_confirm_rechecks_candidate_after_other_draft_changes(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    _activate_recording_window(window)
    from wm.status import HotkeyProbe

    def probe(combo: str, *, ignore: str | None = None, **_kwargs: object) -> HotkeyProbe:
        for name, value in window._draft_hotkeys().items():
            if name != ignore and value == combo:
                return HotkeyProbe.INTERNAL
        return HotkeyProbe.OK

    backend.probe_combo = probe
    fit = window._general.hotkey_cards["fit"]
    save = window._general.hotkey_cards["save"]
    fit.start_recording()
    fit.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+G"))
    save.start_recording()
    save.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+G"))
    save.accept_btn.click()
    fit.accept_btn.click()
    assert fit.combo() == "Ctrl+Alt+F"
    assert save.combo() == "Ctrl+Alt+G"
    assert "重新录制" in fit.error_label.text()


def test_swap_finishes_other_active_recorder(window: SettingsWindow, backend: FakeBackend) -> None:
    _activate_recording_window(window)
    fit = window._general.hotkey_cards["fit"]
    undo = window._general.hotkey_cards["undo"]
    undo.start_recording()
    window._swap_hotkey("fit", "Ctrl+Alt+Z")
    assert backend.calls[-1] == "resume"
    assert not undo.edit._recording
    assert fit.combo() == "Ctrl+Alt+Z"
    assert undo.combo() == "Ctrl+Alt+F"
    undo.edit.finish(cancel=True)
    assert undo.combo() == "Ctrl+Alt+F"


def test_accept_finishes_other_active_recorder(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    _activate_recording_window(window)
    fit = window._general.hotkey_cards["fit"]
    undo = window._general.hotkey_cards["undo"]
    fit.start_recording()
    fit.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+G"))
    undo.start_recording()
    fit.accept_btn.click()
    assert backend.calls[-1] == "resume"
    assert not undo.edit._recording
    assert fit.combo() == "Ctrl+Alt+G"


def test_background_invoke_restores_hotkeys(window: SettingsWindow, backend: FakeBackend) -> None:
    from PySide6.QtWidgets import QWidget

    _activate_recording_window(window)
    other = QWidget()
    other.show()
    other.activateWindow()
    QApplication.processEvents()
    try:
        card = window._general.hotkey_cards["fit"]
        card.change_btn.click()
        assert backend.calls[-2:] == ["suspend", "resume"]
        assert not card.edit._recording
        assert card.edit.isHidden()
        assert "焦点" in window._status_bar.text()
    finally:
        other.close()


@pytest.mark.parametrize("ending", ["escape", "focus", "hide"])
def test_cancel_after_modifier_does_not_mark_dirty(window: SettingsWindow, ending: str) -> None:
    from PySide6.QtGui import QFocusEvent
    from PySide6.QtTest import QTest

    _activate_recording_window(window)
    card = window._general.hotkey_cards["fit"]
    assert not window.has_unapplied_changes
    card.start_recording()
    QTest.keyPress(card.edit, Qt.Key.Key_Control)
    if ending == "escape":
        QTest.keyRelease(card.edit, Qt.Key.Key_Control)
        QTest.keyClick(card.edit, Qt.Key.Key_Escape)
    elif ending == "focus":
        QApplication.sendEvent(card.edit, QFocusEvent(QEvent.Type.FocusOut))
    else:
        card.edit.hide()
    assert not window.has_unapplied_changes
    assert card.combo() == DEFAULT_HOTKEYS["fit"]


def test_altgr_does_not_pollute_next_shortcut(window: SettingsWindow) -> None:
    from PySide6.QtTest import QTest

    _activate_recording_window(window)
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    QTest.keyPress(card.edit, Qt.Key.Key_AltGr)
    QTest.keyRelease(card.edit, Qt.Key.Key_AltGr)
    QTest.keyClick(
        card.edit,
        Qt.Key.Key_G,
        Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.AltModifier,
    )
    assert card._candidate == "Ctrl+Alt+G"


def test_modified_escape_is_probed(window: SettingsWindow, backend: FakeBackend) -> None:
    from PySide6.QtTest import QTest

    from wm.status import HotkeyProbe

    _activate_recording_window(window)
    observed: list[str] = []

    def probe(combo: str, **_kwargs: object) -> HotkeyProbe:
        observed.append(combo)
        return HotkeyProbe.INVALID

    backend.probe_combo = probe
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    QTest.keyClick(card.edit, Qt.Key.Key_Escape, Qt.KeyboardModifier.ControlModifier)
    assert observed == ["Ctrl+Esc"]
    assert "无效" in card.error_label.text()


@pytest.mark.parametrize("operation", ["single", "all", "swap", "load"])
def test_operations_discard_pending_candidate(window: SettingsWindow, operation: str) -> None:
    _activate_recording_window(window)
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    card.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+G"))
    assert card._candidate
    actions = {
        "single": lambda: window._reset_hotkey("fit"),
        "all": window._reset_all_hotkeys,
        "swap": lambda: window._swap_hotkey("undo", "Ctrl+Alt+F"),
        "load": lambda: window._load_settings_into_widgets(Settings()),
    }
    actions[operation]()
    assert not card._candidate
    assert card.accept_btn.isHidden()
    assert card.swap_btn.isHidden()
    assert all(button.isHidden() for button in card.suggestion_btns)


def test_confirming_original_combo_stays_clean(window: SettingsWindow) -> None:
    _activate_recording_window(window)
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    card.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+F"))
    card.edit.sequenceCaptured.emit()
    assert card._candidate == "Ctrl+Alt+F"
    card.accept_candidate()
    assert not window.has_unapplied_changes


def test_reset_compares_normalized_saved_hotkeys(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    from dataclasses import replace

    backend.settings = replace(
        backend.settings, hotkeys={**backend.settings.hotkeys, "save": "ctrl+alt+s"}
    )
    window._load_settings_into_widgets(backend.settings)
    window._reset_hotkey("fit")
    assert not window.has_unapplied_changes


def test_reset_preserves_other_unapplied_changes(window: SettingsWindow) -> None:
    window._timeout_spin.setValue(20)
    window._reset_hotkey("fit")
    assert window._backend.get_settings().toast_timeout_s == 20


@pytest.mark.parametrize("raises", [False, True])
def test_background_recording_preserves_resume_failure(
    window: SettingsWindow, backend: FakeBackend, monkeypatch: pytest.MonkeyPatch, raises: bool
) -> None:
    from PySide6.QtWidgets import QWidget

    _activate_recording_window(window)

    def resume() -> list[str]:
        if raises:
            raise OSError("resume failed")
        return ["fit"]

    monkeypatch.setattr(backend, "resume_after_recording", resume)
    other = QWidget()
    other.show()
    other.activateWindow()
    QApplication.processEvents()
    try:
        window._general.hotkey_cards["fit"].change_btn.click()
        assert "恢复快捷键失败" in window._status_bar.text()
        assert ("重新启动" if raises else "fit") in window._status_bar.text()
    finally:
        other.close()


def test_rejected_reset_clears_candidate_description(window: SettingsWindow) -> None:
    _activate_recording_window(window)
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    card.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+K"))
    assert "请确认" in card.error_label.text()
    window._general.hotkey_cards["save"].set_combo("Ctrl+Alt+Z")
    window._reset_hotkey("undo")
    assert "冲突" in window._status_bar.text()
    assert not card._candidate
    assert not card.error_label.text()


def test_external_hotkey_capture_hint(window: SettingsWindow) -> None:
    from PySide6.QtWidgets import QLabel

    texts = [label.text() for label in window._general.findChildren(QLabel)]
    assert any("若按下后直接触发了其他软件" in text for text in texts)


def test_collect_settings_keeps_runtime_capsule_changes(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    """回归：打开设置页后用托盘 / 拖动改了边缘条，点“应用”不能用旧快照把它们回滚。"""
    backend.settings.floating_capsule_enabled = True
    backend.settings.floating_capsule_edge = "left"
    backend.settings.floating_capsule_y_ratio = 0.3
    collected = window.collect_settings()
    assert collected.floating_capsule_enabled is True
    assert collected.floating_capsule_edge == "left"
    assert collected.floating_capsule_y_ratio == 0.3


def test_autosave_debounces_and_reports_saved(window: SettingsWindow, backend: FakeBackend) -> None:
    from PySide6.QtTest import QTest

    window._timeout_spin.setValue(20)
    window._timeout_spin.setValue(21)
    assert not backend.applied
    QTest.qWait(450)
    assert len(backend.applied) == 1
    assert backend.settings.toast_timeout_s == 21
    assert window._status_bar.text() == "已保存"


def test_autosave_failure_and_close_warning(
    window: SettingsWindow, backend: FakeBackend, monkeypatch: Any
) -> None:
    backend.apply_result = ["fit"]
    window._timeout_spin.setValue(20)
    assert not window._autosave.flush()
    assert "保存失败" in window._status_bar.text()
    calls = []
    monkeypatch.setattr(ConfirmDialog, "ask", lambda *a, **kw: calls.append(a) or False)
    event = QCloseEvent()
    window.closeEvent(event)
    assert len(calls) == 1
    assert window._autosave.has_pending_or_failed


def test_hotkey_failure_restores_value_and_error(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    backend.apply_result = ["fit"]
    original = window._general.hotkey_cards["fit"].combo()
    window._general.hotkey_cards["fit"].set_combo("Ctrl+Shift+G")
    window._on_hotkey_changed("fit")
    assert window._general.hotkey_cards["fit"].combo() == original
    assert "失败" in window._general.hotkey_cards["fit"].error_label.text()
    assert "保存失败" in window._status_bar.text()


def test_hold_confirmation_and_cancel_focus(qapp: QApplication) -> None:
    dialog = ConfirmDialog("确认", "不可撤销", "清除", hold=True)
    dialog.show()
    qapp.processEvents()
    assert dialog.cancel_button.hasFocus()
    dialog._press_hold()
    dialog._hold._started -= dialog._hold.duration
    dialog._tick_hold()
    assert dialog.result() == QDialog.DialogCode.Accepted
    dialog.deleteLater()


def test_danger_actions_confirm_and_execute(window: SettingsWindow, monkeypatch: Any) -> None:
    from wm.ui.danger import DangerAction, DangerInfo

    calls = []
    window._backend.describe_danger = lambda action: DangerInfo(
        action, "标题", "影响 2 项", 2, "确认"
    )
    window._backend.execute_danger = calls.append
    monkeypatch.setattr(ConfirmDialog, "ask", lambda *a, **kw: kw.get("hold") is True)
    for action in DangerAction:
        window._run_danger(action)
    assert calls == list(DangerAction)


def test_danger_failure_and_privacy(window: SettingsWindow, monkeypatch: Any) -> None:
    from wm.ui.danger import DangerAction, DangerError, DangerInfo

    window._backend.describe_danger = lambda action: DangerInfo(
        action, "标题", "影响 2 项", 2, "确认"
    )

    def fail(action: Any) -> None:
        raise DangerError("已回滚")

    window._backend.execute_danger = fail
    monkeypatch.setattr(ConfirmDialog, "ask", lambda *a, **kw: True)
    window._run_danger(DangerAction.CLEAR_LEARNING)
    assert "已回滚" in window._status_bar.text()
    assert window._general.retention.accessibleName() == "学习数据保留期"
    window._general.retention.set_current("30", animate=False)
    assert window.collect_settings().learning_retention_days == 30


def test_hold_keyboard_and_release_on_native_qt(qapp: QApplication) -> None:
    from PySide6.QtTest import QTest

    dialog = ConfirmDialog("确认操作", "此操作无法撤销", "清除", hold=True)
    dialog.show()
    dialog.activateWindow()
    qapp.processEvents()
    assert dialog.cancel_button.hasFocus()
    dialog.confirm_button.setFocus()
    QTest.keyPress(dialog.confirm_button, Qt.Key.Key_Space)
    QTest.qWait(250)
    QTest.keyRelease(dialog.confirm_button, Qt.Key.Key_Space)
    assert dialog.result() == QDialog.DialogCode.Rejected
    assert dialog.progress.value() == 0
    QTest.keyPress(dialog.confirm_button, Qt.Key.Key_Space)
    QTest.qWait(2200)
    assert dialog.result() == QDialog.DialogCode.Accepted
    dialog.deleteLater()


def test_native_isolated_danger_flow(qapp: QApplication, tmp_path: Any) -> None:
    from PySide6.QtCore import QTimer
    from PySide6.QtTest import QTest

    from wm.app_panel import AppPanelBackend
    from wm.learn import Learner
    from wm.settings import load_settings
    from wm.status import ProbeHistory
    from wm.store import ProfileStore
    from wm.ui.danger import DangerAction

    settings_path = tmp_path / "settings.json"
    store = ProfileStore(str(tmp_path / "profiles.db"))
    learner = Learner(tmp_path / "learn.db")
    applied = []
    backend = AppPanelBackend(
        store=store,
        history=ProbeHistory(),
        settings=Settings(),
        db_path=str(tmp_path / "profiles.db"),
        log_path=tmp_path / "awm.log",
        settings_path=settings_path,
        hotkey_status=lambda: [],
        is_paused=lambda: False,
        is_probing=lambda: False,
        set_paused=lambda _v: None,
        apply_settings=lambda value: applied.append(value) or [],
        list_windows=lambda: [],
        start_reprobe=lambda _w: False,
        get_learner=lambda: learner,
    )
    window = SettingsWindow(backend, backdrop=False)
    window.show()
    try:
        window._timeout_spin.setValue(20)
        QTest.qWait(500)
        assert load_settings(settings_path).toast_timeout_s == 20
        assert applied[-1].toast_timeout_s == 20
        original = backend.get_settings().hotkeys["fit"]
        backend._apply = lambda _value: ["fit"]
        window._general.hotkey_cards["fit"].set_combo("Ctrl+Shift+G")
        window._on_hotkey_changed("fit")
        assert window._general.hotkey_cards["fit"].combo() == original
        assert "失败" in window._general.hotkey_cards["fit"].error_label.text()
        assert load_settings(settings_path).hotkeys["fit"] == original
        backend._apply = lambda value: applied.append(value) or []
        for action in DangerAction:
            store.put(_profile("isolated.exe"))

            def press() -> None:
                dialog = QApplication.activeModalWidget()
                assert isinstance(dialog, ConfirmDialog)
                assert dialog.cancel_button.hasFocus()
                dialog.confirm_button.setFocus()
                QTest.keyPress(dialog.confirm_button, Qt.Key.Key_Space)

            QTimer.singleShot(100, press)
            window._run_danger(action)
            if action is not DangerAction.RESET_SETTINGS:
                assert store.list_all() == []
        assert load_settings(settings_path) == Settings()
        applied[-1].floating_capsule_edge = "left"
        window._timeout_spin.setValue(18)
        assert window._autosave.flush()
        assert backend.get_settings().floating_capsule_edge == "left"
        assert load_settings(settings_path).floating_capsule_edge == "left"
    finally:
        window.hide()
        window.deleteLater()
        learner.close()
        store.close()


def test_pending_save_flushed_before_recording(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    from PySide6.QtTest import QTest

    _activate_recording_window(window)
    window._timeout_spin.setValue(20)
    card = window._general.hotkey_cards["fit"]
    card.start_recording()
    assert backend.applied[-1].toast_timeout_s == 20
    count = len(backend.applied)
    assert card.edit._recording
    QTest.qWait(500)
    assert len(backend.applied) == count
    card.edit.finish(cancel=True)


def test_capsule_state_merged_at_commit_and_retry(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    from dataclasses import replace

    window._timeout_spin.setValue(20)
    backend.settings = replace(
        backend.settings, floating_capsule_edge="left", floating_capsule_y_ratio=0.2
    )
    backend.apply_result = ["fit"]
    assert not window._autosave.flush()
    backend.settings = replace(
        backend.settings, floating_capsule_y_ratio=0.8, floating_capsule_enabled=False
    )
    backend.apply_result = []
    assert window._autosave.flush()
    assert backend.settings.floating_capsule_edge == "left"
    assert backend.settings.floating_capsule_y_ratio == 0.8
    assert not backend.settings.floating_capsule_enabled


def test_preset_failure_restores_choice_and_chinese_reason(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    backend.apply_result = ["fit"]
    window._general.keyboard_preset.set_current("compact_75", animate=False)
    assert not window._autosave.flush()
    assert window._general.keyboard_preset.current_key() == "standard"
    message = window._status_bar.text()
    assert message.count("保存失败") == 1
    assert "fit" not in message and "一键适配当前窗口" in message


def test_reset_failure_marks_real_failed_action(
    window: SettingsWindow, backend: FakeBackend
) -> None:
    backend.apply_result = ["undo"]
    window._reset_all_hotkeys()
    assert "失败" in window._general.hotkey_cards["undo"].error_label.text()
    assert not window._general.hotkey_cards["fit"].error_label.text()
    assert window._general.hotkey_cards["fit"].badge.text() == "已注册"


def test_hold_escape_cancels_immediately(qapp: QApplication) -> None:
    from PySide6.QtTest import QTest

    dialog = ConfirmDialog("确认", "不可撤销", "清除", hold=True)
    dialog.show()
    dialog.confirm_button.setFocus()
    QTest.keyPress(dialog.confirm_button, Qt.Key.Key_Space)
    assert dialog._hold.holding
    QTest.keyClick(dialog.confirm_button, Qt.Key.Key_Escape)
    assert not dialog.isVisible()
    assert not dialog._hold.holding and dialog.progress.value() == 0
    dialog.deleteLater()


def test_failed_flush_prevents_recording(window: SettingsWindow, backend: FakeBackend) -> None:
    _activate_recording_window(window)
    backend.apply_result = ["fit"]
    window._timeout_spin.setValue(20)
    window._general.hotkey_cards["fit"].start_recording()
    assert "suspend" not in backend.calls
    assert not window._general.hotkey_cards["fit"].edit._recording
    assert "一键适配当前窗口" in window._status_bar.text()


def test_inventory_dialog_has_one_button(qapp: QApplication) -> None:
    dialog = ConfirmDialog("清单", "本机数据", "关闭", danger=False, single=True)
    dialog.show()
    qapp.processEvents()
    assert dialog.cancel_button.isHidden()
    assert dialog.confirm_button.isVisible()
    dialog.deleteLater()


def test_demo_backend_danger_and_inventory_are_isolated() -> None:
    from wm.ui.danger import DangerAction
    from wm.ui.settings_window import _DemoBackend

    backend = _DemoBackend()
    assert backend.privacy_inventory() == []
    assert backend.describe_danger(DangerAction.CLEAR_LEARNING).affected_count == len(
        backend.profiles
    )
    backend.execute_danger(DangerAction.CLEAR_LEARNING)
    assert backend.profiles == []


def test_motion_settings_autosave_and_reload(window: SettingsWindow, backend: FakeBackend) -> None:
    window._general.motion_style.set_current("drafting", animate=False)
    window._general.motion_style_speed.set_current("lavish", animate=False)
    assert window._autosave.flush()
    assert backend.get_settings().motion_style == "drafting"
    assert backend.get_settings().motion_style_speed == "lavish"
    window._load_settings_into_widgets(backend.get_settings())
    assert window._general.motion_style.current_key() == "drafting"
    assert window._general.motion_style_speed.current_key() == "lavish"


def test_launch_animation_switch_autosaves(window: SettingsWindow, backend: FakeBackend) -> None:
    assert not window._general.launch_animation_check.isChecked()
    window._general.launch_animation_check.setChecked(True)
    assert window._autosave.flush()
    assert backend.get_settings().launch_animation_always
    window._load_settings_into_widgets(backend.get_settings())
    assert window._general.launch_animation_check.isChecked()
