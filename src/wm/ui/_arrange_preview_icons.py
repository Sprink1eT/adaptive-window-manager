"""排布预览卡片上的应用图标。

只取**可执行文件自带的图标**，不截图、不读窗口内容：隐私应用（如微信）在卡片上同样只显示
图标，这是规格 3 的硬约束。图标走 Qt 的 ``QFileIconProvider``（等价于资源管理器里看到的图标），
所以不需要往 ``wm.winapi`` 里加新接口；这里只用 ctypes 把 hwnd 换成 exe 路径。
"""

from __future__ import annotations

import ctypes
import logging
import sys
from ctypes import wintypes

from PySide6.QtCore import QFileInfo
from PySide6.QtGui import QIcon
from PySide6.QtWidgets import QFileIconProvider

logger = logging.getLogger(__name__)

_PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
_MAX_PATH_CHARS = 32768  # NT 长路径上限，一次给够，免得为超长路径再重试


def exe_path_for_hwnd(hwnd: int) -> str | None:
    """窗口所属进程的 exe 完整路径；非 Windows、无权限或窗口已消失时返回 ``None``。"""
    if sys.platform != "win32":
        return None
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.OpenProcess.restype = wintypes.HANDLE
    pid = wintypes.DWORD(0)
    user32.GetWindowThreadProcessId(wintypes.HWND(hwnd), ctypes.byref(pid))
    if not pid.value:
        return None
    handle = kernel32.OpenProcess(_PROCESS_QUERY_LIMITED_INFORMATION, False, pid.value)
    if not handle:
        return None
    try:
        size = wintypes.DWORD(_MAX_PATH_CHARS)
        buf = ctypes.create_unicode_buffer(_MAX_PATH_CHARS)
        ok = kernel32.QueryFullProcessImageNameW(handle, 0, buf, ctypes.byref(size))
        return buf.value if ok else None
    finally:
        kernel32.CloseHandle(handle)


class AppIconCache:
    """按 exe 路径缓存图标：同一应用的多个窗口只取一次，预览期间不重复碰文件系统。"""

    def __init__(self) -> None:
        self._provider: QFileIconProvider | None = None
        self._by_path: dict[str, QIcon] = {}

    def icon_for_hwnd(self, hwnd: int) -> QIcon | None:
        """取窗口所属应用的图标；取不到返回 ``None``（卡片会画首字母占位）。"""
        try:
            path = exe_path_for_hwnd(hwnd)
        except OSError:
            logger.debug("读取窗口 %s 的进程路径失败", hwnd, exc_info=True)
            return None
        if not path:
            return None
        cached = self._by_path.get(path)
        if cached is not None:
            return cached
        if self._provider is None:
            self._provider = QFileIconProvider()
        icon = self._provider.icon(QFileInfo(path))
        if icon.isNull():
            return None
        self._by_path[path] = icon
        return icon
