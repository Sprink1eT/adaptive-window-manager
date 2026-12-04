"""共享数据结构定义。

所有模块（winapi、store、hotkey、capture、uia、scorer、prober 等）
都只从本模块导入共享类型，避免模块间循环依赖并保持契约统一。
"""

from __future__ import annotations

from dataclasses import dataclass
from enum import Enum


@dataclass(frozen=True)
class Rect:
    """窗口或显示区域的矩形坐标（物理像素，基于可见边框）。

    Windows 10/11 窗口带有 DWM 隐形阴影边框，统一使用可见边框坐标
    （通过 DWMWA_EXTENDED_FRAME_BOUNDS 获取）可避免贴边对齐时出现缝隙。

    Attributes:
        x: 左上角横坐标，单位：物理像素。
        y: 左上角纵坐标，单位：物理像素。
        width: 矩形宽度，单位：物理像素。
        height: 矩形高度，单位：物理像素。
    """

    x: int
    y: int
    width: int
    height: int


@dataclass(frozen=True)
class MonitorInfo:
    """显示器信息（物理像素坐标系）。

    Attributes:
        handle: Windows 显示器句柄（HMONITOR 的整数值）。
        work_area: 去除任务栏等系统保留区后的可用工作区，单位：物理像素。
        dpi: 当前显示器 DPI 数值（96 表示 100% 缩放，120 表示 125%，144 表示 150%）。
        resolution: 显示器完整物理分辨率 ``(width, height)``，单位：物理像素。
    """

    handle: int
    work_area: Rect
    dpi: int
    resolution: tuple[int, int]


@dataclass(frozen=True)
class WindowInfo:
    """单个顶层窗口的只读快照信息。

    设计为不可变（frozen），便于直接作为历史快照压入撤销栈或跨线程安全传递。

    Attributes:
        hwnd: 窗口句柄（HWND 的整数值）。
        process_name: 所属进程可执行文件名（例如 ``"msedge.exe"``）。
        class_name: Win32 窗口类名（通过 ``GetClassName`` 获取）。
        title: 窗口标题文本。
        rect: 窗口当前可见边框矩形，单位：物理像素。
        monitor: 窗口当前所在显示器的信息。
        min_size: 应用声明的最小允许尺寸 ``(min_width, min_height)``，单位：物理像素；
            无法获取或未限制时为 ``None``。
    """

    hwnd: int
    process_name: str
    class_name: str
    title: str
    rect: Rect
    monitor: MonitorInfo
    min_size: tuple[int, int] | None


class ProfileSource(Enum):
    """尺寸配置（Profile）的来源。

    手动偏好（MANUAL）在读取缓存时始终优先于自动探测结果（AUTO）。
    """

    AUTO = "auto"
    MANUAL = "manual"


class Anchor(Enum):
    """调整窗口尺寸时的定位锚点策略。"""

    KEEP = "keep"  # 保持窗口左上角原位不动
    CENTER = "center"  # 调整后在当前显示器工作区内居中
    LEFT = "left"  # 调整后贴靠当前显示器工作区左侧


@dataclass(frozen=True)
class ProfileKey:
    """窗口尺寸配置的唯一缓存键。

    同时包含分辨率与 DPI，确保切换缩放比例或外接不同显示器后不会误套错误尺寸。

    Attributes:
        process_name: 进程名（例如 ``"msedge.exe"``）。
        class_name: Win32 窗口类名。
        title_rule: 可选的标题匹配规则（例如浏览器按站点域名区分）；
            ``None`` 表示不按标题细分。
        resolution: 所在显示器物理分辨率 ``(width, height)``，单位：物理像素。
        dpi: 所在显示器 DPI 数值（96 表示 100% 缩放）。
    """

    process_name: str
    class_name: str
    title_rule: str | None
    resolution: tuple[int, int]
    dpi: int


@dataclass
class Profile:
    """已保存的窗口尺寸配置记录。

    Attributes:
        key: 对应的缓存键，标识适用的应用与显示环境。
        width: 目标可见边框宽度，单位：物理像素。
        height: 目标可见边框高度，单位：物理像素。
        anchor: 应用该尺寸时的窗口位置锚点策略。
        source: 配置来源（自动探测或手动保存）。
        score: 自动探测的综合评分（越大越优）；手动保存时通常为 ``None``。
        updated_at: 最后更新时间，Unix 时间戳，单位：秒。
    """

    key: ProfileKey
    width: int
    height: int
    anchor: Anchor
    source: ProfileSource
    score: float | None
    updated_at: float
