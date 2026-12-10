"""wm.winapi 模块单元测试。

通过模拟 Win32 / DWM / SHCore / Kernel32 底层调用，覆盖：
- DPI 感知启用与回退逻辑；
- DWM 可见边框读取与隐形阴影边补偿数学；
- 最大化/最小化窗口先 SW_RESTORE 再读取边距与设置的调用顺序；
- 提权窗口 ERROR_ACCESS_DENIED 抛出 WindowAccessDenied；
- list_visible_windows 各类过滤条件与句柄释放；
- UndoStack 20 步上限、GetWindowPlacement 记录与先普通尺寸后最大化/最小化还原顺序；
- 命令行自测工具解析与 --dry-run / --set / --list 行为；
- wm.winapi 冷导入耗时 < 50 ms 且无 UIA/截图/PySide6/numpy 依赖。
"""

from __future__ import annotations

import ctypes
import os
import subprocess
import sys
from collections.abc import Callable
from ctypes import wintypes
from dataclasses import dataclass, field
from statistics import median
from typing import Any

import pytest

from wm import winapi
from wm.types import MonitorInfo, Rect, WindowInfo

# ---------------------------------------------------------------------------
# 假 Win32 环境构造器（用于隔离真实桌面状态）
# ---------------------------------------------------------------------------


_SW_SHOWNOACTIVATE = 4


@dataclass
class _FakeWindow:
    """模拟单个 Win32 窗口状态。"""

    hwnd: int
    pid: int = 4321
    exe_path: str = r"C:\Program Files\Microsoft\Edge\Application\MsEdge.exe"
    class_name: str = "Chrome_WidgetWin_1"
    title: str = "测试窗口"
    visible: bool = True
    cloaked: int = 0
    ex_style: int = 0
    zoomed: bool = False
    iconic: bool = False
    # 普通态与最大化态可配置不同外框/可见边框，用于验证还原顺序
    outer_rect: tuple[int, int, int, int] = (93, 100, 1307, 907)
    visible_rect: tuple[int, int, int, int] | None = (100, 100, 1300, 900)
    restored_outer_rect: tuple[int, int, int, int] | None = None
    restored_visible_rect: tuple[int, int, int, int] | None = None
    normal_placement_rect: tuple[int, int, int, int] = (100, 100, 1300, 900)
    dwm_frame_hr: int = 0
    monitor_handle: int = 0x10001
    access_denied_on_set: bool = False
    access_denied_on_show: bool = False
    set_pos_error: int = 0
    set_pos_hook: Callable[[_FakeWindow, int, int, int, int], None] | None = None


@dataclass
class _FakeMonitor:
    """模拟单个 Win32 显示器信息。"""

    handle: int = 0x10001
    monitor_rect: tuple[int, int, int, int] = (0, 0, 2560, 1440)
    work_rect: tuple[int, int, int, int] = (0, 0, 2560, 1392)
    dpi: int = 120
    dpi_hr: int = 0


@dataclass
class _FakeWin32Libs:
    """替换 wm.winapi._LIBS 的模拟 Win32 动态库集合。"""

    windows: dict[int, _FakeWindow] = field(default_factory=dict)
    monitors: dict[int, _FakeMonitor] = field(default_factory=lambda: {0x10001: _FakeMonitor()})
    foreground_hwnd: int = 0
    shell_hwnd: int = 0
    desktop_hwnd: int = 0
    dpi_context_result: int = 1
    has_dpi_context_api: bool = True
    shcore_dpi_hr: int = 0
    calls: list[tuple[str, Any]] = field(default_factory=list)
    opened_handles: set[int] = field(default_factory=set)
    closed_handles: set[int] = field(default_factory=set)
    _next_handle: int = 5000

    def __post_init__(self) -> None:
        self.user32 = _FakeUser32(self)
        self.dwmapi = _FakeDwmapi(self)
        self.shcore = _FakeShcore(self)
        self.kernel32 = _FakeKernel32(self)


