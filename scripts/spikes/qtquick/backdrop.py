"""DWM 材质 + 圆角 + 去边框色（ctypes）。

对应任务 70 问题 1：QQuickWindow 无边框 + 透明清屏色之上叠 Acrylic / Mica / Mica Alt。
做法参考 ``src/wm/ui/effects.py``（只读，不改）。每一步都允许失败并返回 ``False``。

新系统路径（Win11 22621+）：``DWMWA_SYSTEMBACKDROP_TYPE``（38）。
旧系统回退（Win10 / Win11 21H2）：``SetWindowCompositionAttribute`` 的
``ACCENT_ENABLE_ACRYLICBLURBEHIND``；它没有 DWM 圆角，只能用 ``SetWindowRgn`` 裁圆角（无抗锯齿）。
"""

from __future__ import annotations

import ctypes
import logging
import sys
from ctypes import wintypes

logger = logging.getLogger("spike.backdrop")

_DWMWA_USE_IMMERSIVE_DARK_MODE = 20
_DWMWA_WINDOW_CORNER_PREFERENCE = 33
_DWMWA_BORDER_COLOR = 34
_DWMWA_SYSTEMBACKDROP_TYPE = 38
_DWMWCP_ROUND = 2
_DWMWA_COLOR_NONE = 0xFFFFFFFE  # 去掉 DWM 画的 1 px 系统边框，只留我们自己的描边

# DWMSBT_*：名字 → 取值
MATERIALS: dict[str, int] = {
    "none": 1,
    "mica": 2,
    "acrylic": 3,
    "mica_alt": 4,
}
_BUILD_BACKDROP_API = 22621
_ACCENT_ENABLE_ACRYLICBLURBEHIND = 4
_WCA_ACCENT_POLICY = 19
_LEGACY_TINT_ABGR = 0x80181412  # alpha 0x80 ≈ 0.5，与 Tokens.glassTint 同量级


class _Margins(ctypes.Structure):
    _fields_ = [(n, ctypes.c_int) for n in ("left", "right", "top", "bottom")]


class _AccentPolicy(ctypes.Structure):
    _fields_ = [
        ("AccentState", ctypes.c_int),
        ("AccentFlags", ctypes.c_int),
        ("GradientColor", ctypes.c_uint),
        ("AnimationId", ctypes.c_int),
    ]


class _WinCompAttrData(ctypes.Structure):
    _fields_ = [
        ("Attribute", ctypes.c_int),
        ("Data", ctypes.c_void_p),
        ("SizeOfData", ctypes.c_size_t),
    ]


def windows_build() -> int:
    """Windows 内部版本号（非 Windows 返回 0）。"""
    return sys.getwindowsversion().build if sys.platform == "win32" else 0  # type: ignore[attr-defined,no-any-return,unused-ignore]


def _set_dwm(hwnd: int, attr: int, value: int) -> bool:
    data = ctypes.c_uint(value)
    hr = ctypes.windll.dwmapi.DwmSetWindowAttribute(
        wintypes.HWND(hwnd), wintypes.DWORD(attr), ctypes.byref(data), ctypes.sizeof(data)
    )
    if hr != 0:
        logger.warning("DwmSetWindowAttribute(%d) 失败 hr=0x%08X", attr, hr & 0xFFFFFFFF)
    return hr == 0


def _extend_frame(hwnd: int, margin: int) -> None:
    margins = _Margins(margin, margin, margin, margin)
    ctypes.windll.dwmapi.DwmExtendFrameIntoClientArea(wintypes.HWND(hwnd), ctypes.byref(margins))


def _apply_legacy_acrylic(hwnd: int, width: int, height: int, radius: int) -> bool:
    """Win10 回退：旧版 Acrylic + 区域裁圆角（无抗锯齿，锯齿是已知代价）。"""
    policy = _AccentPolicy(_ACCENT_ENABLE_ACRYLICBLURBEHIND, 2, _LEGACY_TINT_ABGR, 0)
    data = _WinCompAttrData(
        _WCA_ACCENT_POLICY,
        ctypes.cast(ctypes.byref(policy), ctypes.c_void_p),
        ctypes.sizeof(policy),
    )
    ok = bool(
        ctypes.windll.user32.SetWindowCompositionAttribute(wintypes.HWND(hwnd), ctypes.byref(data))
    )
    region = ctypes.windll.gdi32.CreateRoundRectRgn(
        0, 0, width + 1, height + 1, radius * 2, radius * 2
    )
    ctypes.windll.user32.SetWindowRgn(wintypes.HWND(hwnd), region, True)  # 区域所有权转交系统
    return ok


def apply_material(
    hwnd: int, material: str, *, size_px: tuple[int, int], radius_px: int, legacy: bool = False
) -> bool:
    """给窗口套材质；``legacy=True`` 强制走 Win10 回退路径（Win11 上也能用来演练）。"""
    if sys.platform != "win32":
        return False
    try:
        _set_dwm(hwnd, _DWMWA_USE_IMMERSIVE_DARK_MODE, 1)
        _extend_frame(hwnd, -1)  # 让系统背景透进整个客户区
        if legacy or windows_build() < _BUILD_BACKDROP_API:
            _set_dwm(hwnd, _DWMWA_SYSTEMBACKDROP_TYPE, MATERIALS["none"])
            return _apply_legacy_acrylic(hwnd, *size_px, radius_px)
        ctypes.windll.user32.SetWindowRgn(wintypes.HWND(hwnd), None, True)
        _set_dwm(hwnd, _DWMWA_WINDOW_CORNER_PREFERENCE, _DWMWCP_ROUND)
        _set_dwm(hwnd, _DWMWA_BORDER_COLOR, _DWMWA_COLOR_NONE)
        return _set_dwm(hwnd, _DWMWA_SYSTEMBACKDROP_TYPE, MATERIALS[material])
    except Exception:
        logger.exception("应用材质失败：%s", material)
        return False
