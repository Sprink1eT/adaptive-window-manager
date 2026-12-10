"""wm.tray 系统托盘控制器与目标窗口委托捕获逻辑单元测试。"""

from __future__ import annotations

import ast
import dataclasses
import inspect

import pytest
from PySide6.QtCore import QSize, Qt
from PySide6.QtGui import QGuiApplication, QIcon
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QSystemTrayIcon

from wm import tray as tray_mod
from wm import winapi
from wm.hotkey import HotkeyManager
from wm.settings import Settings
from wm.tray import (
    DEFAULT_TOOLTIP,
    ICON_REFRESH_DELAY_MS,
    MENU_TEXT_FIT,
    MENU_TEXT_LIBRARY,
    MENU_TEXT_ONBOARDING,
    MENU_TEXT_PAUSE,
    MENU_TEXT_QUIT,
    MENU_TEXT_RESUME,
    MENU_TEXT_SETTINGS,
    PAUSED_TOOLTIP,
    TRAY_LOGICAL_ICON_SIZE,
    TrayController,
    create_tray_icon,
)
from wm.types import MonitorInfo, Rect, WindowInfo
from wm.ui import notify
from wm.ui.app_icon import render_app_icon


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    """复用或创建无头 QApplication 实例。"""
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


def _make_window_info(hwnd: int, title: str = "测试窗口") -> WindowInfo:
    """构造测试用 WindowInfo 快照。"""
    monitor = MonitorInfo(
        handle=0x10001,
        work_area=Rect(0, 0, 2560, 1392),
        dpi=120,
        resolution=(2560, 1440),
    )
    return WindowInfo(
        hwnd=hwnd,
        process_name="msedge.exe",
        class_name="Chrome_WidgetWin_1",
        title=title,
        rect=Rect(100, 100, 1280, 860),
        monitor=monitor,
        min_size=None,
    )


def test_tray_module_does_not_import_ctypes() -> None:
    """wm.tray 必须统一复用 wm.winapi，不再直接导入 ctypes。"""
    source = inspect.getsource(tray_mod)
    tree = ast.parse(source)
    imported_roots: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                imported_roots.add(alias.name.split(".", maxsplit=1)[0])
        elif isinstance(node, ast.ImportFrom) and node.module:
            imported_roots.add(node.module.split(".", maxsplit=1)[0])
    assert "ctypes" not in imported_roots


def test_capture_target_window_hwnd_delegates_to_winapi_and_falls_back(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """验证委托 winapi：优先 get_foreground_window，未命中再回退 list_visible_windows。"""
    fg_win = _make_window_info(0x501, "前台窗口")
    z_top = _make_window_info(0x601, "Z-order 首位窗口")
    z_second = _make_window_info(0x602, "Z-order 次位窗口")

    list_calls: list[bool] = []

    def _fake_list_visible() -> list[WindowInfo]:
        list_calls.append(True)
        return [z_top, z_second]

    # 场景 1：前台窗口有效 -> 直接返回其 hwnd，不触发全量枚举
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: fg_win)
    monkeypatch.setattr(winapi, "list_visible_windows", _fake_list_visible)
    monkeypatch.setattr(winapi, "is_window_minimized", lambda _hwnd: False)
    monkeypatch.setattr(winapi, "is_window_topmost", lambda _hwnd: False)
    monkeypatch.setattr(winapi, "is_window_noactivate", lambda _hwnd: False)
    assert tray_mod._capture_target_window_hwnd() == 0x501
    assert list_calls == []

    # 场景 2：焦点已被任务栏/溢出面板抢走（返回 None）-> 回退取 list_visible_windows()[0].hwnd
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: None)
    assert tray_mod._capture_target_window_hwnd() == 0x601
    assert len(list_calls) == 1

    # 场景 3：桌面无任何可见业务窗口 -> 返回 None
    monkeypatch.setattr(winapi, "list_visible_windows", lambda: [])
    assert tray_mod._capture_target_window_hwnd() is None