class _FakeUser32:
    """模拟 user32.dll 常用接口。"""

    def __init__(self, state: _FakeWin32Libs) -> None:
        self._state = state
        if state.has_dpi_context_api:
            self.SetProcessDpiAwarenessContext = self._set_process_dpi_awareness_context

    def _set_process_dpi_awareness_context(self, value: ctypes.c_void_p) -> int:
        self._state.calls.append(("SetProcessDpiAwarenessContext", value.value))
        return self._state.dpi_context_result

    def GetForegroundWindow(self) -> int:
        return self._state.foreground_hwnd

    def GetShellWindow(self) -> int:
        return self._state.shell_hwnd

    def GetDesktopWindow(self) -> int:
        return self._state.desktop_hwnd

    def IsWindow(self, hwnd: int) -> int:
        return 1 if hwnd in self._state.windows else 0

    def IsWindowVisible(self, hwnd: int) -> int:
        win = self._state.windows.get(hwnd)
        return 1 if (win and win.visible) else 0

    def IsZoomed(self, hwnd: int) -> int:
        win = self._state.windows.get(hwnd)
        return 1 if (win and win.zoomed) else 0

    def IsIconic(self, hwnd: int) -> int:
        win = self._state.windows.get(hwnd)
        return 1 if (win and win.iconic) else 0

    def ShowWindow(self, hwnd: int, cmd: int) -> int:
        self._state.calls.append(("ShowWindow", (hwnd, cmd)))
        win = self._state.windows.get(hwnd)
        if win is None:
            return 0
        if win.access_denied_on_show:
            ctypes.set_last_error(winapi._ERROR_ACCESS_DENIED)
            return 0
        was_visible = 1 if win.visible else 0
        if cmd == winapi._SW_RESTORE:
            win.zoomed = False
            win.iconic = False
            if win.restored_outer_rect is not None:
                win.outer_rect = win.restored_outer_rect
            if win.restored_visible_rect is not None:
                win.visible_rect = win.restored_visible_rect
        elif cmd == winapi._SW_SHOWMAXIMIZED:
            win.zoomed = True
            win.iconic = False
        elif cmd == winapi._SW_SHOWMINIMIZED:
            win.zoomed = False
            win.iconic = True
        elif cmd in (winapi._SW_SHOWNORMAL, _SW_SHOWNOACTIVATE):
            win.zoomed = False
            win.iconic = False
            if cmd == winapi._SW_SHOWNORMAL:
                self._state.foreground_hwnd = hwnd
        return was_visible

    def GetWindowRect(self, hwnd: int, rect_ptr: Any) -> int:
        self._state.calls.append(("GetWindowRect", hwnd))
        win = self._state.windows.get(hwnd)
        if win is None:
            ctypes.set_last_error(1400)
            return 0
        rect = rect_ptr._obj
        rect.left, rect.top, rect.right, rect.bottom = win.outer_rect
        return 1

    def SetWindowPos(
        self,
        hwnd: int,
        insert_after: Any,
        x: int,
        y: int,
        cx: int,
        cy: int,
        flags: int,
    ) -> int:
        self._state.calls.append(("SetWindowPos", (hwnd, x, y, cx, cy, flags)))
        win = self._state.windows.get(hwnd)
        if win is None:
            ctypes.set_last_error(1400)
            return 0
        if win.access_denied_on_set:
            ctypes.set_last_error(winapi._ERROR_ACCESS_DENIED)
            return 0
        if win.set_pos_error:
            ctypes.set_last_error(win.set_pos_error)
            return 0

        if win.set_pos_hook is not None:
            win.set_pos_hook(win, x, y, cx, cy)
            return 1

        # 模拟移动后保持相同隐形边距，便于后续回读验证
        if win.visible_rect is not None and win.dwm_frame_hr == 0:
            ml = win.visible_rect[0] - win.outer_rect[0]
            mt = win.visible_rect[1] - win.outer_rect[1]
            mr = win.outer_rect[2] - win.visible_rect[2]
            mb = win.outer_rect[3] - win.visible_rect[3]
            win.outer_rect = (x, y, x + cx, y + cy)
            win.visible_rect = (x + ml, y + mt, x + cx - mr, y + cy - mb)
        else:
            win.outer_rect = (x, y, x + cx, y + cy)
        return 1

    def GetWindowPlacement(self, hwnd: int, placement_ptr: Any) -> int:
        self._state.calls.append(("GetWindowPlacement", hwnd))
        win = self._state.windows.get(hwnd)
        if win is None:
            return 0
        wp = placement_ptr._obj
        if win.zoomed:
            wp.showCmd = winapi._SW_SHOWMAXIMIZED
        elif win.iconic:
            wp.showCmd = winapi._SW_SHOWMINIMIZED
        else:
            wp.showCmd = winapi._SW_SHOWNORMAL
        wp.flags = 0
        wp.ptMinPosition = wintypes.POINT(-1, -1)
        wp.ptMaxPosition = wintypes.POINT(-1, -1)
        left, top, right, bottom = win.normal_placement_rect
        wp.rcNormalPosition = wintypes.RECT(left, top, right, bottom)
        return 1

    def SetWindowPlacement(self, hwnd: int, placement_ptr: Any) -> int:
        wp = placement_ptr._obj
        normal = (
            int(wp.rcNormalPosition.left),
            int(wp.rcNormalPosition.top),
            int(wp.rcNormalPosition.right),
            int(wp.rcNormalPosition.bottom),
        )
        self._state.calls.append(("SetWindowPlacement", (hwnd, int(wp.showCmd), normal)))
        win = self._state.windows.get(hwnd)
        if win is None:
            ctypes.set_last_error(1400)
            return 0
        if win.access_denied_on_set:
            ctypes.set_last_error(winapi._ERROR_ACCESS_DENIED)
            return 0
        win.normal_placement_rect = normal
        win.zoomed = int(wp.showCmd) == winapi._SW_SHOWMAXIMIZED
        win.iconic = int(wp.showCmd) == winapi._SW_SHOWMINIMIZED
        return 1

    def GetWindowLongW(self, hwnd: int, index: int) -> int:
        win = self._state.windows.get(hwnd)
        if win is None:
            return 0
        return win.ex_style if index == winapi._GWL_EXSTYLE else 0

    def GetWindowTextLengthW(self, hwnd: int) -> int:
        win = self._state.windows.get(hwnd)
        return len(win.title) if win else 0

    def GetWindowTextW(self, hwnd: int, buf: Any, max_count: int) -> int:
        win = self._state.windows.get(hwnd)
        if win is None:
            return 0
        text = win.title[: max_count - 1]
        buf.value = text
        return len(text)

    def GetClassNameW(self, hwnd: int, buf: Any, max_count: int) -> int:
        win = self._state.windows.get(hwnd)
        if win is None:
            return 0
        text = win.class_name[: max_count - 1]
        buf.value = text
        return len(text)

    def GetWindowThreadProcessId(self, hwnd: int, pid_ptr: Any) -> int:
        win = self._state.windows.get(hwnd)
        pid_ptr._obj.value = win.pid if win else 0
        return 1

    def EnumWindows(self, callback: Any, lparam: int) -> int:
        for hwnd in list(self._state.windows.keys()):
            if not callback(hwnd, lparam):
                break
        return 1

    def MonitorFromWindow(self, hwnd: int, _flags: int) -> int:
        win = self._state.windows.get(hwnd)
        return win.monitor_handle if win else 0

    def GetMonitorInfoW(self, hmonitor: int, info_ptr: Any) -> int:
        mon = self._state.monitors.get(hmonitor)
        if mon is None:
            return 0
        mi = info_ptr._obj
        mi.rcMonitor = wintypes.RECT(*mon.monitor_rect)
        mi.rcWork = wintypes.RECT(*mon.work_rect)
        mi.dwFlags = 1
        return 1


class _FakeDwmapi:
    """模拟 dwmapi.dll 常用接口。"""

    def __init__(self, state: _FakeWin32Libs) -> None:
        self._state = state

    def DwmGetWindowAttribute(
        self,
        hwnd: int,
        attr: int,
        out_ptr: Any,
        _size: int,
    ) -> int:
        self._state.calls.append(("DwmGetWindowAttribute", (hwnd, attr)))
        win = self._state.windows.get(hwnd)
        if win is None:
            return -2147024890  # E_HANDLE
        if attr == winapi._DWMWA_EXTENDED_FRAME_BOUNDS:
            if win.dwm_frame_hr != 0 or win.visible_rect is None:
                return win.dwm_frame_hr if win.dwm_frame_hr != 0 else -2147467259
            rect = out_ptr._obj
            rect.left, rect.top, rect.right, rect.bottom = win.visible_rect
            return 0
        if attr == winapi._DWMWA_CLOAKED:
            out_ptr._obj.value = win.cloaked
            return 0
        return -2147024809


class _FakeShcore:
    """模拟 shcore.dll 常用接口。"""

    def __init__(self, state: _FakeWin32Libs) -> None:
        self._state = state

    def SetProcessDpiAwareness(self, level: int) -> int:
        self._state.calls.append(("SetProcessDpiAwareness", level))
        return self._state.shcore_dpi_hr

    def GetDpiForMonitor(
        self,
        hmonitor: int,
        _dpi_type: int,
        dpi_x_ptr: Any,
        dpi_y_ptr: Any,
    ) -> int:
        mon = self._state.monitors.get(hmonitor)
        if mon is None:
            return -2147024809
        if mon.dpi_hr != 0:
            return mon.dpi_hr
        dpi_x_ptr._obj.value = mon.dpi
        dpi_y_ptr._obj.value = mon.dpi
        return 0


