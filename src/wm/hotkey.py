"""全局热键管理模块。

基于 Win32 ``RegisterHotKey`` 与 PySide6 ``QAbstractNativeEventFilter``，
在 Qt 主事件循环中直接接收 ``WM_HOTKEY`` 消息并分发回调，避免轮询和另开线程。
"""

from __future__ import annotations

import contextlib
import ctypes
import logging
import sys
from collections.abc import Callable
from ctypes import wintypes
from dataclasses import dataclass
from typing import Final

from PySide6.QtCore import QAbstractNativeEventFilter, QByteArray, QCoreApplication

logger = logging.getLogger(__name__)

# Win32 热键消息与修饰键常量
WM_HOTKEY: Final[int] = 0x0312
MOD_ALT: Final[int] = 0x0001
MOD_CONTROL: Final[int] = 0x0002
MOD_SHIFT: Final[int] = 0x0004
MOD_WIN: Final[int] = 0x0008
MOD_NOREPEAT: Final[int] = 0x4000

# Win32 应用程序可用热键 ID 合法区间：0x0000 ~ 0xBFFF（预留 0 不用）
_MIN_HOTKEY_ID: Final[int] = 1
_MAX_HOTKEY_ID: Final[int] = 0xBFFF

# 默认快捷键常量（与 docs/plan.md、docs/tasks/03-hotkey-tray.md 保持一致）
DEFAULT_HOTKEY_FIT: Final[str] = "Ctrl+Alt+F"
DEFAULT_HOTKEY_REPROBE: Final[str] = "Ctrl+Alt+Shift+F"
DEFAULT_HOTKEY_SAVE: Final[str] = "Ctrl+Alt+S"
DEFAULT_HOTKEY_UNDO: Final[str] = "Ctrl+Alt+Z"
DEFAULT_HOTKEY_CYCLE_STACK: Final[str] = "Ctrl+Alt+`"
DEFAULT_HOTKEY_CYCLE_STACK_BACK: Final[str] = "Ctrl+Alt+Shift+`"
DEFAULT_HOTKEY_ARRANGE: Final[str] = "Ctrl+Alt+L"
DEFAULT_HOTKEY_VIDEO_FIT: Final[str] = "Ctrl+Alt+V"

DEFAULT_HOTKEYS: Final[dict[str, str]] = {
    "fit": DEFAULT_HOTKEY_FIT,
    "reprobe": DEFAULT_HOTKEY_REPROBE,
    "save": DEFAULT_HOTKEY_SAVE,
    "undo": DEFAULT_HOTKEY_UNDO,
    "cycle_stack": DEFAULT_HOTKEY_CYCLE_STACK,
    "cycle_stack_back": DEFAULT_HOTKEY_CYCLE_STACK_BACK,
    "arrange": DEFAULT_HOTKEY_ARRANGE,
    "video_fit": DEFAULT_HOTKEY_VIDEO_FIT,
}

# 修饰键别名映射表（统一转为小写匹配）
_MODIFIER_MAP: Final[dict[str, int]] = {
    "ctrl": MOD_CONTROL,
    "control": MOD_CONTROL,
    "alt": MOD_ALT,
    "shift": MOD_SHIFT,
    "win": MOD_WIN,
    "meta": MOD_WIN,
    "super": MOD_WIN,
}

# 常用功能键与命名主键的 Win32 虚拟键码（VK_*）映射
_NAMED_VK_MAP: Final[dict[str, int]] = {
    "space": 0x20,
    "enter": 0x0D,
    "return": 0x0D,
    "tab": 0x09,
    "esc": 0x1B,
    "escape": 0x1B,
    "backspace": 0x08,
    "back": 0x08,
    "delete": 0x2E,
    "del": 0x2E,
    "insert": 0x2D,
    "ins": 0x2D,
    "home": 0x24,
    "end": 0x23,
    "pageup": 0x21,
    "pgup": 0x21,
    "pagedown": 0x22,
    "pgdn": 0x22,
    "up": 0x26,
    "down": 0x28,
    "left": 0x25,
    "right": 0x27,
    "plus": 0xBB,
    "equal": 0xBB,
    "=": 0xBB,
    "minus": 0xBD,
    "-": 0xBD,
    "comma": 0xBC,
    ",": 0xBC,
    "period": 0xBE,
    ".": 0xBE,
    "slash": 0xBF,
    "/": 0xBF,
    "backslash": 0xDC,
    "\\": 0xDC,
    "semicolon": 0xBA,
    ";": 0xBA,
    "quote": 0xDE,
    "'": 0xDE,
    "backquote": 0xC0,
    "`": 0xC0,
    "lbracket": 0xDB,
    "[": 0xDB,
    "rbracket": 0xDD,
    "]": 0xDD,
}

