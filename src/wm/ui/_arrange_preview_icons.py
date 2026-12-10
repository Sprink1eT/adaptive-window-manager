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

from PySide6.QtCore import QFileInfo, QObject, QTimer, Signal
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


def resolve_paths(hwnds: Iterable[int]) -> list[tuple[int, str]]:
    """（hwnd, exe 路径）列表：纯 Win32，不碰任何 Qt 界面对象，所以可以放在工作线程里跑。"""
    found: list[tuple[int, str]] = []
    for hwnd in hwnds:
        try:
            path = exe_path_for_hwnd(hwnd)
        except OSError:
            logger.debug("读取窗口 %s 的进程路径失败", hwnd, exc_info=True)
            continue
        if path:
            found.append((hwnd, path))
    return found


class AppIconCache(QObject):
    """按 exe 路径缓存应用图标，读完发 ``icon_ready(hwnd)`` 让界面替换占位图。

    线程分工（``QIcon`` / ``QPixmap`` / ``QFileIconProvider`` 只能在主线程用）：
    工作线程只查 exe 路径，经 ``_loaded`` 信号（队列连接）回主线程；图标由主线程用
    ``QTimer.singleShot(0)`` 一个一个补上，每次只占一个事件循环片刻，不会一次卡住界面。
    """

    icon_ready = Signal(int)
    _loaded = Signal(int, list)  # 工作线程 → 主线程：(请求代次, [(hwnd, path), ...])

    def __init__(self, parent: QObject | None = None) -> None:
        super().__init__(parent)
        self._path_of: dict[int, str] = {}
        self._icons: dict[str, QIcon | None] = {}  # None = 取过但系统没给图标，不再重试
        self._pending: list[int] = []
        self._provider: QFileIconProvider | None = None
        self._thread: threading.Thread | None = None
        # 请求代次：每批请求 / 每次取消 +1；结果带着发起时的代次，对不上就是过期结果，直接丢
        # （关闭后马上重开时，旧查询晚到；句柄被系统复用时还会张冠李戴成别的应用图标）
        self._generation = 0
        self._loaded.connect(self._on_loaded)

    def icon_for_hwnd(self, hwnd: int) -> QIcon | None:
        """已缓存的图标；还没读到或取不到返回 ``None``（卡片先画首字母占位）。"""
        path = self._path_of.get(hwnd)
        return self._icons.get(path) if path is not None else None

    def prefetch(self, hwnds: Iterable[int]) -> None:
        """后台查 exe 路径，回主线程后逐个补图标。"""
        self._generation += 1
        self._pending.clear()
        wanted: list[int] = []
        for hwnd in hwnds:
            path = self._path_of.get(hwnd)
            if path is None:
                wanted.append(hwnd)
            elif path not in self._icons and hwnd not in self._pending:
                self._pending.append(hwnd)  # 路径已知、上次关闭时没补完的图标
        if self._pending:
            QTimer.singleShot(0, self._load_next)
        if not wanted:
            return
        thread = threading.Thread(target=self._work, args=(self._generation, wanted), daemon=True)
        self._thread = thread
        thread.start()

    def cancel(self) -> None:
        """浮层关闭：丢掉还没补的图标和迟到的路径结果。"""
        self._generation += 1
        self._pending.clear()

    def wait(self, timeout: float = 5.0) -> None:
        """等工作线程结束（测试用；界面代码不要调用）。"""
        if self._thread is not None:
            self._thread.join(timeout)

    def _work(self, generation: int, hwnds: list[int]) -> None:
        found = resolve_paths(hwnds)
        try:
            self._loaded.emit(generation, found)
        except RuntimeError:  # 浮层已销毁：没人等这个结果了
            logger.debug("路径查完时图标缓存已销毁", exc_info=True)

    def _on_loaded(self, generation: int, found: list[tuple[int, str]]) -> None:
        if generation != self._generation:
            return  # 过期结果：不写缓存、不更新卡片
        for hwnd, path in found:
            self._path_of[hwnd] = path
            self._pending.append(hwnd)
        QTimer.singleShot(0, self._load_next)

    def _load_next(self) -> None:
        if not self._pending:
            return
        hwnd = self._pending.pop(0)
        path = self._path_of[hwnd]
        if path not in self._icons:
            if self._provider is None:
                self._provider = QFileIconProvider()
            icon = self._provider.icon(QFileInfo(path))
            self._icons[path] = None if icon.isNull() else icon
        if self._icons[path] is not None:
            self.icon_ready.emit(hwnd)
        if self._pending:
            QTimer.singleShot(0, self._load_next)