class _FakeKernel32:
    """模拟 kernel32.dll 进程路径查询接口，并追踪句柄开关。"""

    def __init__(self, state: _FakeWin32Libs) -> None:
        self._state = state
        self._handle_to_pid: dict[int, int] = {}

    def OpenProcess(self, _access: int, _inherit: bool, pid: int) -> int:
        handle = self._state._next_handle
        self._state._next_handle += 1
        self._state.opened_handles.add(handle)
        self._handle_to_pid[handle] = pid
        return handle

    def QueryFullProcessImageNameW(
        self,
        handle: int,
        _flags: int,
        buf: Any,
        size_ptr: Any,
    ) -> int:
        pid = self._handle_to_pid.get(handle)
        for win in self._state.windows.values():
            if win.pid == pid:
                if len(win.exe_path) >= int(size_ptr._obj.value):
                    ctypes.set_last_error(winapi._ERROR_INSUFFICIENT_BUFFER)
                    return 0
                buf.value = win.exe_path
                size_ptr._obj.value = len(win.exe_path)
                return 1
        return 0

    def CloseHandle(self, handle: int) -> int:
        self._state.closed_handles.add(handle)
        return 1


@pytest.fixture
def fake_win32(monkeypatch: pytest.MonkeyPatch) -> _FakeWin32Libs:
    """将 wm.winapi 的底层库替换为可观测的模拟实现。"""
    libs = _FakeWin32Libs()
    monkeypatch.setattr(winapi, "_LIBS", libs)
    return libs


def _make_window_info(hwnd: int, rect: Rect) -> WindowInfo:
    """构造测试用 WindowInfo 对象。"""
    monitor = MonitorInfo(
        handle=0x10001,
        work_area=Rect(0, 0, 2560, 1392),
        dpi=120,
        resolution=(2560, 1440),
    )
    return WindowInfo(
        hwnd=hwnd,
        process_name="msedge.exe",
        class_name="Chrome_WidgetWin_1",
        title="Edge",
        rect=rect,
        monitor=monitor,
        min_size=None,
    )


# ---------------------------------------------------------------------------
# 1. DPI 感知启用与回退
# ---------------------------------------------------------------------------


def test_enable_dpi_awareness_prefers_v2(fake_win32: _FakeWin32Libs) -> None:
    """优先以 -4 调用 SetProcessDpiAwarenessContext，成功时不调用 shcore 回退。"""
    winapi.enable_dpi_awareness()

    assert len(fake_win32.calls) == 1
    name, arg = fake_win32.calls[0]
    assert name == "SetProcessDpiAwarenessContext"
    # 64 位或 32 位指针均应对应有符号 -4
    assert arg == ctypes.c_void_p(-4).value


def test_enable_dpi_awareness_fallback_to_shcore(fake_win32: _FakeWin32Libs) -> None:
    """SetProcessDpiAwarenessContext 返回 0 时回退 shcore.SetProcessDpiAwareness(2)。"""
    fake_win32.dpi_context_result = 0
    fake_win32.shcore_dpi_hr = 0

    winapi.enable_dpi_awareness()

    assert [name for name, _ in fake_win32.calls] == [
        "SetProcessDpiAwarenessContext",
        "SetProcessDpiAwareness",
    ]
    assert fake_win32.calls[1] == ("SetProcessDpiAwareness", 2)


def test_enable_dpi_awareness_accepts_e_accessdenied(fake_win32: _FakeWin32Libs) -> None:
    """进程已设置 DPI 感知时，shcore 返回 E_ACCESSDENIED (0x80070005) 应静默通过。"""
    fake_win32.dpi_context_result = 0
    fake_win32.shcore_dpi_hr = -2147024891  # 0x80070005 有符号 32 位表示

    winapi.enable_dpi_awareness()
    assert fake_win32.calls[-1] == ("SetProcessDpiAwareness", 2)