def test_capture_target_window_hwnd_fallback_skips_minimized_topmost_and_noactivate(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """回退遍历 list_visible_windows 时应跳过最小化、置顶与 WS_EX_NOACTIVATE 窗口。"""
    minimized_win = _make_window_info(0x701, "最小化窗口")
    topmost_win = _make_window_info(0x702, "置顶悬浮窗")
    noactivate_win = _make_window_info(0x703, "不可激活浮层")
    normal_win = _make_window_info(0x704, "Edge 普通窗口")
    other_normal = _make_window_info(0x705, "次位普通窗口")

    monkeypatch.setattr(winapi, "get_foreground_window", lambda: None)
    monkeypatch.setattr(winapi, "is_window_minimized", lambda hwnd: hwnd == 0x701)
    monkeypatch.setattr(winapi, "is_window_topmost", lambda hwnd: hwnd == 0x702)
    monkeypatch.setattr(winapi, "is_window_noactivate", lambda hwnd: hwnd == 0x703)

    # 1) 单独跳过最小化窗口
    monkeypatch.setattr(winapi, "list_visible_windows", lambda: [minimized_win, normal_win])
    assert tray_mod._capture_target_window_hwnd() == 0x704

    # 2) 单独跳过置顶窗口
    monkeypatch.setattr(winapi, "list_visible_windows", lambda: [topmost_win, normal_win])
    assert tray_mod._capture_target_window_hwnd() == 0x704

    # 3) 单独跳过 WS_EX_NOACTIVATE 窗口
    monkeypatch.setattr(winapi, "list_visible_windows", lambda: [noactivate_win, normal_win])
    assert tray_mod._capture_target_window_hwnd() == 0x704

    # 4) 组合跳过三类窗口并命中后续首个普通窗口
    monkeypatch.setattr(
        winapi,
        "list_visible_windows",
        lambda: [minimized_win, topmost_win, noactivate_win, normal_win, other_normal],
    )
    assert tray_mod._capture_target_window_hwnd() == 0x704

    # 5) 所有候选窗口均不符合时返回 None
    monkeypatch.setattr(
        winapi,
        "list_visible_windows",
        lambda: [minimized_win, topmost_win, noactivate_win],
    )
    assert tray_mod._capture_target_window_hwnd() is None


def _tray_slot_size() -> int:
    """返回当前缩放下通知区槽位的物理边长。"""
    screen = QGuiApplication.primaryScreen()
    scale = screen.devicePixelRatio() if screen is not None else 1.0
    return round(TRAY_LOGICAL_ICON_SIZE * scale)


def test_create_tray_icon_active_and_paused_distinct(qapp: QApplication) -> None:
    """托盘图标应按槽位物理边长渲染，且正常与暂停两套只差颜色、形状一致。"""
    active = create_tray_icon(paused=False)
    paused = create_tray_icon(paused=True)

    assert not active.isNull()
    assert not paused.isNull()

    side = _tray_slot_size()
    active_img = active.pixmap(QSize(side, side)).toImage()
    paused_img = paused.pixmap(QSize(side, side)).toImage()
    assert not active_img.isNull()
    assert not paused_img.isNull()

    # 两套图标像素内容必须不同
    assert active_img != paused_img

    # 采用设计稿的蓝灰色，而不是 RGB 通道完全相同的旧灰度图。
    assert paused_img == render_app_icon(side, paused=True).toImage()
    assert active_img == render_app_icon(side).toImage()
    assert all(
        active_img.pixelColor(x, y).alpha() == paused_img.pixelColor(x, y).alpha()
        for x in range(paused_img.width())
        for y in range(paused_img.height())
    )

    # 不管 Qt 请求多大，都只给槽位尺寸：Shell 的槽位就这么大，给大了只会被缩回去而发虚
    assert active.pixmap(QSize(32, 32)).toImage() == active_img


def test_tray_controller_menu_structure_and_pause_toggle(qapp: QApplication) -> None:
    """验证托盘中文菜单项、阶段 1 置灰项、暂停/恢复切换与无信号回环行为。"""
    tray = TrayController(target_window_finder=lambda: 0x2001)

    assert tray.fit_action.text() == MENU_TEXT_FIT
    assert tray.fit_action.isEnabled() is True

    assert tray.pause_action.text() == MENU_TEXT_PAUSE
    assert tray.pause_action.isEnabled() is True

    assert tray.library_action.text() == MENU_TEXT_LIBRARY
    assert tray.library_action.isEnabled() is True

    assert tray.settings_action.text() == MENU_TEXT_SETTINGS
    assert tray.settings_action.isEnabled() is True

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


def test_tray_menu_uses_translucent_frameless_flags(qapp: QApplication) -> None:
    """托盘右键菜单应使用无边框去阴影 + 透明背景，避免 Win11 圆角外围出现黑框。"""
    tray = TrayController(target_window_finder=lambda: 0x2001)
    flags = tray.menu.windowFlags()
    assert flags & Qt.WindowType.FramelessWindowHint
    assert flags & Qt.WindowType.NoDropShadowWindowHint
    assert tray.menu.testAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)


