"""wm.hotkey 全局快捷键解析与热键管理器单元测试。"""

from __future__ import annotations

import ctypes
from ctypes import wintypes

import pytest
import shiboken6
from PySide6.QtCore import QByteArray
from PySide6.QtWidgets import QApplication

from wm import hotkey
from wm.hotkey import (
    DEFAULT_HOTKEY_ARRANGE,
    DEFAULT_HOTKEY_CYCLE_STACK,
    DEFAULT_HOTKEY_FIT,
    DEFAULT_HOTKEY_REPROBE,
    DEFAULT_HOTKEY_SAVE,
    DEFAULT_HOTKEY_UNDO,
    DEFAULT_HOTKEYS,
    MOD_ALT,
    MOD_CONTROL,
    MOD_NOREPEAT,
    MOD_SHIFT,
    MOD_WIN,
    WM_HOTKEY,
    HotkeyManager,
    parse_hotkey,
)


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    """复用或创建一个无头 Qt 应用实例，避免多测试重复构造 QApplication。"""
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


def test_default_hotkeys_constants_and_parseable() -> None:
    """默认快捷键常量应与计划书一致且全部可被 parse_hotkey 正确解析。"""
    assert DEFAULT_HOTKEY_FIT == "Ctrl+Alt+F"
    assert DEFAULT_HOTKEY_REPROBE == "Ctrl+Alt+Shift+F"
    assert DEFAULT_HOTKEY_SAVE == "Ctrl+Alt+S"
    assert DEFAULT_HOTKEY_UNDO == "Ctrl+Alt+Z"
    assert DEFAULT_HOTKEY_CYCLE_STACK == "Ctrl+Alt+`"
    assert DEFAULT_HOTKEY_ARRANGE == "Ctrl+Alt+L"
    assert DEFAULT_HOTKEYS == {
        "fit": "Ctrl+Alt+F",
        "reprobe": "Ctrl+Alt+Shift+F",
        "save": "Ctrl+Alt+S",
        "undo": "Ctrl+Alt+Z",
        "cycle_stack": "Ctrl+Alt+`",
        "cycle_stack_back": "Ctrl+Alt+Shift+`",
        "arrange": "Ctrl+Alt+L",
        "video_fit": "Ctrl+Alt+V",
    }

    assert parse_hotkey(DEFAULT_HOTKEY_FIT) == (MOD_CONTROL | MOD_ALT, ord("F"))
    assert parse_hotkey(DEFAULT_HOTKEY_REPROBE) == (
        MOD_CONTROL | MOD_ALT | MOD_SHIFT,
        ord("F"),
    )
    assert parse_hotkey(DEFAULT_HOTKEY_SAVE) == (MOD_CONTROL | MOD_ALT, ord("S"))
    assert parse_hotkey(DEFAULT_HOTKEY_UNDO) == (MOD_CONTROL | MOD_ALT, ord("Z"))
    assert parse_hotkey(DEFAULT_HOTKEY_CYCLE_STACK) == (MOD_CONTROL | MOD_ALT, 0xC0)
    assert parse_hotkey(DEFAULT_HOTKEY_ARRANGE) == (MOD_CONTROL | MOD_ALT, ord("L"))


@pytest.mark.parametrize(
    ("combo", "expected_mods", "expected_vk"),
    [
        ("Ctrl+F", MOD_CONTROL, ord("F")),
        ("ctrl+alt+f", MOD_CONTROL | MOD_ALT, ord("F")),
        ("  Alt + Ctrl + f  ", MOD_CONTROL | MOD_ALT, ord("F")),
        ("Control+Shift+9", MOD_CONTROL | MOD_SHIFT, ord("9")),
        ("Win+0", MOD_WIN, ord("0")),
        ("Meta+Alt+F1", MOD_WIN | MOD_ALT, 0x70),
        ("Super+F12", MOD_WIN, 0x7B),
        ("Ctrl+Alt+Shift+Win+F24", MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN, 0x87),
        ("Ctrl+Space", MOD_CONTROL, 0x20),
        ("Alt+Enter", MOD_ALT, 0x0D),
        ("Ctrl+Shift+Esc", MOD_CONTROL | MOD_SHIFT, 0x1B),
        ("Ctrl+Left", MOD_CONTROL, 0x25),
        ("Ctrl+Right", MOD_CONTROL, 0x27),
        ("Ctrl+Up", MOD_CONTROL, 0x26),
        ("Ctrl+Down", MOD_CONTROL, 0x28),
        ("Ctrl+Plus", MOD_CONTROL, 0xBB),
        ("Ctrl+Minus", MOD_CONTROL, 0xBD),
    ],
)
def test_parse_hotkey_valid_combos(combo: str, expected_mods: int, expected_vk: int) -> None:
    """合法组合键应正确解析为对应的修饰键掩码与 Win32 虚拟键码。"""
    mods, vk = parse_hotkey(combo)
    assert mods == expected_mods
    assert vk == expected_vk
    # parse_hotkey 不应混入 MOD_NOREPEAT（由 HotkeyManager.register 负责附带）
    assert (mods & MOD_NOREPEAT) == 0