# 类型别名：便于单元测试注入 mock 注册/注销函数
RegisterHotKeyFn = Callable[[int, int, int, int], bool]
UnregisterHotKeyFn = Callable[[int, int], bool]

_user32_dll: ctypes.WinDLL | None = None


def _get_user32() -> ctypes.WinDLL:
    """惰性加载独立的 user32 句柄并配置参数类型，避免污染全局 ctypes.windll。"""
    global _user32_dll
    if sys.platform != "win32":
        raise RuntimeError("全局热键仅支持 Windows 平台")
    if _user32_dll is None:
        dll = ctypes.WinDLL("user32", use_last_error=True)
        dll.RegisterHotKey.argtypes = [
            wintypes.HWND,
            ctypes.c_int,
            wintypes.UINT,
            wintypes.UINT,
        ]
        dll.RegisterHotKey.restype = wintypes.BOOL
        dll.UnregisterHotKey.argtypes = [wintypes.HWND, ctypes.c_int]
        dll.UnregisterHotKey.restype = wintypes.BOOL
        _user32_dll = dll
    return _user32_dll


def _win32_register_hotkey(hwnd: int, hotkey_id: int, modifiers: int, vk: int) -> bool:
    """调用 Win32 RegisterHotKey 注册热键。"""
    return bool(_get_user32().RegisterHotKey(hwnd, hotkey_id, modifiers, vk))


def _win32_unregister_hotkey(hwnd: int, hotkey_id: int) -> bool:
    """调用 Win32 UnregisterHotKey 注销热键。"""
    return bool(_get_user32().UnregisterHotKey(hwnd, hotkey_id))


def _parse_primary_key(token: str) -> int | None:
    """将单个主键名称解析为 Win32 虚拟键码（VK_*），无法识别时返回 None。"""
    lower = token.lower()
    if lower in _NAMED_VK_MAP:
        return _NAMED_VK_MAP[lower]

    # 单个 ASCII 字母或数字：Win32 虚拟键码与其大写 ASCII 码一致
    if len(token) == 1 and token.isascii():
        upper = token.upper()
        if "A" <= upper <= "Z" or "0" <= upper <= "9":
            return ord(upper)

    # 功能键 F1 ~ F24（VK_F1 = 0x70）
    if lower.startswith("f") and lower[1:].isascii() and lower[1:].isdigit():
        num = int(lower[1:])
        if 1 <= num <= 24:
            return 0x70 + (num - 1)

    return None


