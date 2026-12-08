"""全局热键管理模块。

基于 Win32 ``RegisterHotKey`` 与 PySide6 ``QAbstractNativeEventFilter``，
在 Qt 主事件循环中直接接收 ``WM_HOTKEY`` 消息并分发回调，避免轮询和另开线程。
"""

from __future__ import annotations

import contextlib
import ctypes
import logging
import sys
from collections.abc import Callable, Collection, Mapping
from ctypes import wintypes
from dataclasses import dataclass, replace
from typing import Any, Final

from PySide6.QtCore import QAbstractNativeEventFilter, QByteArray, QCoreApplication

from wm._hotkey_probe import (
    ERROR_HOTKEY_ALREADY_REGISTERED,
    MOD_ALT,
    MOD_CONTROL,
    MOD_NOREPEAT,
    MOD_SHIFT,
    MOD_WIN,
    WM_HOTKEY,
    HotkeyProbe,
    candidate_combos,
    find_internal_conflict,
    parse_hotkey,
    parse_persistent_hotkey,
)

logger = logging.getLogger(__name__)

# Win32 应用程序可用热键 ID 合法区间：0x0000 ~ 0xBFFF（预留 0 不用）
_MIN_HOTKEY_ID: Final[int] = 1
_MAX_HOTKEY_ID: Final[int] = 0xBFFF

# 默认快捷键常量（全部位于主键区，兼容 75% 及更小键盘，与 settings.py 保持一致）
DEFAULT_HOTKEY_FIT: Final[str] = "Ctrl+Alt+F"
DEFAULT_HOTKEY_REPROBE: Final[str] = "Ctrl+Alt+Shift+F"
DEFAULT_HOTKEY_SAVE: Final[str] = "Ctrl+Alt+S"
DEFAULT_HOTKEY_UNDO: Final[str] = "Ctrl+Alt+Z"
DEFAULT_HOTKEY_CYCLE_STACK: Final[str] = "Ctrl+Alt+."
DEFAULT_HOTKEY_CYCLE_STACK_BACK: Final[str] = "Ctrl+Alt+,"
DEFAULT_HOTKEY_ARRANGE: Final[str] = "Ctrl+Alt+L"
DEFAULT_HOTKEY_VIDEO_FIT: Final[str] = "Ctrl+Alt+V"
DEFAULT_HOTKEY_TOGGLE_CAPSULE: Final[str] = "Ctrl+Alt+E"
DEFAULT_HOTKEY_OPEN_SETTINGS: Final[str] = "Ctrl+Alt+O"

DEFAULT_HOTKEYS: Final[dict[str, str]] = {
    "fit": DEFAULT_HOTKEY_FIT,
    "reprobe": DEFAULT_HOTKEY_REPROBE,
    "save": DEFAULT_HOTKEY_SAVE,
    "undo": DEFAULT_HOTKEY_UNDO,
    "cycle_stack": DEFAULT_HOTKEY_CYCLE_STACK,
    "cycle_stack_back": DEFAULT_HOTKEY_CYCLE_STACK_BACK,
    "arrange": DEFAULT_HOTKEY_ARRANGE,
    "video_fit": DEFAULT_HOTKEY_VIDEO_FIT,
    "toggle_capsule": DEFAULT_HOTKEY_TOGGLE_CAPSULE,
    "open_settings": DEFAULT_HOTKEY_OPEN_SETTINGS,
}

# 类型别名：便于单元测试注入 mock 注册/注销/错误码读取函数
RegisterHotKeyFn = Callable[[int, int, int, int], bool]
UnregisterHotKeyFn = Callable[[int, int], bool]
LastErrorFn = Callable[[], int]

_user32_dll: Any = None


def _get_user32() -> Any:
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
    """调用 Win32 RegisterHotKey 注册热键，并在调用前清零线程错误码以便准确区分 1409。"""
    dll = _get_user32()
    if sys.platform == "win32":
        ctypes.set_last_error(0)
    return bool(dll.RegisterHotKey(hwnd, hotkey_id, modifiers, vk))


def _win32_unregister_hotkey(hwnd: int, hotkey_id: int) -> bool:
    """调用 Win32 UnregisterHotKey 注销热键。"""
    return bool(_get_user32().UnregisterHotKey(hwnd, hotkey_id))