def test_tray_refreshes_icon_when_scaling_signals_fire(qapp: QApplication) -> None:
    """改显示缩放时 Qt 真正发射的屏幕信号必须让托盘重设当前图标。

    Windows 上 logicalDotsPerInch 恒为 96，只有 physicalDotsPerInch 与屏幕几何会变，
    所以这里逐个发射这两个信号，确认每个都能触发重设；重设是延迟合并的，需要等定时器。
    """
    tray = TrayController(target_window_finder=lambda: 0x2001)
    screen = QGuiApplication.primaryScreen()
    assert screen is not None

    # 先换成空图标：只有信号处理器真的调用了 setIcon，才能恢复成正常图标
    tray.tray_icon.setIcon(QIcon())
    screen.physicalDotsPerInchChanged.emit(96.0)
    QTest.qWait(ICON_REFRESH_DELAY_MS + 200)
    assert tray.tray_icon.icon().cacheKey() == tray._active_icon.cacheKey()

    tray.tray_icon.setIcon(QIcon())
    screen.geometryChanged.emit(screen.geometry())
    QTest.qWait(ICON_REFRESH_DELAY_MS + 200)
    assert tray.tray_icon.icon().cacheKey() == tray._active_icon.cacheKey()


def test_tray_refreshes_paused_icon_when_scaling_signals_fire(qapp: QApplication) -> None:
    """暂停态下切换缩放也应重设图标，且保持灰色暂停图标而不是回到正常图标。"""
    tray = TrayController(target_window_finder=lambda: 0x2002)
    screen = QGuiApplication.primaryScreen()
    assert screen is not None
    tray.set_paused(True)

    tray.tray_icon.setIcon(QIcon())
    screen.physicalDotsPerInchChanged.emit(96.0)
    QTest.qWait(ICON_REFRESH_DELAY_MS + 200)
    assert tray.tray_icon.icon().cacheKey() == tray._paused_icon.cacheKey()

    tray.tray_icon.setIcon(QIcon())
    screen.geometryChanged.emit(screen.geometry())
    QTest.qWait(ICON_REFRESH_DELAY_MS + 200)
    assert tray.tray_icon.icon().cacheKey() == tray._paused_icon.cacheKey()


