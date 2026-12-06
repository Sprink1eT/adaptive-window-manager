"""由视频画面比例算目标窗口矩形（纯函数）。

窗口 = 视频画面 + 固定外壳（标题栏、浏览器工具栏、边框）。适配后黑边消失，所以
目标窗口 = 新画面 + 同样的外壳。默认保持窗口宽度不变、只改高度。
"""

from __future__ import annotations

from enum import Enum
from typing import Final

from wm.types import Rect

# 适配前后窗口面积相差不到这个比例就当作“已经合适”，不动窗口
NOOP_TOLERANCE: Final[float] = 0.03
_MIN_VIDEO_SIDE: Final[int] = 240


class FitMode(Enum):
    """怎么确定新画面大小。"""

    KEEP_WIDTH = "keep_width"  # 宽度不变，改高度（默认）
    KEEP_HEIGHT = "keep_height"  # 高度不变，改宽度
    KEEP_AREA = "keep_area"  # 画面面积不变


def plan_window_rect(
    window: Rect,
    region: Rect,
    video: Rect,
    target_ratio: float,
    work_area: Rect,
    mode: FitMode = FitMode.KEEP_WIDTH,
) -> Rect | None:
    """算出让黑边消失的窗口矩形。

    Args:
        window: 当前窗口可见矩形（屏幕坐标）。
        region: 检测区域（帧坐标，帧与窗口 1:1），用来推出外壳尺寸。
        video: 当前画面矩形（帧坐标）。
        target_ratio: 目标画面宽高比（通常是吸附后的比例）。
        work_area: 显示器工作区（屏幕坐标）。
        mode: 新画面大小的确定方式。

    Returns:
        目标窗口矩形；与当前几乎一样（面积变化 <3%）或放不下最小尺寸时返回 ``None``。
    """
    if target_ratio <= 0 or video.width <= 0 or video.height <= 0:
        return None
    shell_w = window.width - region.width
    # 外壳 = 窗口减去检测区域（顶部工具栏等静态外壳已被排除在 region 之外）
    shell_h = window.height - region.height
    cur_w, cur_h = region.width, region.height  # 画面所在的整个区域

    if mode is FitMode.KEEP_WIDTH:
        new_w = cur_w
        new_h = round(new_w / target_ratio)
    elif mode is FitMode.KEEP_HEIGHT:
        new_h = cur_h
        new_w = round(new_h * target_ratio)
    else:
        area = video.width * video.height
        new_h = round((area / target_ratio) ** 0.5)
        new_w = round(new_h * target_ratio)

    # 超出工作区时等比缩小画面
    max_w = work_area.width - shell_w
    max_h = work_area.height - shell_h
    if max_w < _MIN_VIDEO_SIDE or max_h < _MIN_VIDEO_SIDE:
        return None
    scale = min(1.0, max_w / new_w, max_h / new_h)
    new_w, new_h = round(new_w * scale), round(new_h * scale)
    if new_w < _MIN_VIDEO_SIDE or new_h < _MIN_VIDEO_SIDE:
        return None

    out_w, out_h = new_w + shell_w, new_h + shell_h
    # 位置：保持左上角，越界就平移回工作区
    x = min(max(window.x, work_area.x), work_area.x + work_area.width - out_w)
    y = min(max(window.y, work_area.y), work_area.y + work_area.height - out_h)
    result = Rect(x, y, out_w, out_h)

    change = abs(out_w * out_h - window.width * window.height) / (window.width * window.height)
    if change < NOOP_TOLERANCE and abs(out_w - window.width) < 8 and abs(out_h - window.height) < 8:
        return None
    return result
