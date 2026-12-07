"""全局热键解析、可用性探测辅助与就近安全替代组合生成（纯 Python，无 Qt/Win32 依赖）。

为什么单独拆出本模块：
1. ``wm.status`` 需要使用 ``HotkeyProbe`` 枚举，但 ``status.py`` 约定不依赖 Qt / Windows；
2. 把组合键解析、内部冲突判定与 75% 键盘安全候选生成从 ``wm.hotkey`` 拆出，
   控制单文件行数并让纯逻辑可以独立被调用方和单测复用。
"""

from __future__ import annotations

from collections.abc import Mapping
from enum import StrEnum
from typing import Final

# Win32 热键消息与修饰键常量
WM_HOTKEY: Final[int] = 0x0312
MOD_ALT: Final[int] = 0x0001
MOD_CONTROL: Final[int] = 0x0002
MOD_SHIFT: Final[int] = 0x0004
MOD_WIN: Final[int] = 0x0008
MOD_NOREPEAT: Final[int] = 0x4000
ERROR_HOTKEY_ALREADY_REGISTERED: Final[int] = 1409


class HotkeyProbe(StrEnum):
    """快捷键实时可用性探测结果。"""

    OK = "ok"
    INVALID = "invalid"
    INTERNAL = "internal"
    EXTERNAL = "external"
    ERROR = "error"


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

# 75% 及更小键盘安全的主键区标点：避开 F 区、`、导航区与方向键
_SAFE_PUNCT_LABELS: Final[dict[int, str]] = {
    0xBC: ",",
    0xBE: ".",
    0xBF: "/",
    0xBA: ";",
    0xDE: "'",
    0xBD: "-",
    0xBB: "=",
    0xDB: "[",
    0xDD: "]",
}

# 75% 键盘安全主键优先序列（先常见顺手字母，再数字与标点）
_SAFE_KEY_ORDER: Final[tuple[str, ...]] = (
    "E",
    "O",
    "K",
    "J",
    "H",
    "G",
    "D",
    "A",
    "R",
    "T",
    "Y",
    "U",
    "I",
    "P",
    "N",
    "M",
    "B",
    "C",
    "X",
    "Q",
    "W",
    "F",
    "S",
    "Z",
    "L",
    "V",
    ".",
    ",",
    "/",
    ";",
    "-",
    "=",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "0",
)

# 美式 QWERTY 主键区邻近映射，推荐避让组合时优先挑手指附近键位
_QWERTY_NEIGHBORS: Final[dict[str, tuple[str, ...]]] = {
    "F": ("G", "D", "R", "T", "V", "C"),
    "S": ("A", "D", "W", "E", "X", "Z"),
    "Z": ("X", "A", "S", "C"),
    "L": ("K", ";", "O", "P", ".", ","),
    "V": ("C", "B", "F", "G"),
    "E": ("W", "R", "D", "S"),
    "O": ("I", "P", "L", "K"),
    ".": (",", "/", "L", ";"),
    ",": ("M", ".", "K", "L"),
}


def parse_primary_key(token: str) -> int | None:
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
    """将人类可读的组合键字符串解析为 Win32 ``(modifiers, vk)``。"""
    if not isinstance(combo, str) or not combo.strip():
        raise ValueError("组合键不能为空")

    modifiers = 0
    vk: int | None = None
    for raw in combo.split("+"):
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
        parsed_vk = parse_primary_key(token)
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


def parse_persistent_hotkey(combo: str) -> tuple[int, int] | None:
    """解析常驻全局热键；必须含 Ctrl / Alt / Win 之一（避免只用 Shift 破坏打字）。"""
    try:
        mods, vk = parse_hotkey(combo, allow_no_modifier=False)
    except ValueError:
        return None
    if not (mods & (MOD_CONTROL | MOD_ALT | MOD_WIN)):
        return None
    return mods, vk


def is_compact_75_safe_vk(vk: int) -> bool:
    """判断虚拟键码是否位于 75% 及更小键盘的主键区（不含 F 区/`/导航区/方向键）。"""
    if ord("A") <= vk <= ord("Z") or ord("0") <= vk <= ord("9"):
        return True
    return vk in _SAFE_PUNCT_LABELS


def _vk_to_label(vk: int) -> str | None:
    """将 75% 安全虚拟键码还原为规范组合键文本。"""
    if ord("A") <= vk <= ord("Z") or ord("0") <= vk <= ord("9"):
        return chr(vk)
    return _SAFE_PUNCT_LABELS.get(vk)


