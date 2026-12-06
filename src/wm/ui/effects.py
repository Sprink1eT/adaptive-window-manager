"""Windows 11 窗口材质与系统装饰：Mica 背景、暗色标题栏、圆角、阴影。

全部通过 ``dwmapi.DwmSetWindowAttribute`` 完成，且**每一步都允许失败**：
老系统 / 非 Windows / 调用被拒绝时返回 ``False``，调用方退回纯色背景，界面照常可用。

关键点（踩坑记录）：

- Mica 需要两件事同时成立：① ``DWMWA_SYSTEMBACKDROP_TYPE`` 设为 Mica；
  ② 把 DWM 边框延伸进客户区（``DwmExtendFrameIntoClientArea`` 四边 -1），
  并且窗口自己在客户区画**透明**像素，
  系统背景才会透出来。所以窗口必须 ``WA_TranslucentBackground``，
  且只在 ``enable_backdrop`` 返回 ``True`` 时才画透明背景。
- Win11 21H2（build 22000）只认老的 ``DWMWA_MICA_EFFECT``(1029)，
  22H2（22621）起用 ``SYSTEMBACKDROP_TYPE``(38)。
- 暗色标题栏属性在 build 18985 前后编号不同（19 / 20），都试一遍。
"""

from __future__ import annotations

import logging
import sys

logger = logging.getLogger(__name__)

_DWMWA_USE_IMMERSIVE_DARK_MODE_OLD = 19
_DWMWA_USE_IMMERSIVE_DARK_MODE = 20
_DWMWA_WINDOW_CORNER_PREFERENCE = 33
_DWMWA_SYSTEMBACKDROP_TYPE = 38
_DWMWA_MICA_EFFECT = 1029
_DWMSBT_MAINWINDOW = 2  # Mica
_DWMWCP_ROUND = 2

_BUILD_MICA_21H2 = 22000
_BUILD_BACKDROP_API = 22621


def windows_build() -> int:
    """Windows 内部版本号（非 Windows 返回 0）。"""
    if sys.platform != "win32":
        return 0
    try:
        return sys.getwindowsversion().build  # type: ignore[attr-defined,no-any-return,unused-ignore]
    except Exception:
        return 0


def mica_supported() -> bool:
    """当前系统是否支持 Mica（Windows 11 及以上）。"""
    return windows_build() >= _BUILD_MICA_21H2


def _set_attr(hwnd: int, attr: int, value: int) -> bool:
    import ctypes
    from ctypes import wintypes

    data = ctypes.c_int(value)
    result = ctypes.windll.dwmapi.DwmSetWindowAttribute(
        wintypes.HWND(hwnd), wintypes.DWORD(attr), ctypes.byref(data), ctypes.sizeof(data)
    )
    return result == 0


def set_dark_titlebar(hwnd: int, dark: bool) -> bool:
    """让标题栏跟随暗 / 亮主题（Win10 1809+ 可用）。"""
    if sys.platform != "win32":
        return False
    try:
        ok = _set_attr(hwnd, _DWMWA_USE_IMMERSIVE_DARK_MODE, int(dark))
        if not ok:
            ok = _set_attr(hwnd, _DWMWA_USE_IMMERSIVE_DARK_MODE_OLD, int(dark))
        return ok
    except Exception:
        logger.debug("设置暗色标题栏失败", exc_info=True)
        return False


def enable_backdrop(hwnd: int, *, dark: bool) -> bool:
    """给窗口启用 Mica 背景；成功返回 ``True``（此时窗口应改画透明背景）。"""
    if not mica_supported():
        return False
    try:
        import ctypes
        from ctypes import wintypes

        set_dark_titlebar(hwnd, dark)
        _set_attr(hwnd, _DWMWA_WINDOW_CORNER_PREFERENCE, _DWMWCP_ROUND)

        class _Margins(ctypes.Structure):
            _fields_ = [(n, ctypes.c_int) for n in ("left", "right", "top", "bottom")]

        margins = _Margins(-1, -1, -1, -1)
        ctypes.windll.dwmapi.DwmExtendFrameIntoClientArea(
            wintypes.HWND(hwnd), ctypes.byref(margins)
        )
        if windows_build() >= _BUILD_BACKDROP_API:
            return _set_attr(hwnd, _DWMWA_SYSTEMBACKDROP_TYPE, _DWMSBT_MAINWINDOW)
        return _set_attr(hwnd, _DWMWA_MICA_EFFECT, 1)
    except Exception:
        logger.debug("启用 Mica 失败，退回纯色背景", exc_info=True)
        return False


def disable_backdrop(hwnd: int) -> None:
    """关闭 Mica（用户在设置里关掉材质时调用）；失败静默。"""
    if sys.platform != "win32":
        return
    try:
        import ctypes
        from ctypes import wintypes

        class _Margins(ctypes.Structure):
            _fields_ = [(n, ctypes.c_int) for n in ("left", "right", "top", "bottom")]

        ctypes.windll.dwmapi.DwmExtendFrameIntoClientArea(
            wintypes.HWND(hwnd), ctypes.byref(_Margins(0, 0, 0, 0))
        )
        if windows_build() >= _BUILD_BACKDROP_API:
            _set_attr(hwnd, _DWMWA_SYSTEMBACKDROP_TYPE, 1)  # DWMSBT_NONE
        else:
            _set_attr(hwnd, _DWMWA_MICA_EFFECT, 0)
    except Exception:
        logger.debug("关闭 Mica 失败", exc_info=True)
