"""只读查询：窗口、进程、显示器、DWM 边框与桌面枚举。"""

from __future__ import annotations

import ctypes
import os
from ctypes import wintypes
from typing import TYPE_CHECKING

from wm._winapi_native import (
    _DEFAULT_DPI,
    _DWMWA_CLOAKED,
    _DWMWA_EXTENDED_FRAME_BOUNDS,
    _ERROR_INSUFFICIENT_BUFFER,
    _GWL_EXSTYLE,
    _MDT_EFFECTIVE_DPI,
    _MONITOR_DEFAULTTONEAREST,
    _MONITORINFO,
    _PROCESS_QUERY_LIMITED_INFORMATION,
    _S_OK,
    _SHELL_WINDOW_CLASSES,
    _WNDENUMPROC,
    _WS_EX_NOACTIVATE,
    _WS_EX_TOOLWINDOW,
    _WS_EX_TOPMOST,
    WindowAccessDenied,
)

if TYPE_CHECKING:
    from wm._winapi_native import _Win32Libs
    from wm.types import MonitorInfo, Rect, WindowInfo


def _get_libs() -> _Win32Libs:
    # 延迟引用公开模块，继续使用同一个 DLL 实例与原有测试替换点。
    from wm.winapi import _get_libs as get_libs

    return get_libs()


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
    from wm.winapi import _get_window_placement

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