def format_combo(modifiers: int, vk: int) -> str | None:
    """把 ``(modifiers, vk)`` 格式化为规范组合键字符串（仅支持 75% 安全主键）。"""
    key_label = _vk_to_label(vk)
    if key_label is None:
        return None
    parts: list[str] = []
    if modifiers & MOD_CONTROL:
        parts.append("Ctrl")
    if modifiers & MOD_ALT:
        parts.append("Alt")
    if modifiers & MOD_SHIFT:
        parts.append("Shift")
    if modifiers & MOD_WIN:
        parts.append("Win")
    if not parts:
        return None
    parts.append(key_label)
    return "+".join(parts)


def find_internal_conflict(
    mods: int,
    vk: int,
    *,
    ignore: str | None,
    active_entries: Mapping[str, tuple[int, int]],
    suspended_entries: Mapping[str, tuple[int, int]],
    draft_hotkeys: Mapping[str, str] | None,
) -> bool:
    """判断 ``(mods, vk)`` 是否与软件内其他动作冲突（支持草稿优先覆盖）。"""
    if draft_hotkeys is not None:
        for name, draft_combo in draft_hotkeys.items():
            if name == ignore:
                continue
            parsed = parse_persistent_hotkey(draft_combo)
            if parsed == (mods, vk):
                return True
        for entries in (active_entries, suspended_entries):
            for name, entry_key in entries.items():
                if name != ignore and name not in draft_hotkeys and entry_key == (mods, vk):
                    return True
        return False

    for entries in (active_entries, suspended_entries):
        for name, entry_key in entries.items():
            if name != ignore and entry_key == (mods, vk):
                return True
    return False


def _same_key_modifier_candidates(orig_mods: int, orig_vk: int) -> list[tuple[int, int]]:
    """同主键下变换修饰键的就近候选（优先 +Shift、Ctrl+Win 等，避免单 Win+L 锁屏）。"""
    if not is_compact_75_safe_vk(orig_vk):
        return []
    candidates: list[tuple[int, int]] = []
    if orig_mods & (MOD_CONTROL | MOD_ALT | MOD_WIN) and not (orig_mods & MOD_SHIFT):
        candidates.append((orig_mods | MOD_SHIFT, orig_vk))
    for mods in (
        MOD_CONTROL | MOD_ALT,
        MOD_CONTROL | MOD_ALT | MOD_SHIFT,
        MOD_CONTROL | MOD_WIN,
        MOD_CONTROL | MOD_SHIFT,
        MOD_ALT | MOD_SHIFT,
        MOD_CONTROL | MOD_WIN | MOD_SHIFT,
        MOD_ALT | MOD_WIN,
    ):
        candidates.append((mods, orig_vk))
    return candidates


def _nearby_key_candidates(orig_mods: int, orig_vk: int) -> list[tuple[int, int]]:
    """保持常用修饰前缀，按 QWERTY 邻近键与安全主键顺序生成候选。"""
    base_mods = (
        orig_mods if (orig_mods & (MOD_CONTROL | MOD_ALT | MOD_WIN)) else (MOD_CONTROL | MOD_ALT)
    )
    prefixes = [base_mods]
    if base_mods != (MOD_CONTROL | MOD_ALT):
        prefixes.append(MOD_CONTROL | MOD_ALT)

    label = _vk_to_label(orig_vk)
    ordered_labels: list[str] = []
    if label is not None and label in _QWERTY_NEIGHBORS:
        ordered_labels.extend(_QWERTY_NEIGHBORS[label])
    ordered_labels.extend(_SAFE_KEY_ORDER)

    candidates: list[tuple[int, int]] = []
    for prefix in prefixes:
        for key_name in ordered_labels:
            vk = parse_primary_key(key_name)
            if vk is not None:
                candidates.append((prefix, vk))
    return candidates


def candidate_combos(combo: str, *, max_candidates: int = 40) -> list[str]:
    """为冲突组合键生成就近、75% 键盘安全的候选用语列表。"""
    try:
        orig_mods, orig_vk = parse_hotkey(combo, allow_no_modifier=True)
    except ValueError:
        return []

    raw_pairs = _same_key_modifier_candidates(orig_mods, orig_vk) + _nearby_key_candidates(
        orig_mods, orig_vk
    )
    seen: set[tuple[int, int]] = {(orig_mods, orig_vk)}
    result: list[str] = []
    for mods, vk in raw_pairs:
        if (mods, vk) in seen or not is_compact_75_safe_vk(vk):
            continue
        formatted = format_combo(mods, vk)
        if formatted is None:
            continue
        seen.add((mods, vk))
        result.append(formatted)
        if len(result) >= max_candidates:
            break
    return result
