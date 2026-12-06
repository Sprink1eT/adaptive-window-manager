"""Windows 窗口与显示器底层接口实现。

基于标准库 ``ctypes`` 封装 Win32 / DWM / SHCore API，提供 DPI 感知启用、
顶层可见窗口枚举、DWM 可见边框读写与隐形阴影边补偿、显示器信息查询、
撤销安全网以及命令行自测工具。

所有坐标与尺寸均使用物理像素，并以 DWM 可见边框为准。
本模块不依赖 UIA、截图库、PySide6 或 numpy，以保证冷导入轻量快速。
"""

from __future__ import annotations

import ctypes
import os
import sys
from collections import deque
from ctypes import wintypes
from typing import TYPE_CHECKING, Any

if TYPE_CHECKING:
    from wm.types import MonitorInfo, Rect, WindowInfo

# ---------------------------------------------------------------------------
# Win32 / DWM / SHCore 常量
# ---------------------------------------------------------------------------

# Per-Monitor DPI Aware V2（对应 Windows SDK 中的 (DPI_AWARENESS_CONTEXT)-4）
_DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
_PROCESS_PER_MONITOR_DPI_AWARE = 2

# 常见错误码 / HRESULT
_S_OK = 0
_E_ACCESSDENIED_U32 = 0x80070005
_ERROR_ACCESS_DENIED = 5
_ERROR_INSUFFICIENT_BUFFER = 122

# DWM 窗口属性
_DWMWA_EXTENDED_FRAME_BOUNDS = 9
_DWMWA_CLOAKED = 14

# 窗口样式
_GWL_EXSTYLE = -20
_WS_EX_TOPMOST = 0x00000008
_WS_EX_TOOLWINDOW = 0x00000080
_WS_EX_NOACTIVATE = 0x08000000

# ShowWindow / WINDOWPLACEMENT.showCmd 常量
_SW_SHOWNORMAL = 1
_SW_SHOWMINIMIZED = 2
_SW_SHOWMAXIMIZED = 3
_SW_RESTORE = 9

# SetWindowPos 标志
_SWP_NOZORDER = 0x0004
_SWP_NOACTIVATE = 0x0010

# 显示器与 DPI 查询常量
_MONITOR_DEFAULTTONEAREST = 2
_MDT_EFFECTIVE_DPI = 0
_DEFAULT_DPI = 96

# OpenProcess 最小信息查询权限（可跨权限查询普通与提权进程的可执行文件路径）
_PROCESS_QUERY_LIMITED_INFORMATION = 0x1000

# 桌面、任务栏、托盘溢出面板与系统浮层等系统外壳窗口类名，不作为可调节应用窗口返回
_SHELL_WINDOW_CLASSES = frozenset(
    {
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland",
        "Windows.UI.Core.CoreWindow",
        "Shell_InputSwitchTopLevelWindow",
        "TaskListThumbnailWnd",
        "Shell_Dim",
    }
)

# 撤销栈默认最大步数
_DEFAULT_UNDO_MAX_STEPS = 20

# EnumWindows 回调签名：BOOL CALLBACK EnumWindowsProc(HWND hwnd, LPARAM lParam)
_WNDENUMPROC = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)


# ---------------------------------------------------------------------------
# 自定义异常
# ---------------------------------------------------------------------------


class WindowAccessDenied(PermissionError):
    """操作目标窗口时因权限不足（例如管理员提权窗口受 UIPI 保护）被系统拒绝。"""

    def __init__(self, hwnd: int, message: str = "无权操作目标窗口") -> None:
        self.hwnd = hwnd
        super().__init__(f"{message} (hwnd=0x{hwnd:X})")


# ---------------------------------------------------------------------------
# Win32 结构体定义
# ---------------------------------------------------------------------------


class _MONITORINFO(ctypes.Structure):
    """对应 Win32 MONITORINFO 结构体。"""

    _fields_ = [
        ("cbSize", wintypes.DWORD),
        ("rcMonitor", wintypes.RECT),
        ("rcWork", wintypes.RECT),
        ("dwFlags", wintypes.DWORD),
    ]


class _WINDOWPLACEMENT(ctypes.Structure):
    """对应 Win32 WINDOWPLACEMENT 结构体，用于记录窗口显示状态与普通态位置。"""

    _fields_ = [
        ("length", wintypes.UINT),
        ("flags", wintypes.UINT),
        ("showCmd", wintypes.UINT),
        ("ptMinPosition", wintypes.POINT),
        ("ptMaxPosition", wintypes.POINT),
        ("rcNormalPosition", wintypes.RECT),
    ]


# ---------------------------------------------------------------------------
# DLL 延迟加载与函数原型配置（确保 64 位 Windows 句柄不截断，且冷导入极快）
# ---------------------------------------------------------------------------