def _win32_last_error() -> int:
    """读取最近一次 Win32 调用的错误码。"""
    if sys.platform != "win32":
        return 0
    return int(ctypes.get_last_error())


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
    allow_no_modifier: bool = False


class _WinHotkeyEventFilter(QAbstractNativeEventFilter):
    """接入 Qt 主事件循环的 Win32 原生消息过滤器。"""

    def __init__(self, manager: HotkeyManager) -> None:
        super().__init__()
        self._manager = manager

    def nativeEventFilter(
        self,
        eventType: QByteArray | bytes | bytearray | memoryview,
        message: int,
    ) -> object:
        """处理 Qt 分发的底层平台事件。"""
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

        if self._manager._handle_hotkey_id(int(msg.wParam)):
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
        last_error_fn: LastErrorFn | None = None,
    ) -> None:
        """初始化热键管理器。"""
        self._app = app
        self._register_fn: RegisterHotKeyFn = register_fn or _win32_register_hotkey
        self._unregister_fn: UnregisterHotKeyFn = unregister_fn or _win32_unregister_hotkey
        if last_error_fn is not None:
            self._last_error_fn: LastErrorFn = last_error_fn
        elif register_fn is not None:
            # 单元测试只注入假 register_fn 时，默认把失败视为外部占用（1409）
            self._last_error_fn = lambda: ERROR_HOTKEY_ALREADY_REGISTERED
        else:
            self._last_error_fn = _win32_last_error
        self._paused: bool = False
        self._next_id: int = _MIN_HOTKEY_ID
        self._by_name: dict[str, _RegisteredHotkey] = {}
        self._by_id: dict[int, _RegisteredHotkey] = {}
        self._suspended: dict[str, _RegisteredHotkey] = {}
        self._event_filter: _WinHotkeyEventFilter | None = None
        self._installed_app: QCoreApplication | None = None

    @property
    def paused(self) -> bool:
        """当前是否处于暂停状态。暂停时收到 ``WM_HOTKEY`` 不会触发任何回调。"""
        return self._paused

    def set_paused(self, paused: bool) -> None:
        """设置热键暂停状态（保留系统注册，仅在分发层静默忽略）。"""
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
        """按系统热键 ID 分发回调。"""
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
        """注册一个全局快捷键并绑定触发回调；改绑失败时不破坏原有绑定。"""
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
            and existing.allow_no_modifier == allow_no_modifier
        ):
            existing.combo = combo
            existing.callback = callback
            self._ensure_event_filter_installed()
            return True
        if existing is not None and existing.modifiers == modifiers and existing.vk == vk:
            # 只改了 repeat / allow_no_modifier：必须先注销旧绑定再重新注册
            self.unregister(name)
            existing = None

        hotkey_id = self._allocate_id()
        if hotkey_id is None:
            logger.error("可用热键 ID 已耗尽，无法注册 %s（%s）", name, combo)
            return False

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
            allow_no_modifier=allow_no_modifier,
        )
        self._by_name[name] = entry
        self._by_id[hotkey_id] = entry
        self._suspended.pop(name, None)

        if existing is not None:
            self._by_id.pop(existing.hotkey_id, None)
            self._unregister_fn(0, existing.hotkey_id)

        self._ensure_event_filter_installed()
        return True

    def unregister(self, name: str) -> bool:
        """按逻辑名称注销单个已注册或已暂挂的全局快捷键。"""
        entry = self._by_name.pop(name, None)
        if entry is None:
            return self._suspended.pop(name, None) is not None
        self._by_id.pop(entry.hotkey_id, None)
        self._unregister_fn(0, entry.hotkey_id)
        return True

    def unregister_all(self) -> None:
        """注销当前已注册的全部全局快捷键并释放系统热键 ID（幂等）。"""
        entries = list(self._by_name.values())
        self._by_name.clear()
        self._by_id.clear()
        self._suspended.clear()
        for entry in entries:
            try:
                self._unregister_fn(0, entry.hotkey_id)
            except Exception:
                logger.exception("注销热键 %s（id=%d）失败", entry.name, entry.hotkey_id)
        self._remove_event_filter()

    def probe_combo(
        self,
        combo: str,
        *,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> HotkeyProbe:
        """探测组合键是否可用（格式合法性 → 软件内部冲突 → 临时试探系统注册）。"""
        parsed = parse_persistent_hotkey(combo)
        if parsed is None:
            return HotkeyProbe.INVALID
        mods, vk = parsed

        active_map = {n: (e.modifiers, e.vk) for n, e in self._by_name.items()}
        suspended_map = {n: (e.modifiers, e.vk) for n, e in self._suspended.items()}
        if find_internal_conflict(
            mods,
            vk,
            ignore=ignore,
            active_entries=active_map,
            suspended_entries=suspended_map,
            draft_hotkeys=draft_hotkeys,
        ):
            return HotkeyProbe.INTERNAL

        # 若该组合当前正由本管理器自身持有（例如 ignore 动作未暂挂时），无需再向系统试探
        if any(e.modifiers == mods and e.vk == vk for e in self._by_name.values()):
            return HotkeyProbe.OK

        temp_id = self._allocate_id()
        if temp_id is None:
            return HotkeyProbe.ERROR
        return self._probe_system_slot(temp_id, mods, vk)

    def _probe_system_slot(self, temp_id: int, mods: int, vk: int) -> HotkeyProbe:
        """用临时 ID 调用底层 register_fn 试探，成功后立即注销，不留进 _by_id。"""
        try:
            ok = self._register_fn(0, temp_id, mods | MOD_NOREPEAT, vk)
        except (OSError, RuntimeError):
            logger.exception("试探快捷键注册时发生系统异常")
            return HotkeyProbe.ERROR
        if ok:
            try:
                self._unregister_fn(0, temp_id)
            except Exception:
                logger.exception("试探快捷键临时注销失败 (id=%d)", temp_id)
            return HotkeyProbe.OK
        err = self._last_error_fn()
        return HotkeyProbe.EXTERNAL if err == ERROR_HOTKEY_ALREADY_REGISTERED else HotkeyProbe.ERROR

    def suggest_alternatives(
        self,
        combo: str,
        limit: int = 3,
        *,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> list[str]:
        """优先给出就近、75% 键盘安全的可用替代组合（避开 F 区/`/导航区/方向键）。"""
        if limit <= 0:
            return []
        suggestions: list[str] = []
        for candidate in candidate_combos(combo):
            if (
                self.probe_combo(candidate, ignore=ignore, draft_hotkeys=draft_hotkeys)
                is HotkeyProbe.OK
            ):
                suggestions.append(candidate)
                if len(suggestions) >= limit:
                    break
        return suggestions

    def suspend_for_recording(self) -> None:
        """录制期仅暂挂持久具名热键，保留探测/微调期临时单键热键（如 Esc/方向键）。"""
        persistent = [e for e in self._by_name.values() if not e.allow_no_modifier]
        for entry in persistent:
            self._by_name.pop(entry.name, None)
            self._by_id.pop(entry.hotkey_id, None)
            self._suspended[entry.name] = entry
            try:
                self._unregister_fn(0, entry.hotkey_id)
            except Exception:
                logger.exception("暂挂热键 %s 失败", entry.name)

    def resume_after_recording(self) -> list[str]:
        """恢复此前暂挂的持久热键，返回恢复失败的动作名列表（全部成功返回空列表）。"""
        pending = list(self._suspended.values())
        self._suspended.clear()
        failed: list[str] = []
        for entry in pending:
            new_id = self._allocate_id()
            fs_mods = entry.modifiers if entry.repeat else entry.modifiers | MOD_NOREPEAT
            try:
                ok = new_id is not None and self._register_fn(0, new_id, fs_mods, entry.vk)
            except Exception:
                logger.exception("恢复热键 %s 时发生异常", entry.name)
                ok = False
            if not ok:
                logger.warning("录制结束恢复热键失败: %s (%s)", entry.name, entry.combo)
                failed.append(entry.name)
                continue
            restored = replace(entry, hotkey_id=new_id)
            self._by_name[entry.name] = restored
            self._by_id[new_id] = restored
            self._ensure_event_filter_installed()
        return failed

    def reset_hotkeys(self, names: Collection[str] | None = None) -> list[str]:
        """将指定或全部已知持久热键重置为 ``DEFAULT_HOTKEYS``，返回失败动作名。"""
        if names is None:
            targets = [n for n in DEFAULT_HOTKEYS if n in self._by_name or n in self._suspended]
        else:
            targets = list(dict.fromkeys(n for n in names if n in DEFAULT_HOTKEYS))

        old_active = dict(self._by_name)
        old_suspended = dict(self._suspended)
        current = {**old_active, **old_suspended}
        desired = {
            name: (
                parse_hotkey(DEFAULT_HOTKEYS[name])
                if name in targets
                else (entry.modifiers, entry.vk)
            )
            for name, entry in current.items()
        }
        conflicts = [
            name
            for name in targets
            if name in desired and list(desired.values()).count(desired[name]) > 1
        ]
        if conflicts:
            return conflicts
        pending: list[tuple[str, str, _RegisteredHotkey]] = []
        for name in targets:
            default_combo = DEFAULT_HOTKEYS[name]
            default_key = parse_hotkey(default_combo)
            if name in self._suspended:
                self._suspended[name] = replace(
                    self._suspended[name],
                    combo=default_combo,
                    modifiers=default_key[0],
                    vk=default_key[1],
                )
                continue
            entry = self._by_name.get(name)
            if entry is None:
                continue
            pending.append((name, default_combo, entry))
            if (entry.modifiers, entry.vk) != default_key:
                # 先统一释放组合键有变化的旧绑定，防止两动作互换默认键时逐个重绑彼此挡住
                self.unregister(name)

        failed: list[str] = []
        for name, default_combo, entry in pending:
            try:
                ok = self.register(
                    name,
                    default_combo,
                    entry.callback,
                    allow_no_modifier=entry.allow_no_modifier,
                    repeat=entry.repeat,
                )
            except Exception:
                logger.exception("重置热键 %s 时发生异常", name)
                ok = False
            if not ok:
                failed.append(name)
        if failed:
            failed.extend(
                n for n in self._restore_snapshot(old_active, old_suspended) if n not in failed
            )
        return failed

    def _restore_snapshot(
        self, active: dict[str, _RegisteredHotkey], suspended: dict[str, _RegisteredHotkey]
    ) -> list[str]:
        """回滚已变更的绑定；系统被其他程序抢占时明确报告恢复失败。"""
        changed = {
            name
            for name in self._by_name.keys() | active.keys()
            if self._by_name.get(name) != active.get(name)
        }
        for name in changed:
            self.unregister(name)
        failed: list[str] = []
        for name in changed:
            entry = active.get(name)
            if entry is None:
                continue
            try:
                ok = self.register(
                    name,
                    entry.combo,
                    entry.callback,
                    allow_no_modifier=entry.allow_no_modifier,
                    repeat=entry.repeat,
                )
            except Exception:
                logger.exception("回滚热键 %s 时发生异常", name)
                ok = False
            if not ok:
                logger.error("回滚热键 %s 失败，组合键可能已被抢占", name)
                failed.append(name)
        self._suspended = suspended
        return failed


__all__ = [
    "DEFAULT_HOTKEYS",
    "DEFAULT_HOTKEY_ARRANGE",
    "DEFAULT_HOTKEY_CYCLE_STACK",
    "DEFAULT_HOTKEY_CYCLE_STACK_BACK",
    "DEFAULT_HOTKEY_FIT",
    "DEFAULT_HOTKEY_OPEN_SETTINGS",
    "DEFAULT_HOTKEY_REPROBE",
    "DEFAULT_HOTKEY_SAVE",
    "DEFAULT_HOTKEY_TOGGLE_CAPSULE",
    "DEFAULT_HOTKEY_UNDO",
    "DEFAULT_HOTKEY_VIDEO_FIT",
    "ERROR_HOTKEY_ALREADY_REGISTERED",
    "HotkeyManager",
    "HotkeyProbe",
    "LastErrorFn",
    "MOD_ALT",
    "MOD_CONTROL",
    "MOD_NOREPEAT",
    "MOD_SHIFT",
    "MOD_WIN",
    "RegisterHotKeyFn",
    "UnregisterHotKeyFn",
    "WM_HOTKEY",
    "parse_hotkey",
]
