"""Win32 常量、结构体与 DLL 原型，供窗口操作模块共享。"""

from __future__ import annotations

import ctypes
from ctypes import wintypes
from typing import Any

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
