"""设置面板测试：offscreen 下用假 backend 驱动，不需要真实窗口 / Windows。"""

from __future__ import annotations

import os
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest  # noqa: E402
from PySide6.QtCore import Qt  # noqa: E402
from PySide6.QtGui import QCloseEvent  # noqa: E402
from PySide6.QtWidgets import QApplication, QMessageBox  # noqa: E402

from wm.settings import DEFAULT_HOTKEYS, Settings  # noqa: E402
from wm.status import HotkeyStatus, ProbeRecord, RuntimeStatus  # noqa: E402
from wm.types import Anchor, Profile, ProfileKey, ProfileSource  # noqa: E402
from wm.ui import panel_format as pf  # noqa: E402
from wm.ui.settings_window import MSG_NO_WINDOW, MSG_SAVED, SettingsWindow  # noqa: E402


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


def _profile(name: str, title: str | None = None, w: int = 1200, h: int = 800) -> Profile:
    key = ProfileKey(name, f"{name}Class", title, (2560, 1440), 144)
    return Profile(key, w, h, Anchor.KEEP, ProfileSource.AUTO, 0.9, 1_700_000_000.0)


class FakeBackend:
    """实现 PanelBackend 协议的假对象，记录所有调用。"""

    def __init__(self) -> None:
        self.paused = False
        self.profiles = [
            _profile("msedge.exe", "github.com", 1300, 900),
            _profile("WeChat.exe", None, 900, 700),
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
        return list(self.apply_result)

    def set_autostart(self, enabled: bool) -> bool:
        self.autostart_calls.append(enabled)
        return self.autostart_ok

    def open_log(self) -> None:
        self.calls.append("log")

    def open_data_dir(self) -> None:
        self.calls.append("dir")


@pytest.fixture
def backend() -> FakeBackend:
    return FakeBackend()


@pytest.fixture
def window(qapp: QApplication, backend: FakeBackend) -> Any:
    win = SettingsWindow(backend)
    yield win
    win.hide()
    win.deleteLater()


def _select_row(win: SettingsWindow, name: str) -> None:
    table = win._profile_table
    for row in range(table.rowCount()):
        item = table.item(row, 0)
        if item is not None and item.text() == name:
            table.selectRow(row)
            return
    raise AssertionError(f"没有找到行 {name}")


def test_four_tabs_build(window: SettingsWindow) -> None:
    keys = ["dashboard", "profiles", "rules", "settings"]
    assert list(window.nav_items) == keys
    assert [window.nav_items[key].text() for key in keys] == [
        "概览与状态",
        "应用配置库",
        "规则与策略",
        "通用与快捷键",
    ]
    assert window.windowTitle() == "自适应窗口管理器 · 设置"
    # 四个页面都能切过去，且页头标题跟着变
    for key in keys:
        window.select_page(key)
        assert window.current_page() == key
        assert window.pages[key].title != ""


def test_status_page_refresh(window: SettingsWindow, backend: FakeBackend) -> None:
    assert window._light_label.text() == "● 运行中"
    assert window._hotkey_status_table.rowCount() == 2
    assert "注册失败" in window._hotkey_status_table.item(1, 2).text()
    assert window._info_labels["uptime"].text() == "1 小时 2 分"
    assert window._records_table.rowCount() == 2
    assert window._records_table.item(0, 2).text() == "已适配"
    assert "→" in window._records_table.item(0, 3).text()

    backend.probing = True
    window.refresh_status()
    assert window._light_label.text() == "● 正在探测"


def test_pause_button_toggles(window: SettingsWindow, backend: FakeBackend) -> None:
    window._pause_btn.click()
    assert backend.paused is True
    assert window._light_label.text() == "● 已暂停"
    assert window._pause_btn.text() == "恢复"
    window._pause_btn.click()
    assert backend.paused is False
    assert window._pause_btn.text() == "暂停"


def test_open_buttons_call_backend(window: SettingsWindow, backend: FakeBackend) -> None:
    # 概览页与设置页各有一组“打开日志 / 打开数据目录”，四个按钮都要能调通后端
    window.dashboard_page.open_log_button.click()
    window.dashboard_page.open_data_dir_button.click()
    window.settings_page.open_log_button.click()
    window.settings_page.open_data_dir_button.click()
    assert backend.calls == ["log", "dir", "log", "dir"]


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
    assert not window._empty_label.isHidden()
    assert "没有匹配" in window._empty_label.text()
    window._search.setText("")
    assert window._profile_table.rowCount() == 3


def test_empty_profiles_hint(qapp: QApplication, backend: FakeBackend) -> None:
    backend.profiles.clear()
    win = SettingsWindow(backend)
    assert win._profile_table.rowCount() == 0
    assert "还没有记住" in win._empty_label.text()
    assert not win._reprobe_btn.isEnabled()


def test_size_sort_is_numeric(window: SettingsWindow) -> None:
    table = window._profile_table
    table.sortByColumn(2, Qt.SortOrder.AscendingOrder)
    sizes = [table.item(r, 2).text() for r in range(table.rowCount())]
    assert sizes == ["900×700", "1300×900", "1500×1000"]


def test_buttons_follow_selection(window: SettingsWindow) -> None:
    # 新设计默认选中首条配置，所以按钮一开始就是可用的
    assert window._delete_btn.isEnabled()
    assert window._reprobe_btn.isEnabled()
    # 取消选中后必须置灰，避免对“看不见的选中行”执行删除
    window._profile_table.clearSelection()
    assert not window._delete_btn.isEnabled()
    assert not window._reprobe_btn.isEnabled()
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
    monkeypatch.setattr(QMessageBox, "question", lambda *a, **k: QMessageBox.StandardButton.No)
    window._delete_btn.click()
    assert backend.deleted == []
    assert window._profile_table.rowCount() == 3

    monkeypatch.setattr(QMessageBox, "question", lambda *a, **k: QMessageBox.StandardButton.Yes)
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


def test_apply_blocked_by_invalid_hotkeys(window: SettingsWindow, backend: FakeBackend) -> None:
    window._hotkey_edits["undo"].setKeySequence(pf.combo_to_sequence("Ctrl+Alt+F"))
    window._apply_btn.click()
    assert backend.applied == []
    assert window.current_page() == "settings"


def test_apply_collects_settings(window: SettingsWindow, backend: FakeBackend) -> None:
    window._hotkey_edits["fit"].setKeySequence(pf.combo_to_sequence("Ctrl+Shift+G"))
    window._select_height_style("ratio")
    window._ratio_spin.setValue(1.35)
    window._timeout_spin.setValue(12)
    window._overlay_check.setChecked(False)
    window.select_page("profiles")  # 切页不丢修改
    window.select_page("rules")
    window._apply_btn.click()
    assert len(backend.applied) == 1
    got = backend.applied[0]
    assert got.hotkeys["fit"] == "Ctrl+Shift+G"
    assert got.hotkeys["undo"] == DEFAULT_HOTKEYS["undo"]
    assert got.height_style == "ratio"
    assert got.custom_ratio == pytest.approx(1.35)
    assert got.toast_timeout_s == 12
    assert got.show_progress_overlay is False
    assert window._status_bar.text() == MSG_SAVED


def test_apply_reports_failed_hotkeys(window: SettingsWindow, backend: FakeBackend) -> None:
    backend.apply_result = ["fit", "undo"]
    window._apply_btn.click()
    text = window._status_bar.text()
    assert text.startswith("以下快捷键注册失败（可能被占用）：")
    assert "一键适配当前窗口" in text and "撤销上一步" in text


def test_ratio_enabled_only_for_ratio_style(window: SettingsWindow) -> None:
    window._select_height_style("aspect")
    assert not window._ratio_spin.isEnabled()
    window._select_height_style("ratio")
    assert window._ratio_spin.isEnabled()
    assert window._ratio_spin.singleStep() == pytest.approx(0.05)


def test_restore_defaults_does_not_apply(window: SettingsWindow, backend: FakeBackend) -> None:
    window._timeout_spin.setValue(30)
    window._hotkey_edits["fit"].setKeySequence(pf.combo_to_sequence("Ctrl+Shift+G"))
    window._defaults_btn.click()
    assert window.collect_settings() == Settings()
    assert backend.applied == []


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