def test_enable_dpi_awareness_missing_context_api_and_error(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """旧系统无 SetProcessDpiAwarenessContext 且 shcore 返回异常码时抛出 OSError。"""
    libs = _FakeWin32Libs(has_dpi_context_api=False, shcore_dpi_hr=-2147024809)
    monkeypatch.setattr(winapi, "_LIBS", libs)

    with pytest.raises(OSError, match="0x80070057"):
        winapi.enable_dpi_awareness()


# ---------------------------------------------------------------------------
# 2. 可见边框、隐形阴影边补偿与最大化/最小化还原顺序
# ---------------------------------------------------------------------------


def test_set_window_rect_shadow_margin_compensation(fake_win32: _FakeWin32Libs) -> None:
    """验证标准 7px 隐形阴影边距补偿计算与 SetWindowPos 标志位。"""
    fake_win32.windows[0x101] = _FakeWindow(
        hwnd=0x101,
        outer_rect=(93, 100, 1307, 907),
        visible_rect=(100, 100, 1300, 900),
    )

    winapi.set_window_rect(0x101, Rect(x=200, y=150, width=1000, height=700))

    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    assert set_pos_calls == [
        (
            0x101,
            193,  # 200 - 7
            150,  # 150 - 0
            1014,  # 1000 + 7 + 7
            707,  # 700 + 0 + 7
            winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE,
        )
    ]
    # 模拟回读可见边框应与目标精确一致
    info = winapi.get_window_info(0x101)
    assert info.rect == Rect(x=200, y=150, width=1000, height=700)


def test_set_window_rect_asymmetric_high_dpi_margins(fake_win32: _FakeWin32Libs) -> None:
    """验证高 DPI 非对称隐形边距（如 150% 缩放 L=11, T=1, R=10, B=11）的补偿数学。"""
    fake_win32.windows[0x102] = _FakeWindow(
        hwnd=0x102,
        outer_rect=(89, 99, 1310, 911),
        visible_rect=(100, 100, 1300, 900),
    )

    winapi.set_window_rect(0x102, Rect(x=0, y=0, width=1200, height=800))

    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    assert set_pos_calls == [
        (
            0x102,
            -11,  # 0 - 11
            -1,  # 0 - 1
            1221,  # 1200 + 11 + 10
            812,  # 800 + 1 + 11
            winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE,
        )
    ]


def test_set_window_rect_falls_back_when_dwm_fails(fake_win32: _FakeWin32Libs) -> None:
    """DWM 查询失败时按 0 边距处理，get_window_info 回退 GetWindowRect。"""
    fake_win32.windows[0x103] = _FakeWindow(
        hwnd=0x103,
        outer_rect=(50, 60, 850, 660),
        visible_rect=None,
        dwm_frame_hr=-2147467259,
    )

    info = winapi.get_window_info(0x103)
    assert info.rect == Rect(x=50, y=60, width=800, height=600)

    winapi.set_window_rect(0x103, Rect(x=10, y=20, width=640, height=480))
    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    assert set_pos_calls == [
        (0x103, 10, 20, 640, 480, winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE)
    ]


def test_set_window_rect_restores_maximized_before_reading_margins(
    fake_win32: _FakeWin32Libs,
) -> None:
    """最大化窗口必须先 ShowWindow(SW_RESTORE)，再读取还原态阴影边并 SetWindowPos。"""
    fake_win32.windows[0x104] = _FakeWindow(
        hwnd=0x104,
        zoomed=True,
        # 最大化时外框四边溢出 8px
        outer_rect=(-8, -8, 2568, 1400),
        visible_rect=(0, 0, 2560, 1392),
        # 还原后普通态阴影边为 L=7, T=0, R=7, B=7
        restored_outer_rect=(93, 100, 1307, 907),
        restored_visible_rect=(100, 100, 1300, 900),
    )

    winapi.set_window_rect(0x104, Rect(x=100, y=100, width=1200, height=800))

    # 验证严格顺序：ShowWindow(SW_RESTORE) 发生在任何矩形查询与 SetWindowPos 之前
    call_names = [name for name, _ in fake_win32.calls]
    assert call_names[0] == "ShowWindow"
    assert fake_win32.calls[0] == ("ShowWindow", (0x104, winapi._SW_RESTORE))
    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    # 还原后已在工作区内且读回一致，仅调用 1 次 SetWindowPos，且使用还原后的 (7, 0, 7, 7) 边距
    assert set_pos_calls == [
        (0x104, 93, 100, 1214, 807, winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE),
    ]


def test_set_window_rect_restores_minimized_first(fake_win32: _FakeWin32Libs) -> None:
    """最小化窗口同样先 ShowWindow(SW_RESTORE) 再设置尺寸。"""
    fake_win32.windows[0x105] = _FakeWindow(
        hwnd=0x105,
        iconic=True,
        outer_rect=(-32000, -32000, -31840, -31972),
        visible_rect=(-32000, -32000, -31840, -31972),
        restored_outer_rect=(93, 100, 1307, 907),
        restored_visible_rect=(100, 100, 1300, 900),
    )

    winapi.set_window_rect(0x105, Rect(x=120, y=80, width=1000, height=600))

    assert fake_win32.calls[0] == ("ShowWindow", (0x105, winapi._SW_RESTORE))
    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    assert set_pos_calls == [
        (0x105, 113, 80, 1014, 607, winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE),
    ]


def test_set_window_rect_in_work_area_and_exact_readback_calls_once(
    fake_win32: _FakeWin32Libs,
) -> None:
    """窗口完全在工作区内且首次设置后读回尺寸一致时，仅调用 1 次 SetWindowPos。"""
    fake_win32.windows[0x106] = _FakeWindow(
        hwnd=0x106,
        outer_rect=(193, 100, 1207, 807),
        visible_rect=(200, 100, 1200, 800),
    )

    winapi.set_window_rect(0x106, Rect(x=300, y=120, width=900, height=650))

    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    assert len(set_pos_calls) == 1
    assert set_pos_calls[0] == (
        0x106,
        293,
        120,
        914,
        657,
        winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE,
    )


def test_set_window_rect_offscreen_moves_into_work_area_before_resize(
    fake_win32: _FakeWin32Libs,
) -> None:
    """窗口一半在屏幕外（且超出工作区宽度）时，先钳制挪入工作区，再重算边距设目标尺寸。"""

    def _on_set_pos(win: _FakeWindow, x: int, y: int, cx: int, cy: int) -> None:
        # 模拟窗口挪入工作区后，DWM 隐形边距由失真值 (0,0,0,0) 恢复为真实值 (7,0,7,7)
        win.outer_rect = (x, y, x + cx, y + cy)
        win.visible_rect = (x + 7, y, x + cx - 7, y + cy - 7)

    fake_win32.windows[0x107] = _FakeWindow(
        hwnd=0x107,
        # 初始位于工作区右侧与上方越界，且宽度 2800 大于工作区宽度 2560
        outer_rect=(2000, -100, 4800, 700),
        visible_rect=(2000, -100, 4800, 700),
        set_pos_hook=_on_set_pos,
    )

    winapi.set_window_rect(0x107, Rect(x=100, y=100, width=1200, height=800))

    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    # 第 1 次：先按工作区 (0, 0, 2560, 1392) 钳制宽高与位置挪入工作区
    # 第 2 次：重算真实隐形边距 (7, 0, 7, 7) 后设置目标 1200x800，读回一致不再重试
    assert set_pos_calls == [
        (0x107, 0, 0, 2560, 800, winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE),
        (0x107, 93, 100, 1214, 807, winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE),
    ]
    assert winapi.get_window_info(0x107).rect == Rect(x=100, y=100, width=1200, height=800)


def test_set_window_rect_retries_once_on_readback_mismatch(
    fake_win32: _FakeWin32Libs,
) -> None:
    """首次设置后读回宽高不一致时，重新读取隐形边距并重试 1 次后精确匹配。"""
    attempt = 0

    def _on_set_pos(win: _FakeWindow, x: int, y: int, cx: int, cy: int) -> None:
        nonlocal attempt
        attempt += 1
        win.outer_rect = (x, y, x + cx, y + cy)
        # 模拟首次设置时因跨 DPI 边距从 (7,0,7,7) 变为 (10,0,10,10)，导致首次可见宽高少 6x3
        win.visible_rect = (x + 10, y, x + cx - 10, y + cy - 10)

    fake_win32.windows[0x108] = _FakeWindow(
        hwnd=0x108,
        outer_rect=(93, 100, 1307, 907),
        visible_rect=(100, 100, 1300, 900),
        set_pos_hook=_on_set_pos,
    )

    winapi.set_window_rect(0x108, Rect(x=200, y=150, width=1000, height=700))

    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    assert attempt == 2
    assert set_pos_calls == [
        # 首次按旧边距 (7, 0, 7, 7) 补偿
        (0x108, 193, 150, 1014, 707, winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE),
        # 读回发现实际为 994x697 != 1000x700，重读新边距 (10, 0, 10, 10) 并重试 1 次
        (0x108, 190, 150, 1020, 710, winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE),
    ]
    assert winapi.get_window_info(0x108).rect == Rect(x=200, y=150, width=1000, height=700)


def test_set_window_rect_stops_after_single_retry_on_min_size(
    fake_win32: _FakeWin32Libs,
) -> None:
    """遇到应用 min_size 限制导致重试后仍不一致时，最多只重试 1 次，不会死循环。"""

    def _on_set_pos(win: _FakeWindow, x: int, y: int, cx: int, cy: int) -> None:
        # 模拟应用强制最小可见宽度 900、最小高度 650
        actual_cx = max(cx, 914)
        actual_cy = max(cy, 657)
        win.outer_rect = (x, y, x + actual_cx, y + actual_cy)
        win.visible_rect = (x + 7, y, x + actual_cx - 7, y + actual_cy - 7)

    fake_win32.windows[0x109] = _FakeWindow(
        hwnd=0x109,
        outer_rect=(93, 100, 1307, 907),
        visible_rect=(100, 100, 1300, 900),
        set_pos_hook=_on_set_pos,
    )

    winapi.set_window_rect(0x109, Rect(x=200, y=150, width=500, height=400))

    set_pos_calls = [arg for name, arg in fake_win32.calls if name == "SetWindowPos"]
    # 首次设置 + 最多 1 次重试 = 共 2 次
    assert len(set_pos_calls) == 2
    assert winapi.get_window_info(0x109).rect == Rect(x=200, y=150, width=900, height=650)


def test_set_window_rect_raises_window_access_denied(fake_win32: _FakeWin32Libs) -> None:
    """管理员提权窗口返回 ERROR_ACCESS_DENIED (5) 时抛出 WindowAccessDenied。"""
    fake_win32.windows[0x201] = _FakeWindow(hwnd=0x201, access_denied_on_set=True)

    with pytest.raises(winapi.WindowAccessDenied) as exc_info:
        winapi.set_window_rect(0x201, Rect(x=100, y=100, width=800, height=600))

    assert isinstance(exc_info.value, PermissionError)
    assert exc_info.value.hwnd == 0x201


def test_set_window_rect_raises_access_denied_on_restore(fake_win32: _FakeWin32Libs) -> None:
    """最大化提权窗口在 SW_RESTORE 即被拒绝时抛出 WindowAccessDenied。"""
    fake_win32.windows[0x202] = _FakeWindow(
        hwnd=0x202,
        zoomed=True,
        access_denied_on_show=True,
    )

    with pytest.raises(winapi.WindowAccessDenied):
        winapi.set_window_rect(0x202, Rect(x=100, y=100, width=800, height=600))


def test_set_window_rect_validation_and_other_oserror(fake_win32: _FakeWin32Libs) -> None:
    """非法尺寸/句柄抛 ValueError；其他 Win32 错误抛普通 OSError 而非 WindowAccessDenied。"""
    fake_win32.windows[0x203] = _FakeWindow(hwnd=0x203, set_pos_error=1400)

    with pytest.raises(ValueError):
        winapi.set_window_rect(0x203, Rect(x=0, y=0, width=0, height=600))
    with pytest.raises(ValueError):
        winapi.set_window_rect(0x9999, Rect(x=0, y=0, width=800, height=600))

    with pytest.raises(OSError) as exc_info:
        winapi.set_window_rect(0x203, Rect(x=0, y=0, width=800, height=600))
    assert not isinstance(exc_info.value, winapi.WindowAccessDenied)


# ---------------------------------------------------------------------------
# 3. 窗口枚举过滤、前台窗口、显示器信息与进程句柄释放
# ---------------------------------------------------------------------------


def test_list_visible_windows_filters_and_closes_handles(fake_win32: _FakeWin32Libs) -> None:
    """验证不可见、cloaked、工具窗口、无标题、零尺寸、本进程、外壳窗口均被过滤，且进程句柄全部关闭。"""
    own_pid = os.getpid()
    fake_win32.shell_hwnd = 0x308
    fake_win32.windows = {
        0x301: _FakeWindow(
            hwnd=0x301,
            pid=1001,
            exe_path=r"C:\Apps\WeChat\WeChat.EXE",
            class_name="WeChatMainWndForPC",
            title="微信",
        ),
        0x302: _FakeWindow(hwnd=0x302, pid=1002, visible=False, title="隐藏窗口"),
        0x303: _FakeWindow(hwnd=0x303, pid=1003, cloaked=1, title="后台 UWP"),
        0x304: _FakeWindow(
            hwnd=0x304,
            pid=1004,
            ex_style=winapi._WS_EX_TOOLWINDOW,
            title="悬浮工具窗",
        ),
        0x305: _FakeWindow(hwnd=0x305, pid=1005, title=""),
        0x306: _FakeWindow(
            hwnd=0x306,
            pid=1006,
            title="零尺寸窗口",
            outer_rect=(0, 0, 0, 0),
            visible_rect=(0, 0, 0, 0),
        ),
        0x307: _FakeWindow(hwnd=0x307, pid=own_pid, title="本程序自身窗口"),
        0x308: _FakeWindow(
            hwnd=0x308,
            pid=1008,
            class_name="Progman",
            title="Program Manager",
        ),
    }

    result = winapi.list_visible_windows()

    assert len(result) == 1
    win = result[0]
    assert win.hwnd == 0x301
    assert win.process_name == "wechat.exe"
    assert win.class_name == "WeChatMainWndForPC"
    assert win.title == "微信"
    assert win.min_size is None
    assert win.monitor.dpi == 120
    assert win.monitor.resolution == (2560, 1440)
    assert win.monitor.work_area == Rect(0, 0, 2560, 1392)
    # 所有打开的进程句柄必须全部释放
    assert fake_win32.opened_handles == fake_win32.closed_handles
    assert len(fake_win32.opened_handles) == 1


def test_get_foreground_window_and_shell_filtering(fake_win32: _FakeWin32Libs) -> None:
    """前台为常规窗口返回 WindowInfo，为 0、本进程或桌面/任务栏/溢出面板时返回 None。"""
    own_pid = os.getpid()
    fake_win32.windows[0x401] = _FakeWindow(hwnd=0x401, title="Edge")
    fake_win32.windows[0x402] = _FakeWindow(
        hwnd=0x402,
        class_name="Shell_TrayWnd",
        title="任务栏",
    )
    fake_win32.windows[0x404] = _FakeWindow(
        hwnd=0x404,
        pid=own_pid,
        class_name="Qt6120QWindowIcon",
        title="自身托盘菜单",
    )

    fake_win32.foreground_hwnd = 0
    assert winapi.get_foreground_window() is None

    fake_win32.foreground_hwnd = 0x402
    assert winapi.get_foreground_window() is None

    # 本进程自身窗口必须被过滤
    fake_win32.foreground_hwnd = 0x404
    assert winapi.get_foreground_window() is None

    # 托盘溢出面板与系统浮层类名必须全部被过滤
    for idx, cls_name in enumerate(
        (
            "NotifyIconOverflowWindow",
            "TopLevelWindowForOverflowXamlIsland",
            "Windows.UI.Core.CoreWindow",
            "Shell_InputSwitchTopLevelWindow",
            "TaskListThumbnailWnd",
            "Shell_Dim",
        ),
        start=0x410,
    ):
        fake_win32.windows[idx] = _FakeWindow(hwnd=idx, class_name=cls_name, title=cls_name)
        fake_win32.foreground_hwnd = idx
        assert winapi.get_foreground_window() is None

    fake_win32.foreground_hwnd = 0x401
    fg = winapi.get_foreground_window()
    assert fg is not None
    assert fg.hwnd == 0x401
    assert fg.process_name == "msedge.exe"


def test_get_monitor_for_window_dpi_fallback(fake_win32: _FakeWin32Libs) -> None:
    """GetDpiForMonitor 失败时回退默认 96 DPI。"""
    fake_win32.monitors[0x20002] = _FakeMonitor(
        handle=0x20002,
        monitor_rect=(0, 0, 1920, 1080),
        work_rect=(0, 0, 1920, 1040),
        dpi=144,
        dpi_hr=-2147467259,
    )
    fake_win32.windows[0x403] = _FakeWindow(hwnd=0x403, monitor_handle=0x20002)

    mon = winapi.get_monitor_for_window(0x403)
    assert mon.handle == 0x20002
    assert mon.dpi == 96
    assert mon.resolution == (1920, 1080)
    assert mon.work_area == Rect(0, 0, 1920, 1040)


def test_window_state_query_helpers(fake_win32: _FakeWin32Libs) -> None:
    """验证最大化、最小化、置顶与不可激活 4 个只读状态查询函数及其无效句柄保护。"""
    assert winapi._WS_EX_TOPMOST == 0x00000008
    assert winapi._WS_EX_NOACTIVATE == 0x08000000

    fake_win32.windows = {
        0x701: _FakeWindow(hwnd=0x701, title="普通窗口"),
        0x702: _FakeWindow(hwnd=0x702, zoomed=True, title="最大化窗口"),
        0x703: _FakeWindow(hwnd=0x703, iconic=True, title="最小化窗口"),
        0x704: _FakeWindow(
            hwnd=0x704,
            ex_style=winapi._WS_EX_TOPMOST,
            title="置顶窗口",
        ),
        0x705: _FakeWindow(
            hwnd=0x705,
            ex_style=winapi._WS_EX_NOACTIVATE,
            title="不可激活浮层",
        ),
        0x706: _FakeWindow(
            hwnd=0x706,
            ex_style=winapi._WS_EX_TOPMOST | winapi._WS_EX_NOACTIVATE | winapi._WS_EX_TOOLWINDOW,
            title="组合扩展样式窗口",
        ),
        0x707: _FakeWindow(
            hwnd=0x707,
            ex_style=winapi._WS_EX_TOOLWINDOW,
            title="仅工具样式窗口",
        ),
    }

    # 普通窗口全部为 False
    assert winapi.is_window_maximized(0x701) is False
    assert winapi.is_window_minimized(0x701) is False
    assert winapi.is_window_topmost(0x701) is False
    assert winapi.is_window_noactivate(0x701) is False

    # 最大化与最小化状态
    assert winapi.is_window_maximized(0x702) is True
    assert winapi.is_window_minimized(0x702) is False
    assert winapi.is_window_minimized(0x703) is True
    assert winapi.is_window_maximized(0x703) is False

    # 置顶与不可激活扩展样式（单独与组合）
    assert winapi.is_window_topmost(0x704) is True
    assert winapi.is_window_noactivate(0x704) is False
    assert winapi.is_window_noactivate(0x705) is True
    assert winapi.is_window_topmost(0x705) is False
    assert winapi.is_window_topmost(0x706) is True
    assert winapi.is_window_noactivate(0x706) is True
    assert winapi.is_window_topmost(0x707) is False
    assert winapi.is_window_noactivate(0x707) is False

    # 非正或无效句柄一律返回 False，不抛异常
    for invalid_hwnd in (0, -1, 0x9999):
        assert winapi.is_window_maximized(invalid_hwnd) is False
        assert winapi.is_window_minimized(invalid_hwnd) is False
        assert winapi.is_window_topmost(invalid_hwnd) is False
        assert winapi.is_window_noactivate(invalid_hwnd) is False


# ---------------------------------------------------------------------------
# 4. UndoStack（20 步上限、GetWindowPlacement、先普通后最大化/最小化、跳过已关闭窗口）
# ---------------------------------------------------------------------------


def test_undo_stack_empty_returns_false(fake_win32: _FakeWin32Libs) -> None:
    """空撤销栈 pop_and_restore 返回 False；push 空列表不压栈。"""
    stack = winapi.UndoStack()
    assert stack.pop_and_restore() is False
    stack.push([])
    assert len(stack) == 0
    assert stack.pop_and_restore() is False


def test_undo_stack_append_requires_same_live_group(fake_win32: _FakeWin32Libs) -> None:
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    fake_win32.windows[0x502] = _FakeWindow(hwnd=0x502)
    first = _make_window_info(0x501, Rect(100, 100, 600, 400))
    second = _make_window_info(0x502, Rect(800, 100, 500, 400))
    stack = winapi.UndoStack()
    token = stack.push([first])
    stack.append_to_group(second, token)
    assert len(stack) == 1
    assert stack.pop_and_restore()
    assert winapi.get_window_info(0x502).rect == second.rect
    with pytest.raises(RuntimeError):
        stack.append_to_group(second, token)
    stack.push([first])
    with pytest.raises(RuntimeError):
        stack.append_to_group(second, token)
    assert len(stack) == 1


def test_undo_atomic_token_and_first_snapshot(fake_win32: _FakeWin32Libs) -> None:
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    first = _make_window_info(0x501, Rect(100, 100, 600, 400))
    newer = _make_window_info(0x501, Rect(200, 200, 600, 400))
    stack = winapi.UndoStack()
    token = stack.push([first])
    assert token is not None
    stack.append_to_group(newer, token)
    assert stack.pop_and_restore()
    assert winapi.get_window_info(0x501).rect == first.rect


def test_undo_guarded_discard_does_not_remove_new_group(fake_win32: _FakeWin32Libs) -> None:
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    win = _make_window_info(0x501, Rect(100, 100, 600, 400))
    stack = winapi.UndoStack()
    token = stack.push([win])
    stack.push([win])
    with pytest.raises(RuntimeError):
        stack.discard_group(token)
    assert len(stack) == 2


def test_append_interleaved_push_does_not_pollute_new_group(
    fake_win32: _FakeWin32Libs, monkeypatch: pytest.MonkeyPatch
) -> None:
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    fake_win32.windows[0x502] = _FakeWindow(hwnd=0x502)
    first = _make_window_info(0x501, Rect(100, 100, 600, 400))
    other = _make_window_info(0x502, Rect(800, 100, 500, 400))
    stack = winapi.UndoStack()
    token = stack.push([first])
    original = winapi._get_window_placement

    def interleaved(hwnd: int) -> object:
        monkeypatch.setattr(winapi, "_get_window_placement", original)
        stack.push([other])
        return original(hwnd)

    monkeypatch.setattr(winapi, "_get_window_placement", interleaved)
    with pytest.raises(RuntimeError):
        stack.append_to_group(other, token)
    with pytest.raises(RuntimeError):
        stack.pop_group(token)
    assert len(stack) == 2
    assert stack.pop_and_restore()
    stack.append_to_group(other, token)


def test_r2_older_group_restore_skips_newer_owner(fake_win32: _FakeWin32Libs) -> None:
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    old = _make_window_info(0x501, Rect(100, 100, 600, 400))
    new = _make_window_info(0x501, Rect(200, 200, 600, 400))
    stack = winapi.UndoStack()
    old_token = stack.push([old])
    stack.push([new])
    winapi.set_window_rect(0x501, Rect(300, 300, 600, 400))
    stack.restore_group_snapshot(old_token)
    assert winapi.get_window_info(0x501).rect == Rect(300, 300, 600, 400)
    assert stack.pop_and_restore()
    assert winapi.get_window_info(0x501).rect == new.rect


def test_r1_partial_restore_continues_other_maximized_window(fake_win32: _FakeWin32Libs) -> None:
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    fake_win32.windows[0x502] = _FakeWindow(hwnd=0x502, zoomed=True)
    stack = winapi.UndoStack()
    token = stack.push([winapi.get_window_info(0x501), winapi.get_window_info(0x502)])
    fake_win32.windows[0x501].access_denied_on_set = True
    fake_win32.windows[0x502].zoomed = False
    with pytest.raises(ExceptionGroup, match="撤销窗口失败"):
        stack.pop_group(token)
    assert fake_win32.windows[0x502].zoomed


def test_p2_undo_normal_window_does_not_call_show_window(fake_win32: _FakeWin32Libs) -> None:
    """普通态窗口撤销只改矩形，不调用带激活语义的 ShowWindow，前台窗口保持不变。"""
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    fake_win32.foreground_hwnd = 0x999
    stack = winapi.UndoStack()
    stack.push([winapi.get_window_info(0x501)])
    winapi.set_window_rect(0x501, Rect(300, 300, 600, 400))
    fake_win32.calls.clear()
    assert stack.pop_and_restore()
    assert not [c for c in fake_win32.calls if c[0] == "ShowWindow"]
    assert fake_win32.foreground_hwnd == 0x999


def test_p2_undo_to_normal_from_maximized_uses_noactivate(fake_win32: _FakeWin32Libs) -> None:
    """快照为普通态、当前被最大化时，用不激活的方式还原显示状态。"""
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    fake_win32.foreground_hwnd = 0x999
    stack = winapi.UndoStack()
    stack.push([winapi.get_window_info(0x501)])
    fake_win32.windows[0x501].zoomed = True
    fake_win32.calls.clear()
    assert stack.pop_and_restore()
    shows = [c for c in fake_win32.calls if c[0] == "ShowWindow"]
    assert shows == [("ShowWindow", (0x501, _SW_SHOWNOACTIVATE))]
    assert not fake_win32.windows[0x501].zoomed
    assert fake_win32.foreground_hwnd == 0x999


def test_undo_stack_discard_top_pops_without_restoring(fake_win32: _FakeWin32Libs) -> None:
    """discard_top 只丢弃栈顶记录，不调用任何改窗口的 API；空栈返回 False。"""
    fake_win32.windows[0x509] = _FakeWindow(hwnd=0x509)
    stack = winapi.UndoStack()
    assert stack.discard_top() is False
    stack.push([_make_window_info(0x509, Rect(100, 100, 1200, 800))])
    stack.push([_make_window_info(0x509, Rect(150, 120, 1000, 700))])

    fake_win32.calls.clear()
    assert stack.discard_top() is True
    assert len(stack) == 1
    assert fake_win32.calls == []

    # 剩下的是更早的那一步
    assert stack.pop_and_restore() is True
    assert winapi.get_window_info(0x509).rect == Rect(100, 100, 1200, 800)
    assert stack.discard_top() is False


def test_undo_stack_normal_window_lifo_restore(fake_win32: _FakeWin32Libs) -> None:
    """连续记录 3 步普通窗口尺寸并撤销 3 次，按 LIFO 顺序精确恢复。"""
    fake_win32.windows[0x501] = _FakeWindow(hwnd=0x501)
    stack = winapi.UndoStack()
    rects = [
        Rect(100, 100, 1200, 800),
        Rect(150, 120, 1000, 700),
        Rect(200, 140, 800, 600),
    ]
    for r in rects:
        stack.push([_make_window_info(0x501, r)])

    assert len(stack) == 3
    for expected in reversed(rects):
        assert stack.pop_and_restore() is True
        assert winapi.get_window_info(0x501).rect == expected
    assert stack.pop_and_restore() is False


def test_undo_stack_maximized_window_uses_placement_and_order(
    fake_win32: _FakeWin32Libs,
) -> None:
    """最大化窗口先恢复显示状态，再更新普通态矩形并保持最大化。"""
    fake_win32.windows[0x502] = _FakeWindow(
        hwnd=0x502,
        zoomed=True,
        outer_rect=(-8, -8, 2568, 1400),
        visible_rect=(0, 0, 2560, 1392),
        restored_outer_rect=(93, 100, 1307, 907),
        restored_visible_rect=(100, 100, 1300, 900),
        normal_placement_rect=(200, 150, 1400, 950),
    )
    stack = winapi.UndoStack()
    win_before = winapi.get_window_info(0x502)

    fake_win32.calls.clear()
    stack.push([win_before])
    assert ("GetWindowPlacement", 0x502) in fake_win32.calls

    # 模拟后续把窗口还原并缩放到 1200x800
    winapi.set_window_rect(0x502, Rect(100, 100, 1200, 800))
    assert fake_win32.windows[0x502].zoomed is False

    # 恢复显示状态后更新普通态 rcNormalPosition，不能取消最大化。
    fake_win32.calls.clear()
    assert stack.pop_and_restore() is True

    assert [c for c in fake_win32.calls if c[0] != "GetWindowPlacement"] == [
        ("ShowWindow", (0x502, winapi._SW_SHOWMAXIMIZED)),
        ("SetWindowPlacement", (0x502, winapi._SW_SHOWMAXIMIZED, (200, 150, 1400, 950))),
    ]
    assert fake_win32.windows[0x502].zoomed is True
    assert fake_win32.windows[0x502].normal_placement_rect == (200, 150, 1400, 950)


def test_undo_stack_minimized_window_restores_normal_then_minimized(
    fake_win32: _FakeWin32Libs,
) -> None:
    """最小化窗口先恢复显示状态，再更新普通态位置。"""
    fake_win32.windows[0x503] = _FakeWindow(
        hwnd=0x503,
        iconic=True,
        normal_placement_rect=(80, 60, 1080, 760),
    )
    stack = winapi.UndoStack()
    stack.push([_make_window_info(0x503, Rect(80, 60, 1000, 700))])

    fake_win32.windows[0x503].iconic = False
    fake_win32.calls.clear()
    assert stack.pop_and_restore() is True

    assert [c for c in fake_win32.calls if c[0] != "GetWindowPlacement"] == [
        ("ShowWindow", (0x503, winapi._SW_SHOWMINIMIZED)),
        ("SetWindowPlacement", (0x503, winapi._SW_SHOWMINIMIZED, (80, 60, 1080, 760))),
    ]
    assert fake_win32.windows[0x503].iconic is True


def test_undo_stack_skips_closed_windows(fake_win32: _FakeWin32Libs) -> None:
    """已关闭窗口在撤销时被安全跳过，同批次存活窗口仍正常恢复，且返回 True。"""
    fake_win32.windows[0x504] = _FakeWindow(hwnd=0x504)
    fake_win32.windows[0x505] = _FakeWindow(hwnd=0x505)
    stack = winapi.UndoStack()
    stack.push(
        [
            _make_window_info(0x504, Rect(100, 100, 800, 600)),
            _make_window_info(0x505, Rect(300, 200, 900, 700)),
        ]
    )

    # 模拟 0x504 已关闭
    del fake_win32.windows[0x504]

    assert stack.pop_and_restore() is True
    assert winapi.get_window_info(0x505).rect == Rect(300, 200, 900, 700)


def test_undo_stack_maxlen_20(fake_win32: _FakeWin32Libs) -> None:
    """撤销栈最多保存 20 步，超出时自动淘汰最旧记录。"""
    fake_win32.windows[0x506] = _FakeWindow(hwnd=0x506)
    stack = winapi.UndoStack()

    for step in range(1, 26):
        stack.push([_make_window_info(0x506, Rect(step * 10, 50, 800, 600))])

    assert len(stack) == 20
    restored_xs: list[int] = []
    while stack.pop_and_restore():
        restored_xs.append(winapi.get_window_info(0x506).rect.x)

    # 仅保留第 6 步到第 25 步（倒序恢复）
    assert restored_xs == [step * 10 for step in range(25, 5, -1)]


# ---------------------------------------------------------------------------
# 5. CLI 解析与 --list / --dry-run --set / --set 行为
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("1200x800", (1200, 800)),
        ("1920X1080", (1920, 1080)),
        (" 640x480 ", (640, 480)),
    ],
)
def test_parse_size_valid(raw: str, expected: tuple[int, int]) -> None:
    """合法尺寸字符串解析正确。"""
    assert winapi._parse_size(raw) == expected