def test_tray_icon_refresh_waits_for_scaling_to_settle(qapp: QApplication) -> None:
    """缩放切换瞬间 Qt 仍按旧度量取位图，所以信号当下不能立刻重设。"""
    tray = TrayController(target_window_finder=lambda: 0x2003)
    screen = QGuiApplication.primaryScreen()
    assert screen is not None

    tray.tray_icon.setIcon(QIcon())
    screen.geometryChanged.emit(screen.geometry())
    QTest.qWait(ICON_REFRESH_DELAY_MS // 2)
    assert tray.tray_icon.icon().isNull()

    QTest.qWait(ICON_REFRESH_DELAY_MS)
    assert tray.tray_icon.icon().cacheKey() == tray._active_icon.cacheKey()


def test_tray_left_click_and_double_click_open_settings(qapp: QApplication) -> None:
    """左键单击（Trigger）与双击（DoubleClick）均应发射 settings_requested，且无自定义配置。"""
    finder_calls: list[bool] = []

    def _finder() -> int | None:
        finder_calls.append(True)
        return 0x2001

    tray = TrayController(target_window_finder=_finder)
    opened: list[bool] = []
    tray.settings_requested.connect(lambda: opened.append(True))

    tray._on_tray_activated(QSystemTrayIcon.ActivationReason.Trigger)
    tray._on_tray_activated(QSystemTrayIcon.ActivationReason.DoubleClick)
    tray.tray_icon.activated.emit(QSystemTrayIcon.ActivationReason.Trigger)

    assert len(opened) == 3
    assert finder_calls == []

    # 确认 Settings 不含左键动作自定义配置项
    setting_names = {f.name for f in dataclasses.fields(Settings)}
    assert not any("left_click" in name or "tray_click" in name for name in setting_names)


def test_tray_menu_groups_and_readonly_target_row(qapp: QApplication) -> None:
    """分组：目标行 | 适配/排布/撤销/暂停/边缘条 | 设置/引导 | 退出。"""
    tray = TrayController(
        target_window_finder=lambda: 0x3001,
        target_window_namer=lambda hwnd: "notepad",
        hotkey_hints_loader=lambda: {"fit": "Ctrl+Alt+F", "undo": "Ctrl+Alt+Z"},
    )
    layout = [None if a.isSeparator() else a for a in tray.menu.actions()]
    assert layout == [
        tray.target_action,
        None,
        tray.fit_action,
        tray.arrange_action,
        tray.undo_action,
        tray.pause_action,
        tray.capsule_action,
        None,
        tray.library_action,
        tray.settings_action,
        tray.onboarding_action,
        None,
        tray.quit_action,
    ]
    assert tray.target_action.isEnabled() is False
    assert tray.menu.objectName() == "TrayMenu"

    tray.menu.aboutToShow.emit()
    assert tray.target_action.text() == "当前窗口：notepad"
    assert tray.target_action.isEnabled() is False
    # 快捷键提示走 Qt 原生右对齐；未配置的动作不显示
    assert tray.fit_action.shortcut().toString() == "Ctrl+Alt+F"
    assert tray.undo_action.shortcut().toString() == "Ctrl+Alt+Z"
    assert tray.arrange_action.shortcut().isEmpty()
    assert tray.fit_action.shortcutContext() == Qt.ShortcutContext.WidgetShortcut


def test_tray_menu_target_row_without_window_and_undo_signal(qapp: QApplication) -> None:
    tray = TrayController(
        target_window_finder=lambda: None,
        hotkey_hints_loader=dict,
    )
    tray.menu.aboutToShow.emit()
    assert tray.target_action.text() == "未检测到目标窗口"
    fired: list[bool] = []
    tray.undo_requested.connect(lambda: fired.append(True))
    tray.undo_action.trigger()
    assert fired == [True]


def test_tray_onboarding_action_position_a11y_and_signal(qapp: QApplication) -> None:
    """“重新查看引导”位于设置组内、带无障碍标记，点击只发射 onboarding_requested。"""
    tray = TrayController(target_window_finder=lambda: 0x3002)
    action = tray.onboarding_action

    assert MENU_TEXT_ONBOARDING == "重新查看引导"
    assert action.text() == MENU_TEXT_ONBOARDING
    assert action.isEnabled() is True
    # QAction 没有 setAccessibleName：菜单项的无障碍名称取自 text；
    # 这里断言 text 与 objectName（UIA 测试定位用）都有值，菜单本身有名字。
    assert action.objectName() == "OnboardingAction"
    assert tray.menu.accessibleName() == "托盘菜单"
    assert not action.icon().isNull()

    # 与“设置与状态…”同组：两者之间无分隔线，组后才是退出
    actions = tray.menu.actions()
    settings_index = actions.index(tray.settings_action)
    onboarding_index = actions.index(action)
    assert onboarding_index == settings_index + 1
    assert not actions[onboarding_index - 1].isSeparator()
    assert actions[onboarding_index + 1].isSeparator()

    fired: list[bool] = []
    settings_fired: list[bool] = []
    pause_fired: list[bool] = []
    tray.onboarding_requested.connect(lambda: fired.append(True))
    tray.settings_requested.connect(lambda: settings_fired.append(True))
    tray.pause_toggled.connect(pause_fired.append)

    action.trigger()

    assert fired == [True]
    assert settings_fired == []
    assert pause_fired == []
    assert tray.paused is False
    assert action.text() == MENU_TEXT_ONBOARDING


def test_tray_capsule_action_text_follows_state_and_emits_target(qapp: QApplication) -> None:
    """“显示/隐藏边缘条”：文字随状态切换，点击只发出取反后的目标状态。"""
    tray = TrayController(target_window_finder=lambda: None, hotkey_hints_loader=dict)
    action = tray.capsule_action
    assert action.text() == "显示边缘条" and not action.icon().isNull()
    got: list[bool] = []
    tray.capsule_toggled.connect(got.append)
    action.trigger()
    assert got == [True]
    tray.set_capsule_visible(True)
    assert action.text() == "隐藏边缘条"
    action.trigger()
    assert got == [True, False]


class _FakeBalloonIcon:
    """记录系统气泡调用的假托盘图标。"""

    def __init__(self) -> None:
        self.icons: list[QSystemTrayIcon.MessageIcon] = []

    def showMessage(  # noqa: N802 - 与 Qt 方法同名
        self,
        _title: str,
        _message: str,
        icon: QSystemTrayIcon.MessageIcon,
        _duration_ms: int,
    ) -> None:
        self.icons.append(icon)


def _bare_tray(icon: _FakeBalloonIcon) -> tray_mod.TrayController:
    tray = tray_mod.TrayController.__new__(tray_mod.TrayController)  # 不创建真实系统托盘
    tray._tray_icon = icon  # type: ignore[assignment]  # noqa: SLF001
    return tray


def test_show_message_passes_kind_to_sink(monkeypatch: pytest.MonkeyPatch) -> None:
    """有统一通知渲染器时，kind 原样交给 notify.show；默认仍为 INFO。"""
    shown: list[tuple[notify.Kind, str, str]] = []

    class _Manager:
        has_sink = True

    monkeypatch.setattr(tray_mod.notify, "manager", lambda: _Manager())
    monkeypatch.setattr(
        tray_mod.notify, "show", lambda kind, title, message: shown.append((kind, title, message))
    )
    tray = _bare_tray(_FakeBalloonIcon())
    tray.show_message("应用", "出错了", kind=notify.Kind.ERROR)
    tray.show_message("应用", "普通")
    assert shown == [
        (notify.Kind.ERROR, "应用", "出错了"),
        (notify.Kind.INFO, "应用", "普通"),
    ]


@pytest.mark.parametrize(
    ("kind", "expected"),
    [
        (notify.Kind.ERROR, QSystemTrayIcon.MessageIcon.Critical),
        (notify.Kind.WARNING, QSystemTrayIcon.MessageIcon.Warning),
        (notify.Kind.SUCCESS, QSystemTrayIcon.MessageIcon.Information),
        (notify.Kind.INFO, QSystemTrayIcon.MessageIcon.Information),
    ],
)
def test_show_message_balloon_icon_follows_kind(
    monkeypatch: pytest.MonkeyPatch,
    kind: notify.Kind,
    expected: QSystemTrayIcon.MessageIcon,
) -> None:
    """没有 sink 时回退系统气泡，图标随 kind 映射。"""
    monkeypatch.setattr(notify, "_manager", notify.NotifyManager())
    icon = _FakeBalloonIcon()
    _bare_tray(icon).show_message("应用", "消息", kind=kind)
    assert icon.icons == [expected]