def parse_hotkey(combo: str, *, allow_no_modifier: bool = False) -> tuple[int, int]:
    """将人类可读的组合键字符串解析为 Win32 ``(modifiers, vk)``。

    支持的修饰键包括 ``Ctrl``（``Control``）、``Alt``、``Shift``、``Win``（``Meta``/``Super``）；
    支持的主键包括英文字母 ``A-Z``、数字 ``0-9``、功能键 ``F1-F24`` 及常见命名键
    （如 ``Space``、``Enter``、``Tab``、``Esc``、方向键等）。

    注意：本函数返回的 ``modifiers`` 仅包含按键修饰位（``MOD_CONTROL`` 等），
    不包含 ``MOD_NOREPEAT``；``HotkeyManager.register`` 在调用 ``RegisterHotKey``
    时会自动附带 ``MOD_NOREPEAT`` 以避免长按重复触发。

    Args:
        combo: 组合键字符串，例如 ``"Ctrl+Alt+F"``、``"Ctrl+Alt+Shift+F"``。
        allow_no_modifier: 是否允许不带修饰键的单键（如 ``"Esc"``、``"Left"``、``"Enter"``）。
            默认 ``False``：常驻快捷键必须带修饰键，否则会把普通按键从所有程序里“抢走”。
            只有探测 / 微调期间临时注册、用完立刻注销的按键才应传 ``True``。

    Returns:
        二元组 ``(modifiers, vk)``，分别为 Win32 修饰键位掩码和虚拟键码。

    Raises:
        ValueError: 当组合键为空、包含非法键名、重复修饰键、缺少修饰键
            （且未开启 ``allow_no_modifier``）或主键数量不为 1 时抛出。
    """
    if not isinstance(combo, str) or not combo.strip():
        raise ValueError("组合键不能为空")

    raw_parts = combo.split("+")
    modifiers = 0
    vk: int | None = None

    for raw in raw_parts:
        token = raw.strip()
        if not token:
            raise ValueError(f"组合键包含空项: {combo!r}")

        lower = token.lower()
        if lower in _MODIFIER_MAP:
            flag = _MODIFIER_MAP[lower]
            if modifiers & flag:
                raise ValueError(f"组合键包含重复修饰键 {token!r}: {combo!r}")
            modifiers |= flag
            continue

        parsed_vk = _parse_primary_key(token)
        if parsed_vk is None:
            raise ValueError(f"不支持的按键 {token!r}: {combo!r}")
        if vk is not None:
            raise ValueError(f"组合键只能包含一个主键: {combo!r}")
        vk = parsed_vk

    if modifiers == 0 and not allow_no_modifier:
        raise ValueError(f"全局组合键必须至少包含一个修饰键: {combo!r}")
    if vk is None:
        raise ValueError(f"组合键缺少主键: {combo!r}")

    return modifiers, vk


@dataclass
class _RegisteredHotkey:
    """已注册热键的内部记录。"""

    name: str
    hotkey_id: int
    combo: str
    modifiers: int
    vk: int
    callback: Callable[[], None]
    repeat: bool = False


class _WinHotkeyEventFilter(QAbstractNativeEventFilter):
    """接入 Qt 主事件循环的 Win32 原生消息过滤器。

    在 64 位 Windows 上直接从 ``windows_generic_MSG`` 的指针地址还原
    ``ctypes.wintypes.MSG``，仅拦截属于本管理器的 ``WM_HOTKEY``。
    """

    def __init__(self, manager: HotkeyManager) -> None:
        super().__init__()
        self._manager = manager

    def nativeEventFilter(
        self,
        eventType: QByteArray | bytes | bytearray | memoryview,
        message: int,
    ) -> object:
        """处理 Qt 分发的底层平台事件。"""
        # 仅关注 Windows 通用消息结构体（MSG*）
        event_bytes = (
            bytes(eventType.data()) if isinstance(eventType, QByteArray) else bytes(eventType)
        )
        if event_bytes != b"windows_generic_MSG":
            return False, 0

        # PySide6 传入的 message 为 shiboken6.VoidPtr，转 int 即为 64 位指针地址
        addr = int(message)
        if addr == 0:
            return False, 0

        msg = wintypes.MSG.from_address(addr)
        if msg.message != WM_HOTKEY:
            return False, 0

        hotkey_id = int(msg.wParam)
        if self._manager._handle_hotkey_id(hotkey_id):
            return True, 0
        return False, 0


