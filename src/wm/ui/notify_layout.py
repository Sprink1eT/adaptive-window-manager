"""通知卡片的位置计算（纯函数，不依赖 Qt 窗口，便于单测）。

为什么单独成文件：``notify.layout_bubble`` 只算“第 i 条”的矩形且要求统一尺寸；
这里负责把“屏幕 / 工作区 / 边缘条停靠 / 各卡片高度”整理成它需要的参数，
并保证边缘条气泡与右下角卡片栈都不压进任务栏。
"""

from __future__ import annotations

from collections.abc import Sequence

from wm.types import Rect
from wm.ui.edge_capsule_logic import DockState
from wm.ui.notify import Size, layout_bubble


def bubble_area(screen: Rect, work: Rect, dock: DockState | None) -> Rect:
    """气泡可用范围。

    卡片栈贴工作区右下角，直接用工作区（已扣任务栏）；
    边缘条的纵向比例是相对整块屏幕定义的，所以保留屏幕顶部与高度基准，
    只把底边收到工作区底边，效果等同边缘条自己的“避让底栏”。
    """
    if dock is None:
        return work
    bottom = min(screen.y + screen.height, work.y + work.height)
    return Rect(screen.x, screen.y, screen.width, max(1, bottom - screen.y))


def card_rects(
    count: int, card_width: int, card_height: int, area: Rect, dock: DockState | None
) -> list[Rect]:
    """按出现顺序返回 ``count`` 张卡片本体的矩形（统一用最高那张的高度，避免错位重叠）。"""
    size = Size(min(card_width, area.width), min(card_height, area.height))
    return [layout_bubble(dock, area, size, i) for i in range(count)]


def uniform_height(heights: Sequence[int]) -> int:
    """所有卡片共用的高度：取最高者；没有卡片时为 0。"""
    return max(heights, default=0)