@pytest.mark.parametrize("raw", ["1200", "0x800", "1200x0", "-10x500", "abcxdef"])
def test_parse_size_invalid(raw: str) -> None:
    """非法尺寸字符串抛出 ValueError。"""
    with pytest.raises(ValueError):
        winapi._parse_size(raw)


@pytest.mark.parametrize(("raw", "expected"), [("1024", 1024), ("0x400", 1024)])
def test_parse_hwnd_valid(raw: str, expected: int) -> None:
    """十进制与十六进制句柄解析正确。"""
    assert winapi._parse_hwnd(raw) == expected


@pytest.mark.parametrize("raw", ["0", "-1", "not_a_hwnd"])
def test_parse_hwnd_invalid(raw: str) -> None:
    """非法句柄字符串抛出 ValueError。"""
    with pytest.raises(ValueError):
        winapi._parse_hwnd(raw)


def test_cli_list_and_dry_run_set(
    fake_win32: _FakeWin32Libs,
    capsys: pytest.CaptureFixture[str],
) -> None:
    """验证 --list 输出字段，以及 --dry-run --set 不触发实际窗口移动。"""
    fake_win32.windows[0x601] = _FakeWindow(
        hwnd=0x601,
        outer_rect=(93, 100, 1307, 907),
        visible_rect=(100, 100, 1300, 900),
        title="Edge 演示",
    )

    rc = winapi._cli_main(["--list"])
    assert rc == 0
    out = capsys.readouterr().out
    assert "msedge.exe" in out
    assert "Chrome_WidgetWin_1" in out
    assert "margins=(L=7, T=0, R=7, B=7)" in out

    fake_win32.calls.clear()
    rc = winapi._cli_main(["--dry-run", "--set", "0x601", "1200x800"])
    assert rc == 0
    out = capsys.readouterr().out
    assert "[DRY-RUN]" in out
    assert "target_visible=(100, 100, 1200x800)" in out
    assert "compensated_outer=(93, 100, 1214x807)" in out
    # --dry-run 严禁调用 SetWindowPos
    assert all(name != "SetWindowPos" for name, _ in fake_win32.calls)


