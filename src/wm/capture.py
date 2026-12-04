"""单窗口截图接口定义。

优先基于 Windows Graphics Capture（``windows-capture``）抓取指定窗口的可见区域图像，
必要时回退至 Win32 ``PrintWindow``。具体实现位于任务 10。
"""

from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from typing import Any

    import numpy as np


def capture_window(hwnd: int) -> np.ndarray[Any, Any]:
    """抓取单个窗口当前可见边框区域内的画面图像。

    为避免把 DWM 隐形阴影计入视觉留白分析，返回图像应裁剪至 ``DWMWA_EXTENDED_FRAME_BOUNDS``
    对应的可见边框范围，且不向仓库目录写入任何临时文件。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。

    Returns:
        形状为 ``(height, width, 3)``、通道顺序为 BGR、像素类型为 ``uint8`` 的 NumPy 数组，
        宽高单位为物理像素。
    """
    raise NotImplementedError
