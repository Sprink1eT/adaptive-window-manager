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
    DEFAULT_HOTKEY_CYCLE_STACK_BACK,
    DEFAULT_HOTKEY_FIT,
    DEFAULT_HOTKEY_OPEN_SETTINGS,
    DEFAULT_HOTKEY_REPROBE,
    DEFAULT_HOTKEY_SAVE,
    DEFAULT_HOTKEY_TOGGLE_CAPSULE,
    DEFAULT_HOTKEY_UNDO,
    DEFAULT_HOTKEY_VIDEO_FIT,
    DEFAULT_HOTKEYS,
    ERROR_HOTKEY_ALREADY_REGISTERED,
    MOD_ALT,
    MOD_CONTROL,
    MOD_NOREPEAT,
    MOD_SHIFT,
    MOD_WIN,
    WM_HOTKEY,
    HotkeyManager,
    HotkeyProbe,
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
    """默认快捷键常量应与 52a/51a 规格一致、无 F 区/`/导航区且全部可解析。"""
    assert DEFAULT_HOTKEY_FIT == "Ctrl+Alt+F"
    assert DEFAULT_HOTKEY_REPROBE == "Ctrl+Alt+Shift+F"
    assert DEFAULT_HOTKEY_SAVE == "Ctrl+Alt+S"
    assert DEFAULT_HOTKEY_UNDO == "Ctrl+Alt+Z"
    assert DEFAULT_HOTKEY_CYCLE_STACK == "Ctrl+Alt+."
    assert DEFAULT_HOTKEY_CYCLE_STACK_BACK == "Ctrl+Alt+,"
    assert DEFAULT_HOTKEY_ARRANGE == "Ctrl+Alt+L"
    assert DEFAULT_HOTKEY_VIDEO_FIT == "Ctrl+Alt+V"
    assert DEFAULT_HOTKEY_TOGGLE_CAPSULE == "Ctrl+Alt+E"
    assert DEFAULT_HOTKEY_OPEN_SETTINGS == "Ctrl+Alt+O"
    assert DEFAULT_HOTKEYS == {
        "fit": "Ctrl+Alt+F",
        "reprobe": "Ctrl+Alt+Shift+F",
        "save": "Ctrl+Alt+S",
        "undo": "Ctrl+Alt+Z",
        "cycle_stack": "Ctrl+Alt+.",
        "cycle_stack_back": "Ctrl+Alt+,",
        "arrange": "Ctrl+Alt+L",
        "video_fit": "Ctrl+Alt+V",
        "toggle_capsule": "Ctrl+Alt+E",
        "open_settings": "Ctrl+Alt+O",
    }

    assert parse_hotkey(DEFAULT_HOTKEY_FIT) == (MOD_CONTROL | MOD_ALT, ord("F"))
    assert parse_hotkey(DEFAULT_HOTKEY_REPROBE) == (
        MOD_CONTROL | MOD_ALT | MOD_SHIFT,
        ord("F"),
    )
    assert parse_hotkey(DEFAULT_HOTKEY_SAVE) == (MOD_CONTROL | MOD_ALT, ord("S"))
    assert parse_hotkey(DEFAULT_HOTKEY_UNDO) == (MOD_CONTROL | MOD_ALT, ord("Z"))
    assert parse_hotkey(DEFAULT_HOTKEY_CYCLE_STACK) == (MOD_CONTROL | MOD_ALT, 0xBE)
    assert parse_hotkey(DEFAULT_HOTKEY_CYCLE_STACK_BACK) == (MOD_CONTROL | MOD_ALT, 0xBC)
    assert parse_hotkey(DEFAULT_HOTKEY_ARRANGE) == (MOD_CONTROL | MOD_ALT, ord("L"))
    assert parse_hotkey(DEFAULT_HOTKEY_VIDEO_FIT) == (MOD_CONTROL | MOD_ALT, ord("V"))
    assert parse_hotkey(DEFAULT_HOTKEY_TOGGLE_CAPSULE) == (MOD_CONTROL | MOD_ALT, ord("E"))
    assert parse_hotkey(DEFAULT_HOTKEY_OPEN_SETTINGS) == (MOD_CONTROL | MOD_ALT, ord("O"))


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


# ---------------------------------------------------------------------------
# 任务 52a：可用性探测、就近推荐、录制暂挂/恢复与重置
# ---------------------------------------------------------------------------


