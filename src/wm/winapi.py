"""Windows 窗口与显示器底层接口定义。

封装 DPI 感知、顶层窗口枚举、可见边框读写、显示器信息查询以及撤销安全网。
所有坐标与尺寸均使用物理像素，并以 DWM 可见边框为准。具体实现位于任务 01。
"""

from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from wm.types import MonitorInfo, Rect, WindowInfo


def enable_dpi_awareness() -> None:
    """启用每显示器 DPI 感知 v2（Per-Monitor Aware V2）。

    必须在程序启动最早期、创建任何窗口或调用 Qt 之前调用，确保后续所有
    Win32 API 返回与接收的坐标均为真实物理像素而非系统虚拟化坐标。

    Returns:
        None。
    """
    raise NotImplementedError


def get_foreground_window() -> WindowInfo | None:
    """获取当前前台活动窗口的信息快照。

    Returns:
        当前前台窗口对应的 ``WindowInfo``；若无有效前台窗口（如桌面、任务栏或
        权限不足无法读取的特殊窗口）则返回 ``None``。
    """
    raise NotImplementedError


def get_window_info(hwnd: int) -> WindowInfo:
    """按窗口句柄查询单个窗口的完整信息快照。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        包含进程名、类名、标题、可见边框矩形（物理像素）、所在显示器及最小尺寸的
        ``WindowInfo``。
    """
    raise NotImplementedError


def list_visible_windows() -> list[WindowInfo]:
    """枚举当前桌面上所有可见的常规顶层窗口。

    应过滤掉不可见窗口、工具窗口、零尺寸窗口及被 DWM 隐藏的 UWP 后台窗口（cloaked）。

    Returns:
        可见顶层窗口的 ``WindowInfo`` 列表。
    """
    raise NotImplementedError


def set_window_rect(hwnd: int, rect: Rect) -> None:
    """将目标窗口调整到指定的可见边框位置与尺寸。

    实现需先计算窗口外框与 ``DWMWA_EXTENDED_FRAME_BOUNDS`` 的隐形阴影边差值并补偿，
    再调用 Win32 移动/缩放接口，保证最终肉眼可见边框与 ``rect`` 一致。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。
        rect: 目标可见边框矩形，单位：物理像素。

    Returns:
        None。
    """
    raise NotImplementedError


def get_monitor_for_window(hwnd: int) -> MonitorInfo:
    """查询指定窗口当前所在（或重叠面积最大）的显示器信息。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        对应显示器的 ``MonitorInfo``，其中工作区与分辨率均为物理像素，DPI 以 96=100% 计。
    """
    raise NotImplementedError


class UndoStack:
    """窗口位置与尺寸操作的内存撤销栈。

    作为撤销安全网，任何移动、缩放或自动探测开始前都应将受影响窗口的原始矩形
    与窗口显示状态（``showCmd``，如正常/最大化）压栈，以便一键还原或在异常时回滚。
    """

    def push(self, windows: list[WindowInfo]) -> None:
        """将一批受影响窗口的当前状态压入撤销栈。

        Args:
            windows: 即将被修改的窗口快照列表（含句柄与原始可见边框，单位：物理像素）。

        Returns:
            None。
        """
        raise NotImplementedError

    def pop_and_restore(self) -> bool:
        """弹出栈顶记录并依次恢复对应窗口的原始位置、尺寸与显示状态。

        Returns:
            若成功执行恢复返回 ``True``；若撤销栈为空则返回 ``False``。
        """
        raise NotImplementedError