class _Win32Libs:
    """延迟加载并缓存 Win32 动态库及其函数原型。"""

    def __init__(self) -> None:
        # user32 与 kernel32 启用 use_last_error=True，避免其他调用污染线程错误码
        self.user32: Any = ctypes.WinDLL("user32", use_last_error=True)
        self.dwmapi: Any = ctypes.WinDLL("dwmapi", use_last_error=False)
        self.shcore: Any = ctypes.WinDLL("shcore", use_last_error=False)
        self.kernel32: Any = ctypes.WinDLL("kernel32", use_last_error=True)
        self._configure_prototypes()

    def _configure_prototypes(self) -> None:
        """显式声明 64 位安全的 argtypes 与 restype。"""
        u32 = self.user32
        if hasattr(u32, "SetProcessDpiAwarenessContext"):
            u32.SetProcessDpiAwarenessContext.argtypes = [ctypes.c_void_p]
            u32.SetProcessDpiAwarenessContext.restype = wintypes.BOOL

        u32.GetForegroundWindow.argtypes = []
        u32.GetForegroundWindow.restype = wintypes.HWND

        u32.SetForegroundWindow.argtypes = [wintypes.HWND]
        u32.SetForegroundWindow.restype = wintypes.BOOL

        u32.BringWindowToTop.argtypes = [wintypes.HWND]
        u32.BringWindowToTop.restype = wintypes.BOOL

        u32.AttachThreadInput.argtypes = [wintypes.DWORD, wintypes.DWORD, wintypes.BOOL]
        u32.AttachThreadInput.restype = wintypes.BOOL

        u32.GetShellWindow.argtypes = []
        u32.GetShellWindow.restype = wintypes.HWND

        u32.GetDesktopWindow.argtypes = []
        u32.GetDesktopWindow.restype = wintypes.HWND

        u32.IsWindow.argtypes = [wintypes.HWND]
        u32.IsWindow.restype = wintypes.BOOL

        u32.IsWindowVisible.argtypes = [wintypes.HWND]
        u32.IsWindowVisible.restype = wintypes.BOOL

        u32.IsZoomed.argtypes = [wintypes.HWND]
        u32.IsZoomed.restype = wintypes.BOOL

        u32.IsIconic.argtypes = [wintypes.HWND]
        u32.IsIconic.restype = wintypes.BOOL

        u32.ShowWindow.argtypes = [wintypes.HWND, ctypes.c_int]
        u32.ShowWindow.restype = wintypes.BOOL

        u32.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
        u32.GetWindowRect.restype = wintypes.BOOL

        u32.SetWindowPos.argtypes = [
            wintypes.HWND,
            wintypes.HWND,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_int,
            wintypes.UINT,
        ]
        u32.SetWindowPos.restype = wintypes.BOOL

        u32.GetWindowPlacement.argtypes = [
            wintypes.HWND,
            ctypes.POINTER(_WINDOWPLACEMENT),
        ]
        u32.GetWindowPlacement.restype = wintypes.BOOL

        u32.SetWindowPlacement.argtypes = [
            wintypes.HWND,
            ctypes.POINTER(_WINDOWPLACEMENT),
        ]
        u32.SetWindowPlacement.restype = wintypes.BOOL

        u32.GetWindowLongW.argtypes = [wintypes.HWND, ctypes.c_int]
        u32.GetWindowLongW.restype = wintypes.LONG

        u32.GetWindowTextLengthW.argtypes = [wintypes.HWND]
        u32.GetWindowTextLengthW.restype = ctypes.c_int

        u32.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
        u32.GetWindowTextW.restype = ctypes.c_int

        u32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
        u32.GetClassNameW.restype = ctypes.c_int

        u32.GetWindowThreadProcessId.argtypes = [
            wintypes.HWND,
            ctypes.POINTER(wintypes.DWORD),
        ]
        u32.GetWindowThreadProcessId.restype = wintypes.DWORD

        u32.EnumWindows.argtypes = [_WNDENUMPROC, wintypes.LPARAM]
        u32.EnumWindows.restype = wintypes.BOOL

        u32.MonitorFromWindow.argtypes = [wintypes.HWND, wintypes.DWORD]
        u32.MonitorFromWindow.restype = wintypes.HMONITOR

        u32.GetMonitorInfoW.argtypes = [
            wintypes.HMONITOR,
            ctypes.POINTER(_MONITORINFO),
        ]
        u32.GetMonitorInfoW.restype = wintypes.BOOL

        dwm = self.dwmapi
        dwm.DwmGetWindowAttribute.argtypes = [
            wintypes.HWND,
            wintypes.DWORD,
            ctypes.c_void_p,
            wintypes.DWORD,
        ]
        dwm.DwmGetWindowAttribute.restype = ctypes.c_long

        sh = self.shcore
        sh.SetProcessDpiAwareness.argtypes = [ctypes.c_int]
        sh.SetProcessDpiAwareness.restype = ctypes.c_long

        sh.GetDpiForMonitor.argtypes = [
            wintypes.HMONITOR,
            ctypes.c_int,
            ctypes.POINTER(wintypes.UINT),
            ctypes.POINTER(wintypes.UINT),
        ]
        sh.GetDpiForMonitor.restype = ctypes.c_long

        k32 = self.kernel32
        k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        k32.OpenProcess.restype = wintypes.HANDLE

        k32.QueryFullProcessImageNameW.argtypes = [
            wintypes.HANDLE,
            wintypes.DWORD,
            wintypes.LPWSTR,
            ctypes.POINTER(wintypes.DWORD),
        ]
        k32.QueryFullProcessImageNameW.restype = wintypes.BOOL

        k32.CloseHandle.argtypes = [wintypes.HANDLE]
        k32.CloseHandle.restype = wintypes.BOOL

        k32.GetCurrentThreadId.argtypes = []
        k32.GetCurrentThreadId.restype = wintypes.DWORD


_LIBS: _Win32Libs | None = None


def _get_libs() -> _Win32Libs:
    """获取延迟初始化的 Win32 动态库集合。"""
    global _LIBS
    if _LIBS is None:
        _LIBS = _Win32Libs()
    return _LIBS


# ---------------------------------------------------------------------------
# 内部辅助函数
# ---------------------------------------------------------------------------


class _PlacementData:
    """``GetWindowPlacement`` 读取结果的不可变副本（使用 __slots__ 避免顶层导入 dataclasses）。"""

    __slots__ = ("flags", "show_cmd", "min_pos", "max_pos", "normal_rect")

    def __init__(
        self,
        flags: int,
        show_cmd: int,
        min_pos: tuple[int, int],
        max_pos: tuple[int, int],
        normal_rect: tuple[int, int, int, int],
    ) -> None:
        self.flags = flags
        self.show_cmd = show_cmd
        self.min_pos = min_pos
        self.max_pos = max_pos
        self.normal_rect = normal_rect


class _WindowSnapshot:
    """撤销栈内部保存的单个窗口状态快照。"""

    __slots__ = ("hwnd", "rect", "show_cmd", "placement")

    def __init__(
        self,
        hwnd: int,
        rect: Rect,
        show_cmd: int,
        placement: _PlacementData | None,
    ) -> None:
        self.hwnd = hwnd
        self.rect = rect
        self.show_cmd = show_cmd
        self.placement = placement


