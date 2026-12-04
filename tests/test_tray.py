"""wm.tray 系统托盘控制器与目标窗口过滤逻辑单元测试。"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest
from PySide6.QtCore import QSize
from PySide6.QtWidgets import QApplication, QSystemTrayIcon

from wm import tray as tray_mod
from wm.hotkey import HotkeyManager
from wm.tray import (
    _EXCLUDED_WINDOW_CLASSES,
    _WS_EX_NOACTIVATE,
    _WS_EX_TOOLWINDOW,
    DEFAULT_TOOLTIP,
    MENU_TEXT_FIT,
    MENU_TEXT_LIBRARY,
    MENU_TEXT_PAUSE,
    MENU_TEXT_QUIT,
    MENU_TEXT_RESUME,
    MENU_TEXT_SETTINGS,
    PAUSED_TOOLTIP,
    TrayController,
    _is_eligible_target_window,
    create_tray_icon,
)


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    """复用或创建无头 QApplication 实例。"""
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


def test_is_eligible_target_window_filtering() -> None:
    """验证目标窗口过滤规则：排除任务栏/桌面/工具窗口/本进程/不可见/最小化/隐匿/零尺寸窗口。"""
    base = {
        "hwnd": 0x1234,
        "class_name": "Chrome_WidgetWin_1",
        "pid": 2000,
        "current_pid": 1000,
        "is_visible": True,
        "is_iconic": False,
        "is_cloaked": False,
        "ex_style": 0,
        "width": 1280,
        "height": 860,
    }
    assert _is_eligible_target_window(**base) is True

    # 句柄非法
    assert _is_eligible_target_window(**{**base, "hwnd": 0}) is False
    # 不可见 / 最小化 / DWM cloaked
    assert _is_eligible_target_window(**{**base, "is_visible": False}) is False
    assert _is_eligible_target_window(**{**base, "is_iconic": True}) is False
    assert _is_eligible_target_window(**{**base, "is_cloaked": True}) is False
    # 本进程窗口
    assert _is_eligible_target_window(**{**base, "pid": 1000}) is False
    assert _is_eligible_target_window(**{**base, "pid": 0}) is False
    # 工具窗口（WS_EX_TOOLWINDOW）与不可激活浮层（WS_EX_NOACTIVATE）
    assert _is_eligible_target_window(**{**base, "ex_style": _WS_EX_TOOLWINDOW}) is False
    assert _is_eligible_target_window(**{**base, "ex_style": _WS_EX_NOACTIVATE}) is False
    # 零面积辅助窗口
    assert _is_eligible_target_window(**{**base, "width": 0}) is False
    assert _is_eligible_target_window(**{**base, "height": 0}) is False

    # 任务栏、托盘溢出面板与桌面外壳类名必须全部被过滤
    for excluded_cls in (
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland",
        "Progman",
        "WorkerW",
    ):
        assert excluded_cls in _EXCLUDED_WINDOW_CLASSES
        assert _is_eligible_target_window(**{**base, "class_name": excluded_cls}) is False


def test_create_tray_icon_active_and_paused_distinct(qapp: QApplication) -> None:
    """动态绘制的正常与暂停图标均应非空、尺寸完备且暂停图标呈灰度样式。"""
    active = create_tray_icon(paused=False)
    paused = create_tray_icon(paused=True)

    assert not active.isNull()
    assert not paused.isNull()

    active_img = active.pixmap(QSize(32, 32)).toImage()
    paused_img = paused.pixmap(QSize(32, 32)).toImage()
    assert not active_img.isNull()
    assert not paused_img.isNull()

    # 两套图标像素内容必须不同
    assert active_img != paused_img

    # 暂停图标所有不透明像素应为灰色（R == G == B）
    opaque_count = 0
    for y in range(paused_img.height()):
        for x in range(paused_img.width()):
            color = paused_img.pixelColor(x, y)
            if color.alpha() > 0:
                opaque_count += 1
                assert color.red() == color.green() == color.blue()
    assert opaque_count > 0


def test_tray_controller_menu_structure_and_pause_toggle(qapp: QApplication) -> None:
    """验证托盘中文菜单项、阶段 1 置灰项、暂停/恢复切换与无信号回环行为。"""
    tray = TrayController(target_window_finder=lambda: 0x2001)

    assert tray.fit_action.text() == MENU_TEXT_FIT
    assert tray.fit_action.isEnabled() is True

    assert tray.pause_action.text() == MENU_TEXT_PAUSE
    assert tray.pause_action.isEnabled() is True

    assert tray.library_action.text() == MENU_TEXT_LIBRARY
    assert tray.library_action.isEnabled() is False

    assert tray.settings_action.text() == MENU_TEXT_SETTINGS
    assert tray.settings_action.isEnabled() is False

    assert tray.quit_action.text() == MENU_TEXT_QUIT
    assert tray.quit_action.isEnabled() is True

    assert tray.paused is False
    assert tray.tray_icon.toolTip() == DEFAULT_TOOLTIP

    toggled_events: list[bool] = []
    quit_events: list[bool] = []
    tray.pause_toggled.connect(toggled_events.append)
    tray.quit_requested.connect(lambda: quit_events.append(True))

    # 点击“暂停”
    tray.pause_action.trigger()
    assert tray.paused is True
    assert tray.pause_action.text() == MENU_TEXT_RESUME
    assert tray.tray_icon.toolTip() == PAUSED_TOOLTIP
    assert toggled_events == [True]

    # 再次点击切换为“恢复”
    tray.pause_action.trigger()
    assert tray.paused is False
    assert tray.pause_action.text() == MENU_TEXT_PAUSE
    assert tray.tray_icon.toolTip() == DEFAULT_TOOLTIP
    assert toggled_events == [True, False]

    # 外部调用 set_paused 只同步界面状态，不重复发射 pause_toggled
    tray.set_paused(True)
    assert tray.paused is True
    assert tray.pause_action.text() == MENU_TEXT_RESUME
    assert toggled_events == [True, False]

    # 点击“退出”
    tray.quit_action.trigger()
    assert quit_events == [True]


def test_tray_controller_captures_target_hwnd_before_menu_popup(qapp: QApplication) -> None:
    """右键/菜单弹出前应锁存目标窗口句柄，点击一键适配时传出先前捕获的 hwnd。"""
    current_hwnd: list[int | None] = [0xABCD]
    tray = TrayController(target_window_finder=lambda: current_hwnd[0])

    fit_hwnds: list[int] = []
    tray.fit_requested.connect(fit_hwnds.append)

    # 模拟右键托盘图标 -> 菜单即将弹出
    tray._on_tray_activated(QSystemTrayIcon.ActivationReason.Context)
    assert tray.last_target_hwnd == 0xABCD

    # 模拟焦点已切换，但 aboutToShow 不应覆盖右键瞬间已捕获的有效目标句柄
    current_hwnd[0] = 0x9999
    tray.menu.aboutToShow.emit()
    assert tray.last_target_hwnd == 0xABCD

    # 点击“一键适配当前窗口”应传出弹出前捕获的 0xABCD
    tray.fit_action.trigger()
    assert fit_hwnds == [0xABCD]

    # 仅通过 aboutToShow 触发时也应重新捕获最新目标句柄
    tray.menu.aboutToShow.emit()
    assert tray.last_target_hwnd == 0x9999
    tray.fit_action.trigger()
    assert fit_hwnds == [0xABCD, 0x9999]

    # 当未能找到任何合法业务窗口时，传出 0 供上层提示
    current_hwnd[0] = None
    tray.menu.aboutToShow.emit()
    assert tray.last_target_hwnd is None
    tray.fit_action.trigger()
    assert fit_hwnds == [0xABCD, 0x9999, 0]


def test_tray_pause_integrates_with_hotkey_manager(qapp: QApplication) -> None:
    """验证托盘暂停/恢复信号可直接驱动 HotkeyManager.set_paused。"""
    tray = TrayController(target_window_finder=lambda: 0x1001)
    hotkeys = HotkeyManager(
        qapp,
        register_fn=lambda _h, _i, _m, _v: True,
        unregister_fn=lambda _h, _i: True,
    )
    tray.pause_toggled.connect(hotkeys.set_paused)

    called: list[str] = []
    assert hotkeys.register("fit", "Ctrl+Alt+F", lambda: called.append("fit")) is True
    hotkey_id = next(iter(hotkeys._by_id))

    assert hotkeys._handle_hotkey_id(hotkey_id) is True
    assert called == ["fit"]

    # 托盘点击暂停后，热键触发被静默忽略
    tray.pause_action.trigger()
    assert hotkeys.paused is True
    assert hotkeys._handle_hotkey_id(hotkey_id) is True
    assert called == ["fit"]

    # 托盘点击恢复后，热键重新生效
    tray.pause_action.trigger()
    assert hotkeys.paused is False
    assert hotkeys._handle_hotkey_id(hotkey_id) is True
    assert called == ["fit", "fit"]

    hotkeys.unregister_all()


def test_capture_target_window_hwnd_skips_taskbar_and_walks_z_order(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """当焦点被任务栏 Shell_TrayWnd 抢走时，应按 Z-order 跳过外壳/工具/隐匿窗口找到目标。"""
    own_pid = 1000
    windows: dict[int, dict[str, Any]] = {
        0x10: {
            "visible": True,
            "iconic": False,
            "pid": 500,
            "ex_style": 0,
            "cls": "Shell_TrayWnd",
            "rect": (0, 1400, 2560, 1440),
            "cloaked": False,
        },
        0x20: {
            "visible": True,
            "iconic": False,
            "pid": own_pid,
            "ex_style": 0,
            "cls": "Qt6120QWindowIcon",
            "rect": (100, 100, 400, 300),
            "cloaked": False,
        },
        0x30: {
            "visible": True,
            "iconic": False,
            "pid": 600,
            "ex_style": _WS_EX_TOOLWINDOW,
            "cls": "FloatingTool",
            "rect": (10, 10, 210, 110),
            "cloaked": False,
        },
        0x40: {
            "visible": True,
            "iconic": False,
            "pid": 700,
            "ex_style": 0,
            "cls": "ApplicationFrameWindow",
            "rect": (0, 0, 1000, 800),
            "cloaked": True,
        },
        0x50: {
            "visible": True,
            "iconic": False,
            "pid": 800,
            "ex_style": 0,
            "cls": "Chrome_WidgetWin_1",
            "rect": (100, 100, 1500, 1000),
            "cloaked": False,
        },
        0x60: {
            "visible": True,
            "iconic": False,
            "pid": 900,
            "ex_style": 0,
            "cls": "Notepad",
            "rect": (50, 50, 850, 650),
            "cloaked": False,
        },
    }
    z_order = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60]
    visited: list[int] = []
    fg_holder = [0x10]

    class FakeUser32:
        def GetForegroundWindow(self) -> int:
            return fg_holder[0]

        def IsWindowVisible(self, hwnd: int) -> bool:
            return bool(windows[hwnd]["visible"])

        def IsIconic(self, hwnd: int) -> bool:
            return bool(windows[hwnd]["iconic"])

        def GetWindowThreadProcessId(self, hwnd: int, pid_ptr: Any) -> int:
            pid_ptr._obj.value = windows[hwnd]["pid"]
            return 1

        def GetWindowLongW(self, hwnd: int, _index: int) -> int:
            return int(windows[hwnd]["ex_style"])

        def GetClassNameW(self, hwnd: int, buf: Any, _size: int) -> int:
            cls_name = str(windows[hwnd]["cls"])
            buf.value = cls_name
            return len(cls_name)

        def GetWindowRect(self, hwnd: int, rect_ptr: Any) -> bool:
            left, top, right, bottom = windows[hwnd]["rect"]
            rect_ptr._obj.left = left
            rect_ptr._obj.top = top
            rect_ptr._obj.right = right
            rect_ptr._obj.bottom = bottom
            return True

        def EnumWindows(self, callback: Callable[[int, int], bool], lparam: int) -> bool:
            for hwnd in z_order:
                visited.append(hwnd)
                if not callback(hwnd, lparam):
                    break
            return True

    monkeypatch.setattr(tray_mod, "_get_user32", lambda: FakeUser32())
    monkeypatch.setattr(tray_mod, "_is_window_cloaked", lambda hwnd: bool(windows[hwnd]["cloaked"]))
    monkeypatch.setattr(tray_mod.os, "getpid", lambda: own_pid)
    monkeypatch.setattr(tray_mod, "_WNDENUMPROC", lambda fn: fn)

    # 场景 1：任务栏已抢焦点 -> 遍历 Z-order，跳过 0x10~0x40 后命中 0x50 并立即停止（不访问 0x60）
    assert tray_mod._capture_target_window_hwnd() == 0x50
    assert visited == [0x10, 0x20, 0x30, 0x40, 0x50]

    # 场景 2：前台窗口本身是合法业务窗口 -> 直接返回，无需枚举 Z-order
    visited.clear()
    fg_holder[0] = 0x60
    assert tray_mod._capture_target_window_hwnd() == 0x60
    assert visited == []
