"""主题：把设计令牌（``wm.ui.tokens``）和系统状态（亮 / 暗、强调色）合成一个 ``Theme``。

本文件分两部分：

1. **读系统状态**：Windows 强调色、是否暗色模式、是否开启“透明效果”。
2. **合成主题**：``Theme.build(dark, accent)`` 返回当前界面该用的全部颜色（``Theme.p`` 是中性色，
   ``Theme.accent`` 是由系统强调色派生出的一组颜色）。组件和样式表只读 ``Theme``。

强调色派生规则照搬 Windows 11：亮色主题用“深一档”的强调色做按钮底（白字），
暗色主题用“浅一档”的强调色（黑字）；悬停 / 按下是在底色上混入白 / 黑。
派生后会校验文字对比度（WCAG ≥ 4.5），不够就自动微调，避免系统强调色选成黄色时按钮上的字看不清。

强调色来源（都在 ``HKCU\\Software\\Microsoft\\Windows\\DWM``，类型 DWORD）：

- ``AccentColor``：Windows 10/11“设置 → 个性化 → 颜色”里选的强调色，字节顺序是
  **0xAABBGGRR**（最低字节是红色）。
- ``ColorizationColor``：窗口标题栏着色，字节顺序是 **0xAARRGGBB**（最低字节是蓝色）。

两个值的字节顺序正好相反，这是 Windows 的历史包袱，所以分成两个解析函数。
读不到（非 Windows、权限问题、键不存在）时用 Windows 默认蓝 ``#0078D4``。
"""

from __future__ import annotations

import colorsys
import logging
import sys
from collections.abc import Callable
from dataclasses import dataclass

from wm.ui.tokens import DARK, DEFAULT_ACCENT, LIGHT, Palette

logger = logging.getLogger(__name__)

_DWM_KEY = r"Software\Microsoft\Windows\DWM"
_PERSONALIZE_KEY = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"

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


def _winreg_personalize_reader(name: str) -> int | None:
    """用标准库 ``winreg`` 读取“个性化”下的一个 DWORD 值（仅 Windows）。"""
    if sys.platform != "win32":
        return None
    import winreg

    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, _PERSONALIZE_KEY) as key:
            value, value_type = winreg.QueryValueEx(key, name)
    except OSError:
        return None
    if value_type != winreg.REG_DWORD or not isinstance(value, int):
        return None
    return value


def transparency_enabled(reader: RegistryReader | None = None) -> bool:
    """系统“透明效果”是否开启（设置 → 个性化 → 颜色）。

    读 ``EnableTransparency``：0 表示用户关闭了透明效果，浮层材质应退化为纯色；
    非 Windows、读取失败或值缺失时返回 ``True``——Windows 默认开启透明效果，
    未知时保持与默认一致，不能因为读不到注册表就把所有材质降级。
    """
    read = reader or _winreg_personalize_reader
    try:
        value = read("EnableTransparency")
    except Exception:  # 读取失败不能影响界面
        logger.debug("读取 Windows 透明效果开关失败，按开启处理", exc_info=True)
        return True
    return value != 0 if value is not None else True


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


# --------------------------------------------------------------------------- 颜色小工具（纯函数）


def _parse(color: str) -> tuple[int, int, int, int]:
    """``#RRGGBB`` / ``#AARRGGBB`` → ``(r, g, b, a)``，各 0–255。"""
    h = color.lstrip("#")
    if len(h) == 6:
        return int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), 255
    if len(h) == 8:
        return int(h[2:4], 16), int(h[4:6], 16), int(h[6:8], 16), int(h[0:2], 16)
    raise ValueError(f"无法解析颜色：{color!r}")


def _fmt(r: float, g: float, b: float, a: int = 255) -> str:
    def clamp(v: float) -> int:
        return max(0, min(255, round(v)))

    if a >= 255:
        return f"#{clamp(r):02X}{clamp(g):02X}{clamp(b):02X}"
    return f"#{a:02X}{clamp(r):02X}{clamp(g):02X}{clamp(b):02X}"


def css(color: str) -> str:
    """把 Qt 写法的 ``#AARRGGBB`` 转成样式表里一定正确的 ``rgba(r, g, b, a)``。

    为什么要转：CSS 里 8 位十六进制是 ``#RRGGBBAA``（透明度在后），和 Qt 的 ``#AARRGGBB`` 正好相反，
    直接写进样式表会得到完全错误的颜色。
    """
    r, g, b, a = _parse(color)
    return f"rgba({r}, {g}, {b}, {a})"


def with_alpha(color: str, alpha: int) -> str:
    """保持 RGB 不变，替换透明度（0–255）。"""
    r, g, b, _ = _parse(color)
    return _fmt(r, g, b, alpha)


def mix(a: str, b: str, t: float) -> str:
    """在 ``a`` 和 ``b`` 之间线性混合（``t=0`` 全是 a，``t=1`` 全是 b），结果不透明。"""
    ar, ag, ab, _ = _parse(a)
    br, bg, bb, _ = _parse(b)
    return _fmt(ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t)