def _rect_from_win32(win_rect: wintypes.RECT) -> Rect:
    """将 Win32 ``RECT``（left/top/right/bottom）转换为 ``Rect``。"""
    from wm.types import Rect

    return Rect(
        x=int(win_rect.left),
        y=int(win_rect.top),
        width=int(win_rect.right - win_rect.left),
        height=int(win_rect.bottom - win_rect.top),
    )


def _get_outer_rect_raw(hwnd: int) -> wintypes.RECT:
    """调用 ``GetWindowRect`` 读取含隐形阴影边的窗口外框。"""
    libs = _get_libs()
    outer = wintypes.RECT()
    ctypes.set_last_error(0)
    if not libs.user32.GetWindowRect(hwnd, ctypes.byref(outer)):
        err = ctypes.get_last_error()
        raise ctypes.WinError(err)
    return outer


def _get_extended_frame_bounds(hwnd: int) -> wintypes.RECT | None:
    """调用 ``DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`` 读取可见边框。

    若窗口未启用 DWM 合成或当前不可查询，返回 ``None`` 以便调用方回退到 ``GetWindowRect``。
    """
    libs = _get_libs()
    visible = wintypes.RECT()
    hr = int(
        libs.dwmapi.DwmGetWindowAttribute(
            hwnd,
            _DWMWA_EXTENDED_FRAME_BOUNDS,
            ctypes.byref(visible),
            ctypes.sizeof(visible),
        )
    )
    if hr != _S_OK:
        return None
    return visible


def _get_visible_rect(hwnd: int) -> Rect:
    """读取窗口可见边框矩形（物理像素），DWM 查询失败时回退到 ``GetWindowRect``。"""
    visible = _get_extended_frame_bounds(hwnd)
    if visible is not None:
        return _rect_from_win32(visible)
    return _rect_from_win32(_get_outer_rect_raw(hwnd))


def _get_invisible_margins(hwnd: int) -> tuple[int, int, int, int]:
    """计算窗口外框（GetWindowRect）与可见边框（DWM）的四边隐形阴影差值。

    Returns:
        ``(left, top, right, bottom)`` 四个方向的隐形边距（物理像素）。
        调用 ``SetWindowPos`` 时：
        ``outer_x = target.x - left``，
        ``outer_y = target.y - top``，
        ``outer_w = target.width + left + right``，
        ``outer_h = target.height + top + bottom``。
    """
    outer = _get_outer_rect_raw(hwnd)
    visible = _get_extended_frame_bounds(hwnd)
    if visible is None:
        return (0, 0, 0, 0)
    return (
        int(visible.left - outer.left),
        int(visible.top - outer.top),
        int(outer.right - visible.right),
        int(outer.bottom - visible.bottom),
    )


def _is_rect_within(inner: Rect, bounds: Rect) -> bool:
    """判断矩形 ``inner`` 是否完全落在 ``bounds`` 内部（含边界贴齐）。"""
    return (
        inner.x >= bounds.x
        and inner.y >= bounds.y
        and inner.x + inner.width <= bounds.x + bounds.width
        and inner.y + inner.height <= bounds.y + bounds.height
    )


def _clamp_rect_to_bounds(rect: Rect, bounds: Rect) -> Rect:
    """将矩形钳制并平移到 ``bounds`` 内部。

    若原始宽高大于 ``bounds``，会一并把宽高钳制到 ``bounds`` 范围内，
    确保返回矩形的宽高均为正且四边均处于工作区内。
    """
    from wm.types import Rect

    width = min(max(rect.width, 1), bounds.width)
    height = min(max(rect.height, 1), bounds.height)
    max_x = bounds.x + bounds.width - width
    max_y = bounds.y + bounds.height - height
    x = min(max(rect.x, bounds.x), max_x)
    y = min(max(rect.y, bounds.y), max_y)
    return Rect(x=x, y=y, width=width, height=height)


def _apply_window_rect(hwnd: int, rect: Rect) -> None:
    """读取当前隐形阴影边距并调用一次 ``SetWindowPos`` 设置窗口可见边框。"""
    libs = _get_libs()
    left_margin, top_margin, right_margin, bottom_margin = _get_invisible_margins(hwnd)
    outer_x = rect.x - left_margin
    outer_y = rect.y - top_margin
    outer_w = rect.width + left_margin + right_margin
    outer_h = rect.height + top_margin + bottom_margin

    ctypes.set_last_error(0)
    ok = libs.user32.SetWindowPos(
        hwnd,
        None,
        outer_x,
        outer_y,
        outer_w,
        outer_h,
        _SWP_NOZORDER | _SWP_NOACTIVATE,
    )
    if not ok:
        err = ctypes.get_last_error()
        if err == _ERROR_ACCESS_DENIED:
            raise WindowAccessDenied(hwnd, "设置窗口位置/尺寸失败（可能为管理员提权窗口）")
        raise ctypes.WinError(err)


def _is_cloaked(hwnd: int) -> bool:
    """判断窗口是否被 DWM 隐藏（如后台 UWP 应用或其它虚拟桌面上的窗口）。"""
    libs = _get_libs()
    cloaked = wintypes.DWORD(0)
    hr = int(
        libs.dwmapi.DwmGetWindowAttribute(
            hwnd,
            _DWMWA_CLOAKED,
            ctypes.byref(cloaked),
            ctypes.sizeof(cloaked),
        )
    )
    return hr == _S_OK and int(cloaked.value) != 0


def _get_window_pid(hwnd: int) -> int:
    """获取窗口所属进程 ID（PID）。"""
    libs = _get_libs()
    pid = wintypes.DWORD(0)
    libs.user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
    return int(pid.value)