def test_cli_set_executes_resize(
    fake_win32: _FakeWin32Libs,
    capsys: pytest.CaptureFixture[str],
) -> None:
    """不带 --dry-run 的 --set 执行实际移动并打印误差。"""
    fake_win32.windows[0x602] = _FakeWindow(
        hwnd=0x602,
        outer_rect=(93, 100, 1307, 907),
        visible_rect=(100, 100, 1300, 900),
    )

    rc = winapi._cli_main(["--set", "0x602", "1000x700"])
    assert rc == 0
    out = capsys.readouterr().out
    assert "[SET]" in out
    assert "delta=(dx=0, dy=0, dw=0, dh=0)" in out
    assert winapi.get_window_info(0x602).rect == Rect(100, 100, 1000, 700)


# ---------------------------------------------------------------------------
# 6. 冷导入耗时与零重型依赖检查
# ---------------------------------------------------------------------------


def test_cold_import_time_and_no_heavy_dependencies() -> None:
    """独立子进程验证 import wm.winapi 的耗时中位数 < 50 ms 且未导入重型依赖。"""
    probe_code = (
        "import sys, time\n"
        "t0 = time.perf_counter()\n"
        "import wm.winapi\n"
        "elapsed_ms = (time.perf_counter() - t0) * 1000.0\n"
        "forbidden = ('PySide6', 'numpy', 'cv2', 'uiautomation', "
        "'windows_capture', 'win32gui', 'openai')\n"
        "loaded = [m for m in forbidden if m in sys.modules]\n"
        "print(f'{elapsed_ms:.3f}|{','.join(loaded)}')\n"
    )
    measurements: list[float] = []
    # 共享 runner 的一次调度或磁盘抖动不能代表模块性能；每次仍是独立冷导入。
    for _ in range(5):
        proc = subprocess.run(
            [sys.executable, "-c", probe_code],
            capture_output=True,
            text=True,
            check=True,
        )
        elapsed_str, loaded_str = proc.stdout.strip().split("|", maxsplit=1)
        assert loaded_str == "", f"不应导入重型依赖: {loaded_str}"
        measurements.append(float(elapsed_str))
    elapsed_ms = median(measurements)
    assert elapsed_ms < 50.0, f"wm.winapi 冷导入耗时 {measurements} ms，中位数 {elapsed_ms:.2f} ms"
