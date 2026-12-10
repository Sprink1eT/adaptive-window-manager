"""Windows 窗口与显示器底层接口实现。

基于标准库 ``ctypes`` 封装 Win32 / DWM / SHCore API，提供 DPI 感知启用、
顶层可见窗口枚举、DWM 可见边框读写与隐形阴影边补偿、显示器信息查询、
撤销安全网以及命令行自测工具。

所有坐标与尺寸均使用物理像素，并以 DWM 可见边框为准。
本模块不依赖 UIA、截图库、PySide6 或 numpy，以保证冷导入轻量快速。
"""

from __future__ import annotations

import ctypes
import sys
from ctypes import wintypes
from typing import TYPE_CHECKING

from wm._winapi_elevation import is_process_elevated as is_process_elevated
from wm._winapi_elevation import is_window_elevated as is_window_elevated
from wm._winapi_native import (
    _DEFAULT_DPI as _DEFAULT_DPI,
)
from wm._winapi_native import (
    _DEFAULT_UNDO_MAX_STEPS as _DEFAULT_UNDO_MAX_STEPS,
)
from wm._winapi_native import (
    _DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    _E_ACCESSDENIED_U32,
    _ERROR_ACCESS_DENIED,
    _PROCESS_PER_MONITOR_DPI_AWARE,
    _S_OK,
    _SW_RESTORE,
    _SW_SHOWNORMAL,
    _SWP_NOACTIVATE,
    _SWP_NOZORDER,
    _WINDOWPLACEMENT,
    WindowAccessDenied,
    _PlacementData,
    _Win32Libs,
)
from wm._winapi_native import (
    _DWMWA_CLOAKED as _DWMWA_CLOAKED,
)
from wm._winapi_native import (
    _DWMWA_EXTENDED_FRAME_BOUNDS as _DWMWA_EXTENDED_FRAME_BOUNDS,
)
from wm._winapi_native import (
    _ERROR_INSUFFICIENT_BUFFER as _ERROR_INSUFFICIENT_BUFFER,
)
from wm._winapi_native import (
    _GWL_EXSTYLE as _GWL_EXSTYLE,
)
from wm._winapi_native import (
    _MDT_EFFECTIVE_DPI as _MDT_EFFECTIVE_DPI,
)
from wm._winapi_native import (
    _MONITOR_DEFAULTTONEAREST as _MONITOR_DEFAULTTONEAREST,
)
from wm._winapi_native import (
    _MONITORINFO as _MONITORINFO,
)
from wm._winapi_native import (
    _PROCESS_QUERY_LIMITED_INFORMATION as _PROCESS_QUERY_LIMITED_INFORMATION,
)
from wm._winapi_native import (
    _SHELL_WINDOW_CLASSES as _SHELL_WINDOW_CLASSES,
)
from wm._winapi_native import (
    _SW_SHOWMAXIMIZED as _SW_SHOWMAXIMIZED,
)
from wm._winapi_native import (
    _SW_SHOWMINIMIZED as _SW_SHOWMINIMIZED,
)
from wm._winapi_native import (
    _WNDENUMPROC as _WNDENUMPROC,
)
from wm._winapi_native import (
    _WS_EX_NOACTIVATE as _WS_EX_NOACTIVATE,
)
from wm._winapi_native import (
    _WS_EX_TOOLWINDOW as _WS_EX_TOOLWINDOW,
)
from wm._winapi_native import (
    _WS_EX_TOPMOST as _WS_EX_TOPMOST,
)
from wm._winapi_query import (
    _clamp_rect_to_bounds,
    _get_invisible_margins,
    _get_visible_rect,
    _is_rect_within,
    get_monitor_for_window,
    get_window_info,
    list_visible_windows,
)
from wm._winapi_query import (
    _get_class_name as _get_class_name,
)
from wm._winapi_query import (
    _get_extended_frame_bounds as _get_extended_frame_bounds,
)
from wm._winapi_query import (
    _get_outer_rect_raw as _get_outer_rect_raw,
)
from wm._winapi_query import (
    _get_process_name as _get_process_name,
)
from wm._winapi_query import (
    _get_window_pid as _get_window_pid,
)
from wm._winapi_query import (
    _get_window_title as _get_window_title,
)
from wm._winapi_query import (
    _is_cloaked as _is_cloaked,
)
from wm._winapi_query import (
    _rect_from_win32 as _rect_from_win32,
)
from wm._winapi_query import (
    get_foreground_window as get_foreground_window,
)
from wm._winapi_query import (
    get_window_normal_rect as get_window_normal_rect,
)
from wm._winapi_query import (
    is_window_maximized as is_window_maximized,
)
from wm._winapi_query import (
    is_window_minimized as is_window_minimized,
)
from wm._winapi_query import (
    is_window_noactivate as is_window_noactivate,
)
from wm._winapi_query import (
    is_window_topmost as is_window_topmost,
)
from wm._winapi_undo import UndoStack as UndoStack
from wm._winapi_undo import _WindowSnapshot as _WindowSnapshot

# 公共名：排布按 pid 缓存提权判定时使用
get_window_pid = _get_window_pid

if TYPE_CHECKING:
    from wm.types import Rect


_LIBS: _Win32Libs | None = None


def _get_libs() -> _Win32Libs:
    """获取延迟初始化的 Win32 动态库集合。"""
    global _LIBS
    if _LIBS is None:
        _LIBS = _Win32Libs()
    return _LIBS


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
    from wm.winapi import _cli_main as run_cli

    raise SystemExit(run_cli(sys.argv[1:]))