class HotkeyManager:
    """Windows 全局快捷键注册与分发管理器。

    基于 Win32 ``RegisterHotKey`` 在 Qt 事件循环中接收 ``WM_HOTKEY`` 消息并调用回调，
    不额外创建消息循环线程。
    """

    def __init__(
        self,
        app: QCoreApplication | None = None,
        *,
        register_fn: RegisterHotKeyFn | None = None,
        unregister_fn: UnregisterHotKeyFn | None = None,
    ) -> None:
        """初始化热键管理器。

        Args:
            app: 可选的 Qt 应用实例；为 ``None`` 时在首次注册热键时自动使用
                ``QCoreApplication.instance()``。
            register_fn: 可选底层注册函数（供测试 mock），默认调用 Win32 ``RegisterHotKey``。
            unregister_fn: 可选底层注销函数（供测试 mock），默认调用 Win32 ``UnregisterHotKey``。
        """
        self._app = app
        self._register_fn: RegisterHotKeyFn = register_fn or _win32_register_hotkey
        self._unregister_fn: UnregisterHotKeyFn = unregister_fn or _win32_unregister_hotkey
        self._paused: bool = False
        self._next_id: int = _MIN_HOTKEY_ID
        self._by_name: dict[str, _RegisteredHotkey] = {}
        self._by_id: dict[int, _RegisteredHotkey] = {}
        self._event_filter: _WinHotkeyEventFilter | None = None
        self._installed_app: QCoreApplication | None = None

    @property
    def paused(self) -> bool:
        """当前是否处于暂停状态。暂停时收到 ``WM_HOTKEY`` 不会触发任何回调。"""
        return self._paused

    def set_paused(self, paused: bool) -> None:
        """设置热键暂停状态。

        暂停时保留系统热键注册（避免恢复时被其他软件抢占），仅在分发层静默忽略触发。

        Args:
            paused: ``True`` 表示暂停响应快捷键，``False`` 表示恢复响应。
        """
        self._paused = bool(paused)

    def _allocate_id(self) -> int | None:
        """在 ``1..0xBFFF`` 范围内分配一个未被占用的热键 ID。"""
        span = _MAX_HOTKEY_ID - _MIN_HOTKEY_ID + 1
        for offset in range(span):
            candidate = _MIN_HOTKEY_ID + ((self._next_id - _MIN_HOTKEY_ID + offset) % span)
            if candidate not in self._by_id:
                self._next_id = _MIN_HOTKEY_ID if candidate >= _MAX_HOTKEY_ID else candidate + 1
                return candidate
        return None

    def _ensure_event_filter_installed(self) -> None:
        """确保原生事件过滤器已挂载到 Qt 主应用实例（保持强引用防 GC 回收）。"""
        if self._event_filter is not None and self._installed_app is not None:
            return
        app = self._app if self._app is not None else QCoreApplication.instance()
        if app is None:
            return
        event_filter = _WinHotkeyEventFilter(self)
        app.installNativeEventFilter(event_filter)
        self._event_filter = event_filter
        self._installed_app = app

    def _remove_event_filter(self) -> None:
        """安全卸载已安装的原生事件过滤器。"""
        if self._event_filter is None:
            return
        app = self._installed_app
        self._installed_app = None
        event_filter = self._event_filter
        self._event_filter = None
        if app is None:
            return
        # 应用退出阶段 C++ 侧 QCoreApplication 可能已析构，安全忽略 RuntimeError
        with contextlib.suppress(RuntimeError):
            app.removeNativeEventFilter(event_filter)

    def _handle_hotkey_id(self, hotkey_id: int) -> bool:
        """按系统热键 ID 分发回调。

        Returns:
            若 ``hotkey_id`` 属于本管理器返回 ``True``（暂停时亦消费但不调用回调）；
            否则返回 ``False``，交由其他过滤器继续处理。
        """
        entry = self._by_id.get(hotkey_id)
        if entry is None:
            return False
        if self._paused:
            logger.debug("热键 %s（%s）在暂停状态下被忽略", entry.name, entry.combo)
            return True
        try:
            entry.callback()
        except Exception:
            # 防止用户回调异常穿透 Qt 原生事件过滤器导致未定义行为
            logger.exception("执行热键 %s（%s）回调时发生未捕获异常", entry.name, entry.combo)
        return True

    def register(
        self,
        name: str,
        combo: str,
        callback: Callable[[], None],
        *,
        allow_no_modifier: bool = False,
        repeat: bool = False,
    ) -> bool:
        """注册一个全局快捷键并绑定触发回调。

        若 ``name`` 已注册相同组合键，会原地更新其回调；若更换为新组合键，
        会先尝试注册新组合键成功后再注销旧组合键，保证失败时不破坏原有绑定。

        Args:
            name: 热键的唯一逻辑名称（例如 ``"fit"``、``"reprobe"``、``"save"``、``"undo"``）。
            combo: 组合键字符串（例如 ``"Ctrl+Alt+F"``、``"Ctrl+Alt+Shift+F"``）。
            callback: 按下该快捷键时在主线程触发的无参回调函数。
            allow_no_modifier: 是否允许注册不带修饰键的单键（``RegisterHotKey`` 的
                modifiers 只剩 ``MOD_NOREPEAT``）。注册成功后该键在所有程序里都会被本程序截走，
                所以只用于探测期间的 Esc、微调期间的方向键 / Enter 这类“临时热键”，
                并且调用方必须在用完后立刻 ``unregister``。
            repeat: 是否允许按住不放时连续触发。默认 ``False``（附带 ``MOD_NOREPEAT``，
                避免长按 Ctrl+Alt+F 连续适配）；微调时的方向键传 ``True``，按住即可连续调整。

        Returns:
            注册成功返回 ``True``；若热键已被系统或其他应用占用或格式非法返回 ``False``。
        """
        if not isinstance(name, str) or not name.strip():
            logger.warning("热键名称不能为空")
            return False

        try:
            modifiers, vk = parse_hotkey(combo, allow_no_modifier=allow_no_modifier)
        except ValueError as exc:
            logger.warning("解析快捷键 %r 失败: %s", combo, exc)
            return False

        existing = self._by_name.get(name)
        if (
            existing is not None
            and existing.modifiers == modifiers
            and existing.vk == vk
            and existing.repeat == repeat
        ):
            existing.combo = combo
            existing.callback = callback
            self._ensure_event_filter_installed()
            return True
        if existing is not None and existing.modifiers == modifiers and existing.vk == vk:
            # 只改了 repeat：系统不允许同一组合键注册两次，必须先注销旧的再重新注册
            self.unregister(name)
            existing = None

        hotkey_id = self._allocate_id()
        if hotkey_id is None:
            logger.error("可用热键 ID 已耗尽，无法注册 %s（%s）", name, combo)
            return False

        # 默认附带 MOD_NOREPEAT，避免长按快捷键时系统连续派发多次 WM_HOTKEY
        fs_modifiers = modifiers if repeat else modifiers | MOD_NOREPEAT
        if not self._register_fn(0, hotkey_id, fs_modifiers, vk):
            logger.warning("全局快捷键 %s（%s）注册失败，可能已被其他程序占用", name, combo)
            return False

        entry = _RegisteredHotkey(
            name=name,
            hotkey_id=hotkey_id,
            combo=combo,
            modifiers=modifiers,
            vk=vk,
            callback=callback,
            repeat=repeat,
        )
        self._by_name[name] = entry
        self._by_id[hotkey_id] = entry

        # 同名热键更换组合键成功后再注销旧 ID
        if existing is not None:
            self._by_id.pop(existing.hotkey_id, None)
            self._unregister_fn(0, existing.hotkey_id)

        self._ensure_event_filter_installed()
        return True

    def unregister(self, name: str) -> bool:
        """按逻辑名称注销单个已注册的全局快捷键。

        Args:
            name: 注册时使用的热键逻辑名称。

        Returns:
            若该名称存在并已尝试注销返回 ``True``，否则返回 ``False``。
        """
        entry = self._by_name.pop(name, None)
        if entry is None:
            return False
        self._by_id.pop(entry.hotkey_id, None)
        self._unregister_fn(0, entry.hotkey_id)
        return True

    def unregister_all(self) -> None:
        """注销当前已注册的全部全局快捷键并释放系统热键 ID。

        同时安全移除挂载在 Qt 应用上的原生事件过滤器；本方法可重复调用（幂等）。
        应在应用退出或重新加载快捷键配置前调用，避免残留热键占用。

        Returns:
            None。
        """
        entries = list(self._by_name.values())
        self._by_name.clear()
        self._by_id.clear()
        for entry in entries:
            try:
                self._unregister_fn(0, entry.hotkey_id)
            except Exception:
                logger.exception("注销热键 %s（id=%d）失败", entry.name, entry.hotkey_id)
        self._remove_event_filter()