def test_probe_combo_covers_all_statuses(qapp: QApplication) -> None:
    """probe_combo 应准确区分 INVALID / INTERNAL / EXTERNAL / ERROR / OK。"""
    external_occupied: set[tuple[int, int]] = {
        (MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, ord("W")),
    }
    active_ids: dict[int, tuple[int, int]] = {}
    probe_calls: list[tuple[str, int]] = []
    last_err = 0

    def fake_register(_hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        nonlocal last_err
        key = (modifiers, vk)
        if key in external_occupied or key in active_ids.values():
            last_err = ERROR_HOTKEY_ALREADY_REGISTERED
            probe_calls.append(("reg_fail", hotkey_id))
            return False
        if vk == ord("Q"):
            last_err = 5  # 模拟非 1409 的系统错误（例如 ERROR_ACCESS_DENIED）
            probe_calls.append(("reg_err", hotkey_id))
            return False
        active_ids[hotkey_id] = key
        probe_calls.append(("reg_ok", hotkey_id))
        return True

    def fake_unregister(_hwnd: int, hotkey_id: int) -> bool:
        probe_calls.append(("unreg", hotkey_id))
        return active_ids.pop(hotkey_id, None) is not None

    mgr = HotkeyManager(
        qapp,
        register_fn=fake_register,
        unregister_fn=fake_unregister,
        last_error_fn=lambda: last_err,
    )
    assert mgr.register("fit", "Ctrl+Alt+F", lambda: None)
    assert mgr.register("save", "Ctrl+Alt+S", lambda: None)

    # 1. 非法格式与无修饰键 / 仅 Shift 均判为 INVALID
    for bad in ("", "   ", "F", "Esc", "Shift+F", "Ctrl+UnknownKey"):
        assert mgr.probe_combo(bad) is HotkeyProbe.INVALID

    # 2. 本程序内部重复 -> INTERNAL（支持 ignore 与 draft_hotkeys）
    assert mgr.probe_combo("Ctrl+Alt+F") is HotkeyProbe.INTERNAL
    # 忽略自己时，因为当前已在管理器占用，直接返回 OK 且不重复试探 RegisterHotKey
    calls_before = len(probe_calls)
    assert mgr.probe_combo("Ctrl+Alt+F", ignore="fit") is HotkeyProbe.OK
    assert len(probe_calls) == calls_before

    # 草稿里把 fit 改成了 Ctrl+Alt+G，则 Ctrl+Alt+G 冲突而 Ctrl+Alt+F 不再冲突
    draft = {"fit": "Ctrl+Alt+G", "save": "Ctrl+Alt+S"}
    assert mgr.probe_combo("Ctrl+Alt+G", ignore="save", draft_hotkeys=draft) is HotkeyProbe.INTERNAL
    assert mgr.probe_combo("Ctrl+Alt+F", ignore="save", draft_hotkeys=draft) is HotkeyProbe.OK

    # 3. 外部占用 (1409) -> EXTERNAL；其他错误码 -> ERROR
    assert mgr.probe_combo("Ctrl+Alt+W", ignore="fit") is HotkeyProbe.EXTERNAL
    assert mgr.probe_combo("Ctrl+Alt+Q", ignore="fit") is HotkeyProbe.ERROR

    # 4. 未被占用的新组合：用临时 ID 试探并立刻注销，不残留进管理器
    count_before = len(active_ids)
    assert mgr.probe_combo("Ctrl+Alt+K", ignore="fit") is HotkeyProbe.OK
    assert len(active_ids) == count_before
    assert probe_calls[-2][0] == "reg_ok"
    assert probe_calls[-1] == ("unreg", probe_calls[-2][1])

    mgr.unregister_all()


def test_suggest_alternatives_are_available_and_75_safe(qapp: QApplication) -> None:
    """suggest_alternatives 应返回指定数量的可用组合，且不含 F 区/`/导航区/方向键。"""
    # 占用原组合与第一顺位备选，验证能继续往下找
    occupied: set[tuple[int, int]] = {
        (MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, ord("L")),
        (MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, ord("L")),
    }
    active_ids: dict[int, tuple[int, int]] = {}

    def fake_register(_hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        key = (modifiers, vk)
        if key in occupied or key in active_ids.values():
            return False
        active_ids[hotkey_id] = key
        return True

    mgr = HotkeyManager(
        qapp,
        register_fn=fake_register,
        unregister_fn=lambda _h, hid: active_ids.pop(hid, None) is not None,
    )
    assert mgr.register("fit", "Ctrl+Alt+F", lambda: None)

    alts = mgr.suggest_alternatives("Ctrl+Alt+L", limit=3, ignore="arrange")
    assert len(alts) == 3
    assert len(set(alts)) == 3
    forbidden_vks = set(range(0x70, 0x88)) | {
        0xC0,
        0x21,
        0x22,
        0x23,
        0x24,
        0x25,
        0x26,
        0x27,
        0x28,
        0x2D,
        0x2E,
    }
    for alt in alts:
        mods, vk = parse_hotkey(alt)
        assert mods & (MOD_CONTROL | MOD_ALT | MOD_WIN)
        assert vk not in forbidden_vks
        assert mgr.probe_combo(alt, ignore="arrange") is HotkeyProbe.OK

    # 当原组合包含 F 区或反引号时，推荐结果也必须满足 75% 安全
    from_f_key = mgr.suggest_alternatives("Ctrl+Alt+F1", limit=2)
    assert len(from_f_key) == 2
    for alt in from_f_key:
        _, vk = parse_hotkey(alt)
        assert vk not in forbidden_vks

    mgr.unregister_all()


def test_suspend_for_recording_keeps_temp_keys_and_reports_resume_failures(
    qapp: QApplication,
) -> None:
    """录制期仅暂挂持久具名热键，保留探测/微调单键热键；恢复失败时返回失败列表。"""
    active_ids: dict[int, tuple[int, int]] = {}
    stolen: set[tuple[int, int]] = set()
    fired: list[str] = []

    def fake_register(_hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        key = (modifiers, vk)
        if key in stolen or key in active_ids.values():
            return False
        active_ids[hotkey_id] = key
        return True

    mgr = HotkeyManager(
        qapp,
        register_fn=fake_register,
        unregister_fn=lambda _h, hid: active_ids.pop(hid, None) is not None,
    )
    assert mgr.register("fit", "Ctrl+Alt+F", lambda: fired.append("fit"))
    assert mgr.register("save", "Ctrl+Alt+S", lambda: fired.append("save"))
    # 探测期临时单键热键 Esc
    assert mgr.register("probe_cancel", "Esc", lambda: fired.append("esc"), allow_no_modifier=True)
    assert len(active_ids) == 3

    mgr.suspend_for_recording()
    # 重复暂挂幂等
    mgr.suspend_for_recording()
    # 持久热键已释放，Esc 仍保留
    assert "fit" not in mgr._by_name
    assert "save" not in mgr._by_name
    assert "probe_cancel" in mgr._by_name
    esc_id = mgr._by_name["probe_cancel"].hotkey_id
    assert mgr._handle_hotkey_id(esc_id) is True
    assert fired == ["esc"]

    # 暂挂期间 Ctrl+Alt+F 可以被 probe_combo 试探出来（自己不再挡自己）
    assert mgr.probe_combo("Ctrl+Alt+F", ignore="fit") is HotkeyProbe.OK
    # 不忽略 fit 时仍然知道内部冲突
    assert mgr.probe_combo("Ctrl+Alt+F") is HotkeyProbe.INTERNAL

    # 模拟暂挂期间外部程序抢走了 Ctrl+Alt+S
    stolen.add((MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, ord("S")))
    failed = mgr.resume_after_recording()
    assert failed == ["save"]
    assert "fit" in mgr._by_name
    assert "save" not in mgr._by_name
    assert "probe_cancel" in mgr._by_name

    # 恢复后的 fit 回调仍正常可用
    fit_id = mgr._by_name["fit"].hotkey_id
    assert mgr._handle_hotkey_id(fit_id) is True
    assert fired == ["esc", "fit"]
    assert mgr.resume_after_recording() == []

    mgr.unregister_all()


def test_reset_hotkeys_on_manager(qapp: QApplication) -> None:
    """reset_hotkeys 应能恢复单个或全部已注册持久热键到 DEFAULT_HOTKEYS。"""
    active_ids: dict[int, tuple[int, int]] = {}
    occupied: set[tuple[int, int]] = set()

    def fake_register(_hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        key = (modifiers, vk)
        if key in occupied or key in active_ids.values():
            return False
        active_ids[hotkey_id] = key
        return True

    mgr = HotkeyManager(
        qapp,
        register_fn=fake_register,
        unregister_fn=lambda _h, hid: active_ids.pop(hid, None) is not None,
    )
    assert mgr.register("fit", "Ctrl+Alt+G", lambda: None)
    assert mgr.register("cycle_stack", "Ctrl+Alt+J", lambda: None)

    assert mgr.reset_hotkeys(["fit"]) == []
    assert mgr._by_name["fit"].combo == DEFAULT_HOTKEY_FIT
    assert mgr._by_name["cycle_stack"].combo == "Ctrl+Alt+J"

    # 若默认键恰好被外部占用，reset_hotkeys 返回失败动作名
    occupied.add((MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0xBE))  # Ctrl+Alt+.
    assert mgr.reset_hotkeys() == ["cycle_stack"]
    mgr.unregister_all()


def test_reset_hotkeys_handles_swapped_defaults(qapp: QApplication) -> None:
    """两动作互换默认组合键后调用 reset_hotkeys() 应先统一释放再重绑并全部成功恢复。"""
    active_ids: dict[int, tuple[int, int]] = {}
    fired: list[str] = []

    def fake_register(_hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
        key = (modifiers, vk)
        if key in active_ids.values():
            return False
        active_ids[hotkey_id] = key
        return True

    mgr = HotkeyManager(
        qapp,
        register_fn=fake_register,
        unregister_fn=lambda _h, hid: active_ids.pop(hid, None) is not None,
    )
    # 互换 fit <-> save，以及部分重置 cycle_stack <-> cycle_stack_back
    assert mgr.register("fit", DEFAULT_HOTKEY_SAVE, lambda: fired.append("fit"))
    assert mgr.register("save", DEFAULT_HOTKEY_FIT, lambda: fired.append("save"))
    assert mgr.register(
        "cycle_stack", DEFAULT_HOTKEY_CYCLE_STACK_BACK, lambda: fired.append("next")
    )
    assert mgr.register(
        "cycle_stack_back", DEFAULT_HOTKEY_CYCLE_STACK, lambda: fired.append("prev")
    )

    assert mgr.reset_hotkeys(["fit", "save"]) == []
    assert mgr._by_name["fit"].combo == DEFAULT_HOTKEY_FIT
    assert mgr._by_name["save"].combo == DEFAULT_HOTKEY_SAVE
    assert mgr._by_name["cycle_stack"].combo == DEFAULT_HOTKEY_CYCLE_STACK_BACK
    assert mgr._by_name["cycle_stack_back"].combo == DEFAULT_HOTKEY_CYCLE_STACK

    assert mgr.reset_hotkeys() == []
    assert mgr._by_name["cycle_stack"].combo == DEFAULT_HOTKEY_CYCLE_STACK
    assert mgr._by_name["cycle_stack_back"].combo == DEFAULT_HOTKEY_CYCLE_STACK_BACK

    # 验证恢复后的回调仍正确对应原动作
    assert mgr._handle_hotkey_id(mgr._by_name["fit"].hotkey_id) is True
    assert mgr._handle_hotkey_id(mgr._by_name["save"].hotkey_id) is True
    assert fired == ["fit", "save"]
    mgr.unregister_all()


def test_resume_exception_does_not_prevent_other_restores(qapp: QApplication) -> None:
    def register(_h: int, _id: int, _mods: int, vk: int) -> bool:
        if failing and vk == ord("F"):
            raise OSError("registration failed")
        return True

    failing = False
    mgr = HotkeyManager(qapp, register_fn=register, unregister_fn=lambda _h, _id: True)
    assert mgr.register("fit", "Ctrl+Alt+F", lambda: None)
    assert mgr.register("save", "Ctrl+Alt+S", lambda: None)
    mgr.suspend_for_recording()
    failing = True
    assert mgr.resume_after_recording() == ["fit"]
    assert "save" in mgr._by_name
    mgr.unregister_all()


def test_reset_failure_restores_all_previous_bindings(qapp: QApplication) -> None:
    active: dict[int, tuple[int, int]] = {}

    def register(_h: int, hid: int, mods: int, vk: int) -> bool:
        if vk == ord("F") or (mods, vk) in active.values():
            return False
        active[hid] = (mods, vk)
        return True

    mgr = HotkeyManager(
        qapp, register_fn=register, unregister_fn=lambda _h, i: active.pop(i, None) is not None
    )
    assert mgr.register("fit", "Ctrl+Alt+G", lambda: None)
    assert mgr.register("save", "Ctrl+Alt+H", lambda: None)
    assert mgr.reset_hotkeys() == ["fit"]
    assert {n: e.combo for n, e in mgr._by_name.items()} == {
        "fit": "Ctrl+Alt+G",
        "save": "Ctrl+Alt+H",
    }
    mgr.unregister_all()
