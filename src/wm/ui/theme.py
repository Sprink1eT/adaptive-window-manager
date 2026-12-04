"""界面配色：Windows 强调色 + 亮 / 暗主题。

强调色来源（都在 ``HKCU\\Software\\Microsoft\\Windows\\DWM``，类型 DWORD）：

- ``AccentColor``：Windows 10/11“设置 → 个性化 → 颜色”里选的强调色，字节顺序是
  **0xAABBGGRR**（最低字节是红色）。
- ``ColorizationColor``：窗口标题栏着色，字节顺序是 **0xAARRGGBB**（最低字节是蓝色）。

两个值的字节顺序正好相反，这是 Windows 的历史包袱，所以分成两个解析函数。
读不到（非 Windows、权限问题、键不存在）时用 Windows 默认蓝 ``#0078D4``。
"""

from __future__ import annotations

import logging
import sys
from collections.abc import Callable
from dataclasses import dataclass

logger = logging.getLogger(__name__)

DEFAULT_ACCENT = "#0078D4"
_DWM_KEY = r"Software\Microsoft\Windows\DWM"

# 读取注册表 DWORD 的函数：参数是值名，读不到返回 None（单元测试可替换）
RegistryReader = Callable[[str], int | None]


def _rgb_hex(r: int, g: int, b: int) -> str:
    return f"#{r:02X}{g:02X}{b:02X}"


def abgr_dword_to_hex(value: int) -> str:
    """解析 ``AccentColor``（0xAABBGGRR）为 ``#RRGGBB``。"""
    value &= 0xFFFFFFFF
    r = value & 0xFF
    g = (value >> 8) & 0xFF
    b = (value >> 16) & 0xFF
    return _rgb_hex(r, g, b)


def argb_dword_to_hex(value: int) -> str:
    """解析 ``ColorizationColor``（0xAARRGGBB）为 ``#RRGGBB``。"""
    value &= 0xFFFFFFFF
    r = (value >> 16) & 0xFF
    g = (value >> 8) & 0xFF
    b = value & 0xFF
    return _rgb_hex(r, g, b)


def _winreg_reader(name: str) -> int | None:
    """用标准库 ``winreg`` 读取 DWM 下的一个 DWORD 值（仅 Windows）。"""
    if sys.platform != "win32":
        return None
    import winreg

    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, _DWM_KEY) as key:
            value, value_type = winreg.QueryValueEx(key, name)
    except OSError:
        return None
    if value_type != winreg.REG_DWORD or not isinstance(value, int):
        return None
    return value


def read_accent_color(reader: RegistryReader | None = None) -> str:
    """读取当前 Windows 强调色，返回 ``#RRGGBB``；读不到时返回 ``DEFAULT_ACCENT``。"""
    read = reader or _winreg_reader
    try:
        accent = read("AccentColor")
        if accent is not None:
            return abgr_dword_to_hex(accent)
        colorization = read("ColorizationColor")
        if colorization is not None:
            return argb_dword_to_hex(colorization)
    except Exception:  # 配色失败绝不能影响探测本身
        logger.debug("读取 Windows 强调色失败，使用默认蓝色", exc_info=True)
    return DEFAULT_ACCENT


def is_dark_mode() -> bool:
    """当前系统是否为暗色主题（需要已创建 ``QGuiApplication``）。

    Qt 6.5+ 提供 ``QStyleHints.colorScheme()``，在 Windows 上读取的就是
    “设置 → 个性化 → 颜色 → 选择应用模式”。拿不到明确答案时退回看调色板：
    窗口背景色偏暗就当作暗色主题。
    """
    from PySide6.QtCore import Qt
    from PySide6.QtGui import QGuiApplication, QPalette

    hints = QGuiApplication.styleHints()
    scheme_getter = getattr(hints, "colorScheme", None)
    if scheme_getter is not None:
        scheme = scheme_getter()
        if scheme == Qt.ColorScheme.Dark:
            return True
        if scheme == Qt.ColorScheme.Light:
            return False
    window_color = QGuiApplication.palette().color(QPalette.ColorRole.Window)
    return is_dark_lightness(window_color.lightness())


def is_dark_lightness(lightness: int) -> bool:
    """调色板背景亮度（0–255）低于一半即视为暗色主题。"""
    return lightness < 128


@dataclass(frozen=True)
class CardColors:
    """卡片配色（CSS 颜色字符串，可直接给 ``QColor`` 或样式表使用）。"""

    background: str
    text: str
    secondary: str
    border: str
    button: str
    button_hover: str
    accent: str


def card_colors(dark: bool, accent: str = DEFAULT_ACCENT) -> CardColors:
    """按亮 / 暗主题返回卡片配色，配色参考 Windows 11 的浮出面板。"""
    if dark:
        return CardColors(
            background="#F02B2B2B",
            text="#FFFFFF",
            secondary="#C8C8C8",
            border="#40FFFFFF",
            button="#3A3A3A",
            button_hover="#4A4A4A",
            accent=accent,
        )
    return CardColors(
        background="#F7F9F9F9",
        text="#1A1A1A",
        secondary="#5C5C5C",
        border="#24000000",
        button="#FFFFFF",
        button_hover="#EDEDED",
        accent=accent,
    )