@pytest.mark.parametrize(
    "invalid_combo",
    [
        "",
        "   ",
        "F",
        "F1",
        "Space",
        "Ctrl",
        "Ctrl+Alt",
        "Ctrl+",
        "+F",
        "Ctrl++F",
        "Ctrl+Ctrl+F",
        "Ctrl+Control+F",
        "Alt+Alt+S",
        "Ctrl+A+B",
        "Ctrl+F0",
        "Ctrl+F25",
        "Ctrl+UnknownKey",
        "Ctrl+中",
    ],
)
def test_parse_hotkey_invalid_combos_raise_value_error(invalid_combo: str) -> None:
    """非法或歧义组合键必须抛出 ValueError。"""
    with pytest.raises(ValueError):
        parse_hotkey(invalid_combo)


def test_hotkey_manager_register_dispatch_pause_and_unregister(qapp: QApplication) -> None:
    """覆盖注册、MOD_NOREPEAT 标志、MSG 指针解析分发、暂停屏蔽与注销全流程。"""
    registered_calls: list[tuple[int, int, int, int]] = []
    unregistered_calls: list[tuple[int, int]] = []

    def fake_register(hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        registered_calls.append((hwnd, hotkey_id, modifiers, vk))
        return True

    def fake_unregister(hwnd: int, hotkey_id: int) -> bool:
        unregistered_calls.append((hwnd, hotkey_id))
        return True

    triggered: list[str] = []
    mgr = HotkeyManager(
        qapp,
        register_fn=fake_register,
        unregister_fn=fake_unregister,
    )

    assert mgr.register("fit", DEFAULT_HOTKEY_FIT, lambda: triggered.append("fit")) is True
    assert mgr.register("undo", DEFAULT_HOTKEY_UNDO, lambda: triggered.append("undo")) is True

    # 验证 Win32 RegisterHotKey 参数：hwnd=0 且附带 MOD_NOREPEAT
    assert len(registered_calls) == 2
    hwnd_fit, id_fit, mods_fit, vk_fit = registered_calls[0]
    hwnd_undo, id_undo, mods_undo, vk_undo = registered_calls[1]
    assert hwnd_fit == 0
    assert hwnd_undo == 0
    assert id_fit != id_undo
    assert mods_fit == (MOD_CONTROL | MOD_ALT | MOD_NOREPEAT)
    assert vk_fit == ord("F")
    assert mods_undo == (MOD_CONTROL | MOD_ALT | MOD_NOREPEAT)
    assert vk_undo == ord("Z")

    # 通过真实 wintypes.MSG 内存地址与 shiboken6.VoidPtr 验证 64 位指针解析路径
    event_filter = mgr._event_filter
    assert event_filter is not None

    msg = wintypes.MSG()
    msg.message = WM_HOTKEY
    msg.wParam = id_fit
    msg.lParam = 0
    void_ptr = shiboken6.VoidPtr(ctypes.addressof(msg))
    handled = event_filter.nativeEventFilter(
        QByteArray(b"windows_generic_MSG"),
        void_ptr,  # type: ignore[arg-type]
    )
    assert handled == (True, 0)
    assert triggered == ["fit"]

    # 暂停状态下收到 WM_HOTKEY 不应触发回调
    mgr.set_paused(True)
    assert mgr.paused is True
    assert event_filter.nativeEventFilter(
        QByteArray(b"windows_generic_MSG"),
        ctypes.addressof(msg),
    ) == (True, 0)
    assert triggered == ["fit"]

    # 恢复后再次触发回调
    mgr.set_paused(False)
    assert mgr.paused is False
    msg.wParam = id_undo
    assert event_filter.nativeEventFilter(
        QByteArray(b"windows_generic_MSG"),
        ctypes.addressof(msg),
    ) == (True, 0)
    assert triggered == ["fit", "undo"]

    # 非 WM_HOTKEY / 非 windows_generic_MSG / 空指针 / 未知 ID 均应放行
    assert event_filter.nativeEventFilter(QByteArray(b"other_event"), ctypes.addressof(msg)) == (
        False,
        0,
    )
    assert event_filter.nativeEventFilter(QByteArray(b"windows_generic_MSG"), 0) == (False, 0)

    non_hotkey_msg = wintypes.MSG()
    non_hotkey_msg.message = 0x0100  # WM_KEYDOWN
    non_hotkey_msg.wParam = id_fit
    assert event_filter.nativeEventFilter(
        QByteArray(b"windows_generic_MSG"),
        ctypes.addressof(non_hotkey_msg),
    ) == (False, 0)

    unknown_msg = wintypes.MSG()
    unknown_msg.message = WM_HOTKEY
    unknown_msg.wParam = 9999
    assert event_filter.nativeEventFilter(
        QByteArray(b"windows_generic_MSG"),
        ctypes.addressof(unknown_msg),
    ) == (False, 0)

    # 全部注销并验证幂等性
    mgr.unregister_all()
    assert set(unregistered_calls) == {(0, id_fit), (0, id_undo)}
    assert mgr._event_filter is None

    # 再次调用 unregister_all 不应报错或重复注销
    mgr.unregister_all()
    assert len(unregistered_calls) == 2


def test_hotkey_manager_conflict_invalid_and_rebind(qapp: QApplication) -> None:
    """验证热键冲突、非法格式、同名原地更新、同名改绑回滚与单个注销行为。"""
    occupied_combos: set[tuple[int, int]] = {(MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, ord("S"))}
    active_ids: dict[int, tuple[int, int]] = {}

    def fake_register(_hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        key = (modifiers, vk)
        if key in occupied_combos or key in active_ids.values():
            return False
        active_ids[hotkey_id] = key
        return True

    def fake_unregister(_hwnd: int, hotkey_id: int) -> bool:
        return active_ids.pop(hotkey_id, None) is not None

    mgr = HotkeyManager(qapp, register_fn=fake_register, unregister_fn=fake_unregister)

    # 非法名称 / 非法组合键返回 False，不污染系统注册表
    assert mgr.register("", "Ctrl+Alt+F", lambda: None) is False
    assert mgr.register("bad", "InvalidCombo", lambda: None) is False
    assert active_ids == {}

    # 被其他应用占用的组合键返回 False
    assert mgr.register("save", "Ctrl+Alt+S", lambda: None) is False
    assert active_ids == {}

    # 正常注册后，同名同组合键原地更新回调（不重新分配 ID）
    hits: list[int] = []
    assert mgr.register("fit", "Ctrl+Alt+F", lambda: hits.append(1)) is True
    assert len(active_ids) == 1
    first_id = next(iter(active_ids))

    assert mgr.register("fit", "ctrl+alt+f", lambda: hits.append(2)) is True
    assert list(active_ids.keys()) == [first_id]
    assert mgr._handle_hotkey_id(first_id) is True
    assert hits == [2]

    # 同名改绑到被占用的组合键失败时，保留原热键绑定不受破坏
    assert mgr.register("fit", "Ctrl+Alt+S", lambda: hits.append(3)) is False
    assert list(active_ids.keys()) == [first_id]
    assert mgr._handle_hotkey_id(first_id) is True
    assert hits == [2, 2]

    # 同名改绑到可用新组合键成功时，自动释放旧 ID
    assert mgr.register("fit", "Ctrl+Alt+Z", lambda: hits.append(4)) is True
    assert first_id not in active_ids
    assert len(active_ids) == 1
    second_id = next(iter(active_ids))
    assert mgr._handle_hotkey_id(second_id) is True
    assert hits == [2, 2, 4]

    # 单个注销
    assert mgr.unregister("missing") is False
    assert mgr.unregister("fit") is True
    assert active_ids == {}
    assert mgr._handle_hotkey_id(second_id) is False

    mgr.unregister_all()


def test_hotkey_manager_callback_exception_isolated(qapp: QApplication) -> None:
    """回调内部抛异常时不应向外穿透导致 Qt 原生事件过滤器崩溃。"""
    mgr = HotkeyManager(
        qapp,
        register_fn=lambda _h, _i, _m, _v: True,
        unregister_fn=lambda _h, _i: True,
    )

    def broken_callback() -> None:
        raise RuntimeError("模拟回调异常")

    assert mgr.register("boom", "Ctrl+Alt+F", broken_callback) is True
    assert mgr._event_filter is not None

    hotkey_id = next(iter(mgr._by_id))
    msg = wintypes.MSG()
    msg.message = WM_HOTKEY
    msg.wParam = hotkey_id

    # 异常应被记录并吞掉，返回 (True, 0)
    assert mgr._event_filter.nativeEventFilter(
        QByteArray(b"windows_generic_MSG"),
        ctypes.addressof(msg),
    ) == (True, 0)
    mgr.unregister_all()


def test_hotkey_manager_default_win32_hooks_via_monkeypatch(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """不传自定义函数时，应默认走模块级 Win32 注册/注销封装。"""
    calls: list[str] = []
    monkeypatch.setattr(
        hotkey,
        "_win32_register_hotkey",
        lambda hwnd, hid, mods, vk: calls.append(f"reg:{hwnd}:{hid}:{mods}:{vk}") or True,
    )
    monkeypatch.setattr(
        hotkey,
        "_win32_unregister_hotkey",
        lambda hwnd, hid: calls.append(f"unreg:{hwnd}:{hid}") or True,
    )

    mgr = HotkeyManager(qapp)
    assert mgr.register("fit", "Ctrl+Alt+F", lambda: None) is True
    mgr.unregister_all()

    assert len(calls) == 2
    assert calls[0].startswith("reg:0:1:")
    assert calls[1] == "unreg:0:1"


# ---------------------------------------------------------------------------
# 任务 14：探测 / 微调期间临时注册的无修饰键热键（allow_no_modifier）
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("combo", "expected_vk"),
    [
        ("Esc", 0x1B),
        ("Enter", 0x0D),
        ("Left", 0x25),
        ("Right", 0x27),
        ("Up", 0x26),
        ("Down", 0x28),
    ],
)
def test_parse_hotkey_allow_no_modifier_accepts_bare_keys(combo: str, expected_vk: int) -> None:
    """开启 allow_no_modifier 后单键可解析为 modifiers=0；默认行为仍然拒绝单键。"""
    assert parse_hotkey(combo, allow_no_modifier=True) == (0, expected_vk)
    with pytest.raises(ValueError):
        parse_hotkey(combo)


def test_parse_hotkey_allow_no_modifier_keeps_other_validation() -> None:
    """allow_no_modifier 只放宽“必须有修饰键”，其余校验（缺主键、未知键）照旧。"""
    assert parse_hotkey("Shift+Left", allow_no_modifier=True) == (MOD_SHIFT, 0x25)
    for bad in ("", "Shift", "UnknownKey", "Esc+Enter"):
        with pytest.raises(ValueError):
            parse_hotkey(bad, allow_no_modifier=True)


def test_hotkey_manager_register_bare_key_only_with_flag(qapp: QApplication) -> None:
    """单键默认注册失败；传 allow_no_modifier=True 时以 MOD_NOREPEAT 注册并能正常注销。"""
    registered: list[tuple[int, int, int]] = []
    unregistered: list[int] = []

    def fake_register(_hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        registered.append((hotkey_id, modifiers, vk))
        return True

    def fake_unregister(_hwnd: int, hotkey_id: int) -> bool:
        unregistered.append(hotkey_id)
        return True

    mgr = HotkeyManager(qapp, register_fn=fake_register, unregister_fn=fake_unregister)
    assert mgr.register("probe_cancel", "Esc", lambda: None) is False
    assert registered == []

    fired: list[str] = []
    assert mgr.register("probe_cancel", "Esc", lambda: fired.append("esc"), allow_no_modifier=True)
    assert len(registered) == 1
    hotkey_id, modifiers, vk = registered[0]
    assert modifiers == MOD_NOREPEAT
    assert vk == 0x1B

    assert mgr._handle_hotkey_id(hotkey_id) is True
    assert fired == ["esc"]

    assert mgr.unregister("probe_cancel") is True
    assert unregistered == [hotkey_id]
    mgr.unregister_all()


def test_hotkey_manager_repeat_flag_omits_norepeat(qapp: QApplication) -> None:
    """repeat=True 时不附带 MOD_NOREPEAT（按住方向键可连续触发）；默认仍附带。"""
    registered: list[tuple[int, int, int]] = []

    def fake_register(_hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        registered.append((hotkey_id, modifiers, vk))
        return True

    mgr = HotkeyManager(qapp, register_fn=fake_register, unregister_fn=lambda _h, _i: True)
    assert mgr.register("fine_left", "Left", lambda: None, allow_no_modifier=True, repeat=True)
    assert mgr.register("fine_shift_left", "Shift+Left", lambda: None, repeat=True)
    assert mgr.register("fit", "Ctrl+Alt+F", lambda: None)
    assert [(m, vk) for _i, m, vk in registered] == [
        (0, 0x25),
        (MOD_SHIFT, 0x25),
        (MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, ord("F")),
    ]
    # 同名同组合键但 repeat 改变：重新向系统注册
    assert mgr.register("fit", "Ctrl+Alt+F", lambda: None, repeat=True)
    assert registered[-1][1:] == (MOD_CONTROL | MOD_ALT, ord("F"))
    mgr.unregister_all()