def _get_process_name(pid: int) -> str:
    """按 PID 查询进程可执行文件名并规范化为小写（例如 ``"msedge.exe"``）。

    使用 ``PROCESS_QUERY_LIMITED_INFORMATION`` 权限打开进程句柄，并在 ``finally``
    中确保 ``CloseHandle`` 释放，避免句柄泄漏。
    """
    if pid <= 0:
        return ""
    libs = _get_libs()
    handle = libs.kernel32.OpenProcess(_PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not handle:
        return ""
    try:
        # 逐级放大缓冲区以兼容超长路径（常规路径 1024 字符一次即可命中）
        for capacity in (1024, 4096, 32768):
            size = wintypes.DWORD(capacity)
            buf = ctypes.create_unicode_buffer(capacity)
            ctypes.set_last_error(0)
            ok = libs.kernel32.QueryFullProcessImageNameW(handle, 0, buf, ctypes.byref(size))
            if ok:
                return os.path.basename(buf.value).lower()
            if ctypes.get_last_error() != _ERROR_INSUFFICIENT_BUFFER:
                return ""
        return ""
    finally:
        libs.kernel32.CloseHandle(handle)


def _get_class_name(hwnd: int) -> str:
    """获取 Win32 窗口类名。"""
    libs = _get_libs()
    buf = ctypes.create_unicode_buffer(256)
    length = int(libs.user32.GetClassNameW(hwnd, buf, len(buf)))
    return buf.value if length > 0 else ""


def _get_window_title(hwnd: int) -> str:
    """获取窗口标题文本。"""
    libs = _get_libs()
    length = int(libs.user32.GetWindowTextLengthW(hwnd))
    if length <= 0:
        return ""
    buf = ctypes.create_unicode_buffer(length + 1)
    libs.user32.GetWindowTextW(hwnd, buf, length + 1)
    return buf.value


def _get_window_placement(hwnd: int) -> _PlacementData | None:
    """读取窗口的 ``WINDOWPLACEMENT``（含 ``showCmd`` 与 ``rcNormalPosition``）。"""
    libs = _get_libs()
    placement = _WINDOWPLACEMENT()
    placement.length = ctypes.sizeof(_WINDOWPLACEMENT)
    if not libs.user32.GetWindowPlacement(hwnd, ctypes.byref(placement)):
        return None
    normal = placement.rcNormalPosition
    return _PlacementData(
        flags=int(placement.flags),
        show_cmd=int(placement.showCmd),
        min_pos=(int(placement.ptMinPosition.x), int(placement.ptMinPosition.y)),
        max_pos=(int(placement.ptMaxPosition.x), int(placement.ptMaxPosition.y)),
        normal_rect=(
            int(normal.left),
            int(normal.top),
            int(normal.right),
            int(normal.bottom),
        ),
    )


def _set_window_placement_normal(hwnd: int, data: _PlacementData) -> None:
    """按保存的 ``rcNormalPosition`` 恢复窗口普通态位置与尺寸。"""
    libs = _get_libs()
    placement = _WINDOWPLACEMENT()
    placement.length = ctypes.sizeof(_WINDOWPLACEMENT)
    placement.flags = data.flags
    placement.showCmd = _SW_SHOWNORMAL
    placement.ptMinPosition = wintypes.POINT(data.min_pos[0], data.min_pos[1])
    placement.ptMaxPosition = wintypes.POINT(data.max_pos[0], data.max_pos[1])
    placement.rcNormalPosition = wintypes.RECT(
        data.normal_rect[0],
        data.normal_rect[1],
        data.normal_rect[2],
        data.normal_rect[3],
    )
    ctypes.set_last_error(0)
    ok = libs.user32.SetWindowPlacement(hwnd, ctypes.byref(placement))
    if not ok:
        err = ctypes.get_last_error()
        if err == _ERROR_ACCESS_DENIED:
            raise WindowAccessDenied(hwnd, "恢复窗口普通位置失败（可能为管理员提权窗口）")
        raise ctypes.WinError(err)


# ---------------------------------------------------------------------------
# 公共接口（签名与 docs/archive/v0.1-capability-a/tasks/00-interfaces.md 严格一致）
# ---------------------------------------------------------------------------


def enable_dpi_awareness() -> None:
    """启用每显示器 DPI 感知 v2（Per-Monitor Aware V2）。

    必须在程序启动最早期、创建任何窗口或调用 Qt 之前调用，确保后续所有
    Win32 API 返回与接收的坐标均为真实物理像素而非系统虚拟化坐标。
    若系统版本不支持 ``SetProcessDpiAwarenessContext`` 或调用失败，则回退到
    ``shcore.SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE)``，并兼容
    进程已设置 DPI 感知时返回的 ``E_ACCESSDENIED``。

    Returns:
        None。
    """
    libs = _get_libs()

    # 优先使用 Win10 1703+ 的 Per-Monitor V2 接口
    set_context = getattr(libs.user32, "SetProcessDpiAwarenessContext", None)
    if set_context is not None:
        ctypes.set_last_error(0)
        if set_context(ctypes.c_void_p(_DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)):
            return

    # 回退到 Win8.1+ 的 shcore.SetProcessDpiAwareness(2)
    hr = int(libs.shcore.SetProcessDpiAwareness(_PROCESS_PER_MONITOR_DPI_AWARE))
    if hr == _S_OK or (hr & 0xFFFFFFFF) == _E_ACCESSDENIED_U32:
        return
    raise OSError(f"启用 DPI 感知失败，SetProcessDpiAwareness 返回 HRESULT=0x{hr & 0xFFFFFFFF:08X}")


def get_monitor_for_window(hwnd: int) -> MonitorInfo:
    """查询指定窗口当前所在（或重叠面积最大）的显示器信息。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        对应显示器的 ``MonitorInfo``，其中工作区与分辨率均为物理像素，DPI 以 96=100% 计。
    """
    libs = _get_libs()
    if not hwnd or not libs.user32.IsWindow(hwnd):
        raise ValueError(f"无效的窗口句柄: {hwnd}")

    hmonitor = libs.user32.MonitorFromWindow(hwnd, _MONITOR_DEFAULTTONEAREST)
    if not hmonitor:
        raise OSError(f"无法获取窗口 0x{hwnd:X} 所在的显示器")

    info = _MONITORINFO()
    info.cbSize = ctypes.sizeof(_MONITORINFO)
    ctypes.set_last_error(0)
    if not libs.user32.GetMonitorInfoW(hmonitor, ctypes.byref(info)):
        err = ctypes.get_last_error()
        raise ctypes.WinError(err)

    dpi_x = wintypes.UINT(0)
    dpi_y = wintypes.UINT(0)
    hr = int(
        libs.shcore.GetDpiForMonitor(
            hmonitor,
            _MDT_EFFECTIVE_DPI,
            ctypes.byref(dpi_x),
            ctypes.byref(dpi_y),
        )
    )
    dpi = int(dpi_x.value) if hr == _S_OK and int(dpi_x.value) > 0 else _DEFAULT_DPI

    from wm.types import MonitorInfo

    work_area = _rect_from_win32(info.rcWork)
    resolution = (
        int(info.rcMonitor.right - info.rcMonitor.left),
        int(info.rcMonitor.bottom - info.rcMonitor.top),
    )
    return MonitorInfo(
        handle=int(hmonitor),
        work_area=work_area,
        dpi=dpi,
        resolution=resolution,
    )


def get_window_info(hwnd: int) -> WindowInfo:
    """按窗口句柄查询单个窗口的完整信息快照。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        包含进程名、类名、标题、可见边框矩形（物理像素）、所在显示器及最小尺寸的
        ``WindowInfo``。由于跨进程无法可靠读取 ``WM_GETMINMAXINFO``，``min_size``
        固定返回 ``None``，由后续探测阶段通过实际回读发现应用下限。
    """
    from wm.types import WindowInfo

    libs = _get_libs()
    if not hwnd or not libs.user32.IsWindow(hwnd):
        raise ValueError(f"无效的窗口句柄: {hwnd}")

    pid = _get_window_pid(hwnd)
    process_name = _get_process_name(pid)
    class_name = _get_class_name(hwnd)
    title = _get_window_title(hwnd)
    rect = _get_visible_rect(hwnd)
    monitor = get_monitor_for_window(hwnd)

    return WindowInfo(
        hwnd=int(hwnd),
        process_name=process_name,
        class_name=class_name,
        title=title,
        rect=rect,
        monitor=monitor,
        min_size=None,
    )


def is_window_maximized(hwnd: int) -> bool:
    """判断指定窗口当前是否处于最大化状态。

    封装 Win32 ``IsZoomed``；当句柄非正或已失效时直接返回 ``False``，
    避免把系统无效句柄误判为有效状态。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        窗口有效且处于最大化状态时返回 ``True``，否则返回 ``False``。
    """
    if hwnd <= 0:
        return False
    libs = _get_libs()
    if not libs.user32.IsWindow(hwnd):
        return False
    return bool(libs.user32.IsZoomed(hwnd))


def get_window_normal_rect(hwnd: int) -> Rect | None:
    """通过 ``GetWindowPlacement`` 读取窗口还原后的普通态矩形（``rcNormalPosition``）。

    最大化窗口当前的可见边框等于整个工作区，若直接交给多窗口排布求解器，
    兜底包络会以为该窗口“至少要占满整屏”从而被求解器跳过。通过读取
    ``rcNormalPosition`` 可在不闪烁还原窗口的前提下拿到其普通态尺寸。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        有效普通态矩形 ``Rect``；句柄无效或查询失败返回 ``None``。
    """
    if hwnd <= 0:
        return None
    libs = _get_libs()
    if not libs.user32.IsWindow(hwnd):
        return None
    data = _get_window_placement(hwnd)
    if data is None:
        return None
    left, top, right, bottom = data.normal_rect
    width = right - left
    height = bottom - top
    if width <= 0 or height <= 0:
        return None
    from wm.types import Rect

    return Rect(x=left, y=top, width=width, height=height)


def is_window_minimized(hwnd: int) -> bool:
    """判断指定窗口当前是否处于最小化状态。

    封装 Win32 ``IsIconic``；当句柄非正或已失效时直接返回 ``False``。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        窗口有效且处于最小化状态时返回 ``True``，否则返回 ``False``。
    """
    if hwnd <= 0:
        return False
    libs = _get_libs()
    if not libs.user32.IsWindow(hwnd):
        return False
    return bool(libs.user32.IsIconic(hwnd))


def is_window_topmost(hwnd: int) -> bool:
    """判断指定窗口是否带有置顶扩展样式（``WS_EX_TOPMOST``）。

    用于托盘回退枚举目标窗口时过滤悬浮置顶小窗（如画中画、悬浮工具条等），
    避免误把置顶浮窗当作用户最近操作的普通业务窗口。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        窗口有效且扩展样式包含 ``WS_EX_TOPMOST`` 时返回 ``True``，否则返回 ``False``。
    """
    if hwnd <= 0:
        return False
    libs = _get_libs()
    if not libs.user32.IsWindow(hwnd):
        return False
    ex_style = int(libs.user32.GetWindowLongW(hwnd, _GWL_EXSTYLE))
    return bool(ex_style & _WS_EX_TOPMOST)


def is_window_noactivate(hwnd: int) -> bool:
    """判断指定窗口是否带有不可激活扩展样式（``WS_EX_NOACTIVATE``）。

    带有 ``WS_EX_NOACTIVATE`` 的窗口通常是输入法候选栏、系统浮层或通知气泡等
    不接收前台焦点的辅助窗体，托盘回退查找目标窗口时应将其跳过。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        窗口有效且扩展样式包含 ``WS_EX_NOACTIVATE`` 时返回 ``True``，否则返回 ``False``。
    """
    if hwnd <= 0:
        return False
    libs = _get_libs()
    if not libs.user32.IsWindow(hwnd):
        return False
    ex_style = int(libs.user32.GetWindowLongW(hwnd, _GWL_EXSTYLE))
    return bool(ex_style & _WS_EX_NOACTIVATE)


def get_foreground_window() -> WindowInfo | None:
    """获取当前前台活动窗口的信息快照。

    Returns:
        当前前台窗口对应的 ``WindowInfo``；若无有效前台窗口（如桌面、任务栏、
        托盘溢出面板、本进程自身窗口或权限不足无法读取的特殊窗口）则返回 ``None``。
    """
    libs = _get_libs()
    hwnd = libs.user32.GetForegroundWindow()
    if not hwnd:
        return None
    hwnd_int = int(hwnd)

    shell_hwnd = libs.user32.GetShellWindow()
    desktop_hwnd = libs.user32.GetDesktopWindow()
    if (shell_hwnd and hwnd_int == int(shell_hwnd)) or (
        desktop_hwnd and hwnd_int == int(desktop_hwnd)
    ):
        return None

    # 过滤本进程自身窗口（如托盘菜单或未来浮层），避免误将自身当作适配目标
    if _get_window_pid(hwnd_int) == os.getpid():
        return None

    try:
        info = get_window_info(hwnd_int)
    except (OSError, ValueError, WindowAccessDenied):
        return None

    if info.class_name in _SHELL_WINDOW_CLASSES:
        return None
    return info


def list_visible_windows() -> list[WindowInfo]:
    """枚举当前桌面上所有可见的常规顶层窗口。

    过滤规则：
    1. 不可见窗口（``IsWindowVisible`` 为假）；
    2. 本进程自身创建的窗口；
    3. 工具窗口（含 ``WS_EX_TOOLWINDOW`` 样式）；
    4. 被 DWM 隐藏的窗口（``DWMWA_CLOAKED != 0``，如后台 UWP 或其他虚拟桌面窗口）；
    5. 桌面/任务栏等系统外壳窗口；
    6. 无标题窗口；
    7. 零尺寸或负尺寸窗口。

    Returns:
        可见顶层窗口的 ``WindowInfo`` 列表。
    """
    libs = _get_libs()
    own_pid = os.getpid()
    shell_hwnd = libs.user32.GetShellWindow()
    shell_hwnd_int = int(shell_hwnd) if shell_hwnd else 0

    raw_hwnds: list[int] = []

    def _enum_callback(hwnd: int, _lparam: int) -> bool:
        if hwnd:
            raw_hwnds.append(int(hwnd))
        return True

    callback = _WNDENUMPROC(_enum_callback)
    libs.user32.EnumWindows(callback, 0)

    from wm.types import WindowInfo

    windows: list[WindowInfo] = []
    for hwnd in raw_hwnds:
        if shell_hwnd_int and hwnd == shell_hwnd_int:
            continue
        if not libs.user32.IsWindowVisible(hwnd):
            continue
        pid = _get_window_pid(hwnd)
        if pid == own_pid:
            continue
        ex_style = int(libs.user32.GetWindowLongW(hwnd, _GWL_EXSTYLE))
        if ex_style & _WS_EX_TOOLWINDOW:
            continue
        if _is_cloaked(hwnd):
            continue
        if int(libs.user32.GetWindowTextLengthW(hwnd)) <= 0:
            continue

        try:
            class_name = _get_class_name(hwnd)
            if class_name in _SHELL_WINDOW_CLASSES:
                continue
            title = _get_window_title(hwnd)
            if not title.strip():
                continue
            rect = _get_visible_rect(hwnd)
            if rect.width <= 0 or rect.height <= 0:
                continue
            # 仅对通过全部前置过滤的窗口打开进程句柄与查询显示器，减少无谓系统调用
            process_name = _get_process_name(pid)
            monitor = get_monitor_for_window(hwnd)
        except (OSError, ValueError):
            # 枚举过程中窗口可能刚好被关闭，跳过即可
            continue

        windows.append(
            WindowInfo(
                hwnd=hwnd,
                process_name=process_name,
                class_name=class_name,
                title=title,
                rect=rect,
                monitor=monitor,
                min_size=None,
            )
        )

    return windows


def set_window_rect(hwnd: int, rect: Rect) -> None:
    """将目标窗口调整到指定的可见边框位置与尺寸。

    实现步骤：
    1. 若窗口处于最大化或最小化状态，先调用 ``ShowWindow(hwnd, SW_RESTORE)`` 还原，
       避免最大化溢出边或最小化虚拟坐标导致边距计算错误；
    2. 正式调整前检查当前可见边框是否完全处于所在显示器工作区内；若任意一边超出
       工作区（例如窗口被拖到半屏外），先平移/钳制进工作区，避免跨屏/越界导致
       DWM 隐形阴影边距失真或缩放被系统截断；
    3. 重新计算 ``GetWindowRect`` 与 ``DWMWA_EXTENDED_FRAME_BOUNDS`` 的隐形阴影边差值，
       调用 ``SetWindowPos(..., SWP_NOZORDER | SWP_NOACTIVATE)`` 移动并缩放窗口；
    4. 设置后立即读回实际可见边框；若宽高与目标不一致（如 DPI 缩放切换后边距变化），
       重新读取隐形边距并最多重试一次 ``SetWindowPos``，避免碰到应用最小尺寸时死循环；
    5. 若系统返回 ``ERROR_ACCESS_DENIED``（如管理员提权窗口），抛出 ``WindowAccessDenied``。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。
        rect: 目标可见边框矩形，单位：物理像素。

    Returns:
        None。

    Raises:
        ValueError: 句柄无效或目标矩形宽高非正数时抛出。
        WindowAccessDenied: 目标窗口因提权等权限保护拒绝修改时抛出。
        OSError: 其他 Win32 API 调用失败时抛出。
    """
    if rect.width <= 0 or rect.height <= 0:
        raise ValueError(f"目标矩形宽高必须大于 0，收到: {rect.width}x{rect.height}")

    libs = _get_libs()
    if not hwnd or not libs.user32.IsWindow(hwnd):
        raise ValueError(f"无效的窗口句柄: {hwnd}")

    if libs.user32.IsZoomed(hwnd) or libs.user32.IsIconic(hwnd):
        ctypes.set_last_error(0)
        prev_visible = libs.user32.ShowWindow(hwnd, _SW_RESTORE)
        err = ctypes.get_last_error()
        if not prev_visible and err == _ERROR_ACCESS_DENIED:
            raise WindowAccessDenied(hwnd, "还原窗口失败（可能为管理员提权窗口）")

    # 窗口位于屏幕外或跨工作区边界时，先将其挪入当前显示器工作区再计算隐形边距
    current_rect = _get_visible_rect(hwnd)
    work_area = get_monitor_for_window(hwnd).work_area
    if (
        work_area.width > 0
        and work_area.height > 0
        and not _is_rect_within(current_rect, work_area)
    ):
        in_bounds_rect = _clamp_rect_to_bounds(current_rect, work_area)
        _apply_window_rect(hwnd, in_bounds_rect)

    _apply_window_rect(hwnd, rect)

    # 读回校验：若首次缩放后可见宽高与预期不符，重算隐形边距并最多重试一次
    actual_rect = _get_visible_rect(hwnd)
    if (actual_rect.width, actual_rect.height) != (rect.width, rect.height):
        _apply_window_rect(hwnd, rect)


def activate_window(hwnd: int) -> bool:
    """将目标窗口置前并设为前台活动窗口（不修改系统原生 Alt+Tab 行为）。

    实现步骤：
    1. 若窗口处于最小化状态，先调用 ``ShowWindow(SW_RESTORE)`` 还原；
    2. 调用 ``SetWindowPos(HWND_TOP, SWP_NOMOVE | SWP_NOSIZE)`` 与 ``BringWindowToTop``
       抬升 Z 序到顶层；
    3. 调用 ``SetForegroundWindow`` 赋予输入焦点；若受前台锁限制未能直接切换，
       短暂通过 ``AttachThreadInput`` 借用当前前台线程输入队列完成置前，随后立即解绑。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        成功抬升并激活返回 ``True``；句柄无效或被系统拒绝时返回 ``False``。
    """
    if hwnd <= 0:
        return False
    libs = _get_libs()
    if not libs.user32.IsWindow(hwnd):
        return False

    if libs.user32.IsIconic(hwnd):
        libs.user32.ShowWindow(hwnd, _SW_RESTORE)

    swp_nomove_nosize = 0x0001 | 0x0002
    z_ok = bool(libs.user32.SetWindowPos(hwnd, 0, 0, 0, 0, 0, swp_nomove_nosize))
    libs.user32.BringWindowToTop(hwnd)
    if libs.user32.SetForegroundWindow(hwnd):
        return True

    fg_hwnd = int(libs.user32.GetForegroundWindow() or 0)
    if fg_hwnd and fg_hwnd != hwnd:
        dummy_pid = wintypes.DWORD(0)
        fg_tid = int(libs.user32.GetWindowThreadProcessId(fg_hwnd, ctypes.byref(dummy_pid)) or 0)
        cur_tid = int(libs.kernel32.GetCurrentThreadId() or 0)
        if fg_tid and cur_tid and fg_tid != cur_tid:
            attached = bool(libs.user32.AttachThreadInput(cur_tid, fg_tid, True))
            try:
                libs.user32.SetWindowPos(hwnd, 0, 0, 0, 0, 0, swp_nomove_nosize)
                libs.user32.BringWindowToTop(hwnd)
                libs.user32.SetForegroundWindow(hwnd)
            finally:
                if attached:
                    libs.user32.AttachThreadInput(cur_tid, fg_tid, False)

    return bool(int(libs.user32.GetForegroundWindow() or 0) == hwnd or z_ok)


class UndoStack:
    """窗口位置与尺寸操作的内存撤销栈（默认最多保留 20 步）。

    作为撤销安全网，任何移动、缩放或自动探测开始前都应将受影响窗口压栈。
    由于 ``WindowInfo`` 不包含窗口显示状态字段，压栈时会主动调用
    ``GetWindowPlacement`` 记录 ``showCmd``（普通/最大化/最小化）与
    ``rcNormalPosition``，还原时先恢复普通态尺寸，再恢复最大化/最小化状态。
    """

    def __init__(self, max_steps: int = _DEFAULT_UNDO_MAX_STEPS) -> None:
        if max_steps <= 0:
            raise ValueError(f"撤销栈容量必须大于 0，收到: {max_steps}")
        self._stack: deque[list[_WindowSnapshot]] = deque(maxlen=max_steps)

    def __len__(self) -> int:
        """返回当前撤销栈中已保存的操作步数。"""
        return len(self._stack)

    def push(self, windows: list[WindowInfo]) -> None:
        """将一批受影响窗口的当前状态压入撤销栈。

        Args:
            windows: 即将被修改的窗口快照列表（含句柄与原始可见边框，单位：物理像素）。

        Returns:
            None。
        """
        if not windows:
            return
        snapshots: list[_WindowSnapshot] = []
        for win in windows:
            placement = _get_window_placement(win.hwnd)
            show_cmd = placement.show_cmd if placement is not None else _SW_SHOWNORMAL
            snapshots.append(
                _WindowSnapshot(
                    hwnd=win.hwnd,
                    rect=win.rect,
                    show_cmd=show_cmd,
                    placement=placement,
                )
            )
        self._stack.append(snapshots)

    def discard_last(self) -> bool:
        """丢弃栈顶记录而不还原窗口（用于“压栈后发现什么都没动”的空操作）。

        Returns:
            栈非空并成功丢弃返回 ``True``，否则 ``False``。
        """
        if not self._stack:
            return False
        self._stack.pop()
        return True

    def pop_and_restore(self) -> bool:
        """弹出栈顶记录并依次恢复对应窗口的原始位置、尺寸与显示状态。

        已关闭的窗口会被安全跳过；最大化或最小化窗口先恢复普通态尺寸，再恢复
        最大化/最小化状态。

        Returns:
            若撤销栈非空并完成本次出栈恢复返回 ``True``；若撤销栈为空则返回 ``False``。
        """
        if not self._stack:
            return False

        libs = _get_libs()
        snapshots = self._stack.pop()
        for snap in snapshots:
            if not snap.hwnd or not libs.user32.IsWindow(snap.hwnd):
                continue
            self._restore_snapshot(snap)
        return True

    def discard_top(self) -> bool:
        """只弹出栈顶记录、不还原任何窗口。

        用于“窗口已经被别人还原过”的场景：例如自动探测被取消或失败时，Prober 已在
        ``finally`` 里把窗口恢复到探测前状态；此时再 ``pop_and_restore`` 会对最大化窗口
        再执行一次“先还原普通尺寸、再最大化”，造成一次可见的闪烁。

        Returns:
            撤销栈非空并已丢弃栈顶记录返回 ``True``；撤销栈为空返回 ``False``。
        """
        if not self._stack:
            return False
        self._stack.pop()
        return True

    def _restore_snapshot(self, snap: _WindowSnapshot) -> None:
        """恢复单个窗口快照对应的尺寸与显示状态。"""
        libs = _get_libs()
        if snap.show_cmd in (_SW_SHOWMAXIMIZED, _SW_SHOWMINIMIZED):
            # 先恢复普通态尺寸，再恢复最大化/最小化状态
            if snap.placement is not None:
                nr = snap.placement.normal_rect
                if nr[2] > nr[0] and nr[3] > nr[1]:
                    _set_window_placement_normal(snap.hwnd, snap.placement)
                else:
                    set_window_rect(snap.hwnd, snap.rect)
            else:
                set_window_rect(snap.hwnd, snap.rect)

            ctypes.set_last_error(0)
            prev_visible = libs.user32.ShowWindow(snap.hwnd, snap.show_cmd)
            err = ctypes.get_last_error()
            if not prev_visible and err == _ERROR_ACCESS_DENIED:
                raise WindowAccessDenied(snap.hwnd, "恢复窗口显示状态失败（可能为管理员提权窗口）")
            return

        set_window_rect(snap.hwnd, snap.rect)


# ---------------------------------------------------------------------------
# 命令行自测入口（延迟导入 argparse，避免影响模块冷导入耗时）
# ---------------------------------------------------------------------------


def _parse_size(size_str: str) -> tuple[int, int]:
    """解析形如 ``1200x800`` 的尺寸字符串。"""
    normalized = size_str.strip().lower()
    if "x" not in normalized:
        raise ValueError(f"尺寸格式无效，应为 WIDTHxHEIGHT（例如 1200x800），收到: {size_str!r}")
    parts = normalized.split("x", maxsplit=1)
    try:
        width = int(parts[0])
        height = int(parts[1])
    except ValueError as exc:
        raise ValueError(f"尺寸必须为整数（例如 1200x800），收到: {size_str!r}") from exc
    if width <= 0 or height <= 0:
        raise ValueError(f"宽高必须大于 0，收到: {width}x{height}")
    return width, height


def _parse_hwnd(hwnd_str: str) -> int:
    """解析十进制或十六进制（``0x...``）窗口句柄字符串。"""
    try:
        hwnd = int(hwnd_str.strip(), 0)
    except ValueError as exc:
        raise ValueError(f"窗口句柄格式无效: {hwnd_str!r}") from exc
    if hwnd <= 0:
        raise ValueError(f"窗口句柄必须大于 0，收到: {hwnd}")
    return hwnd


def _cli_main(argv: list[str] | None = None) -> int:
    """命令行自测工具入口。"""
    import argparse

    parser = argparse.ArgumentParser(
        prog="python -m wm.winapi",
        description="Windows 窗口底层控制自测工具（坐标单位：物理像素）",
    )
    parser.add_argument(
        "--list",
        action="store_true",
        dest="list_windows",
        help="列出所有可见顶层窗口的进程名、类名、可见边框与隐形边距",
    )
    parser.add_argument(
        "--set",
        nargs=2,
        metavar=("HWND", "WIDTHxHEIGHT"),
        help="将指定句柄的窗口调整到目标可见宽高（例如 --set 0x102A4 1200x800）",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="配合 --set 使用，仅打印将要设置的可见边框与补偿后外框，不实际移动窗口",
    )
    args = parser.parse_args(argv)

    if not args.list_windows and not args.set:
        parser.print_help()
        return 1

    enable_dpi_awareness()

    if args.list_windows:
        windows = list_visible_windows()
        print(f"共找到 {len(windows)} 个可见顶层窗口：")
        for win in windows:
            try:
                ml, mt, mr, mb = _get_invisible_margins(win.hwnd)
            except OSError:
                ml = mt = mr = mb = 0
            r = win.rect
            print(
                f"hwnd=0x{win.hwnd:08X} ({win.hwnd}) | "
                f"process={win.process_name or '<unknown>'} | "
                f"class={win.class_name} | "
                f"visible=({r.x}, {r.y}, {r.width}x{r.height}) | "
                f"margins=(L={ml}, T={mt}, R={mr}, B={mb}) | "
                f"dpi={win.monitor.dpi} | "
                f"title={win.title}"
            )

    if args.set:
        from wm.types import Rect

        hwnd_str, size_str = args.set
        hwnd = _parse_hwnd(hwnd_str)
        width, height = _parse_size(size_str)
        current = get_window_info(hwnd)
        target = Rect(x=current.rect.x, y=current.rect.y, width=width, height=height)
        ml, mt, mr, mb = _get_invisible_margins(hwnd)
        outer_x = target.x - ml
        outer_y = target.y - mt
        outer_w = target.width + ml + mr
        outer_h = target.height + mt + mb

        if args.dry_run:
            print(
                f"[DRY-RUN] hwnd=0x{hwnd:08X} ({current.process_name}) | "
                f"current=({current.rect.x}, {current.rect.y}, "
                f"{current.rect.width}x{current.rect.height}) -> "
                f"target_visible=({target.x}, {target.y}, {target.width}x{target.height}) | "
                f"compensated_outer=({outer_x}, {outer_y}, {outer_w}x{outer_h}) | "
                f"margins=(L={ml}, T={mt}, R={mr}, B={mb})"
            )
        else:
            set_window_rect(hwnd, target)
            after = get_window_info(hwnd)
            ar = after.rect
            dx = ar.x - target.x
            dy = ar.y - target.y
            dw = ar.width - target.width
            dh = ar.height - target.height
            print(
                f"[SET] hwnd=0x{hwnd:08X} ({current.process_name}) | "
                f"target=({target.x}, {target.y}, {target.width}x{target.height}) | "
                f"actual=({ar.x}, {ar.y}, {ar.width}x{ar.height}) | "
                f"delta=(dx={dx}, dy={dy}, dw={dw}, dh={dh})"
            )

    return 0


if __name__ == "__main__":
    raise SystemExit(_cli_main(sys.argv[1:]))