def _channel(v: int) -> float:
    c = v / 255
    return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4


def luminance(color: str) -> float:
    """WCAG 相对亮度（0 黑 – 1 白）。"""
    r, g, b, _ = _parse(color)
    return 0.2126 * _channel(r) + 0.7152 * _channel(g) + 0.0722 * _channel(b)


def contrast_ratio(fg: str, bg: str) -> float:
    """WCAG 对比度（1–21）；正文要求 ≥ 4.5，大字 / 图标 ≥ 3。半透明前景请先和背景混合。"""
    la, lb = luminance(fg), luminance(bg)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def flatten(fg: str, bg: str) -> str:
    """把半透明的 ``fg`` 叠在不透明的 ``bg`` 上，得到最终看到的不透明颜色。"""
    r, g, b, a = _parse(fg)
    br, bg_, bb, _ = _parse(bg)
    t = a / 255
    return _fmt(br + (r - br) * t, bg_ + (g - bg_) * t, bb + (b - bb) * t)


def _ensure_contrast(color: str, bg: str, target: float, *, lighten: bool) -> str:
    """沿“变亮 / 变暗”方向一步步调整 ``color``，直到对 ``bg`` 的对比度 ≥ ``target``。"""
    r, g, b, _ = _parse(color)
    h, lightness, s = colorsys.rgb_to_hls(r / 255, g / 255, b / 255)
    for _ in range(40):
        cr, cg, cb = colorsys.hls_to_rgb(h, lightness, s)
        current = _fmt(cr * 255, cg * 255, cb * 255)
        if contrast_ratio(current, bg) >= target:
            return current
        lightness = min(1.0, lightness + 0.02) if lighten else max(0.0, lightness - 0.02)
    return current


# --------------------------------------------------------------------------- 主题


@dataclass(frozen=True)
class AccentSet:
    """由系统强调色派生出的一组颜色。"""

    base: str  # 系统原始强调色（诊断 / 取色用）
    fill: str  # 主按钮 / 开关打开 / 进度条的底色
    fill_hover: str
    fill_pressed: str
    on_fill: str  # 压在 fill 上的文字 / 图标色（黑或白，保证对比度）
    text: str  # 强调色文字（链接、选中标签），对窗口底色对比度 ≥ 4.5
    selection: str  # 表格选中行 / 文本选区底色（半透明）


def derive_accent(accent: str, dark: bool, window: str) -> AccentSet:
    """从系统强调色派生出 ``AccentSet``（规则见模块文档）。"""
    r, g, b, _ = _parse(accent)
    h, lightness, s = colorsys.rgb_to_hls(r / 255, g / 255, b / 255)
    if dark:
        # 暗色主题：浅一档（Windows 的 AccentLight2）
        target_l = min(0.78, max(0.62, lightness + 0.25))
        fr, fg, fb = colorsys.hls_to_rgb(h, target_l, s)
        fill = _fmt(fr * 255, fg * 255, fb * 255)
        hover = mix(fill, "#000000", 0.10)
        pressed = mix(fill, "#000000", 0.20)
        on_fill = "#000000"
        text = _ensure_contrast(fill, window, 4.5, lighten=True)
    else:
        # 亮色主题：深一档（Windows 的 AccentDark1）
        fill = mix(accent, "#000000", 0.18)
        hover = mix(fill, "#FFFFFF", 0.10)
        pressed = mix(fill, "#FFFFFF", 0.20)
        on_fill = "#FFFFFF"
        text = _ensure_contrast(mix(accent, "#000000", 0.30), window, 4.5, lighten=False)
    # 强调色太亮 / 太暗时默认的黑白字可能看不清：改用对比度更高的那个
    if contrast_ratio(on_fill, fill) < 4.5:
        on_fill = (
            "#000000"
            if contrast_ratio("#000000", fill) >= contrast_ratio("#FFFFFF", fill)
            else "#FFFFFF"
        )
    return AccentSet(
        base=accent,
        fill=fill,
        fill_hover=hover,
        fill_pressed=pressed,
        on_fill=on_fill,
        text=text,
        selection=with_alpha(fill, 0x38 if dark else 0x1C),
    )


@dataclass(frozen=True)
class Theme:
    """界面当前使用的完整主题：中性色 ``p`` + 强调色 ``accent``。"""

    dark: bool
    p: Palette
    accent: AccentSet

    @property
    def name(self) -> str:
        return self.p.name

    @classmethod
    def build(cls, dark: bool, accent: str = DEFAULT_ACCENT) -> Theme:
        palette = DARK if dark else LIGHT
        return cls(dark=dark, p=palette, accent=derive_accent(accent, dark, palette.window))

    @classmethod
    def current(cls) -> Theme:
        """按当前系统设置（需要已创建 ``QGuiApplication``）构造主题。"""
        return cls.build(is_dark_mode(), read_accent_color())
