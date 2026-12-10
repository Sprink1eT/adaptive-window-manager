"""排布预览卡片上的应用图标。

只取**可执行文件自带的图标**，不截图、不读窗口内容：隐私应用（如微信）在卡片上同样只显示
图标，这是规格 3 的硬约束。图标走 Qt 的 ``QFileIconProvider``（等价于资源管理器里看到的图标），
所以不需要往 ``wm.winapi`` 里加新接口；这里只用 ctypes 把 hwnd 换成 exe 路径。
"""

from __future__ import annotations

import ctypes
import logging
import sys
import threading
from collections.abc import Iterable
from ctypes import wintypes

from PySide6.QtCore import QFileInfo, QObject, QSize, Signal
from PySide6.QtGui import QIcon, QImage, QPixmap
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


# 路径 → 已读出的图标位图。QImage 与 QApplication 无关、线程安全，所以全进程共用一份：
# 第二次预览同一批应用时图标立即可用，不必再碰文件系统。
_IMAGE_BY_PATH: dict[str, QImage] = {}
_ICON_PIXELS = 256  # 系统图标最大档；卡片更大时由绘制端平滑放大


def _load_image(provider: QFileIconProvider, path: str) -> QImage | None:
    icon = provider.icon(QFileInfo(path))
    if icon.isNull():
        return None
    image = icon.pixmap(QSize(_ICON_PIXELS, _ICON_PIXELS)).toImage()
    return None if image.isNull() else image


class AppIconCache(QObject):
    """按 exe 路径缓存应用图标；读取放在工作线程，读完发 ``icon_ready(hwnd)`` 让界面替换占位图。

    为什么放线程：``QFileIconProvider`` 首次取一个应用的图标要读 exe 资源，实测每个 10–20 ms，
    一屏 5 个窗口就是肉眼可见的卡顿（AGENTS.md 规则 5：IO 不上 UI 线程）。
    """

    icon_ready = Signal(int)
    _loaded = Signal(int, str)  # 工作线程 → 主线程（队列连接）

    def __init__(self, parent: QObject | None = None) -> None:
        super().__init__(parent)
        self._path_of: dict[int, str] = {}
        self._icons: dict[str, QIcon] = {}
        self._thread: threading.Thread | None = None
        self._loaded.connect(self._on_loaded)

    def icon_for_hwnd(self, hwnd: int) -> QIcon | None:
        """已读到的图标；还没读完或取不到返回 ``None``（卡片先画首字母占位）。"""
        path = self._path_of.get(hwnd)
        if path is None:
            return None
        icon = self._icons.get(path)
        if icon is None:
            image = _IMAGE_BY_PATH.get(path)
            if image is None:
                return None
            icon = self._icons[path] = QIcon(QPixmap.fromImage(image))
        return icon

    def prefetch(self, hwnds: Iterable[int]) -> None:
        """在工作线程里解析 exe 路径并读图标；已缓存的路径直接通知，不重复读。"""
        wanted = [hwnd for hwnd in hwnds if hwnd not in self._path_of]
        if not wanted:
            return
        thread = threading.Thread(target=self._work, args=(wanted,), daemon=True)
        self._thread = thread
        thread.start()

    def wait(self, timeout: float = 5.0) -> None:
        """等工作线程结束（测试和计时用；界面代码不要调用）。"""
        if self._thread is not None:
            self._thread.join(timeout)

    def _work(self, hwnds: list[int]) -> None:
        provider = QFileIconProvider()
        for hwnd in hwnds:
            try:
                path = exe_path_for_hwnd(hwnd)
                if not path:
                    continue
                if path not in _IMAGE_BY_PATH:
                    image = _load_image(provider, path)
                    if image is None:
                        continue
                    _IMAGE_BY_PATH[path] = image
                self._emit(hwnd, path)
            except OSError:
                logger.debug("读取窗口 %s 的应用图标失败", hwnd, exc_info=True)

    def _emit(self, hwnd: int, path: str) -> None:
        try:
            self._loaded.emit(hwnd, path)
        except RuntimeError:  # 浮层已销毁：没人等这个图标了
            logger.debug("图标读完时浮层已销毁", exc_info=True)

    def _on_loaded(self, hwnd: int, path: str) -> None:
        self._path_of[hwnd] = path
        self.icon_ready.emit(hwnd)
