"""通知卡片的位置计算（纯函数，不依赖 Qt 窗口，便于单测）。

为什么单独成文件：``notify.layout_bubble`` 只算“第 i 条”的矩形且要求统一尺寸；
这里负责把“屏幕 / 工作区 / 边缘条停靠 / 卡片高度”整理成它需要的参数，
并保证边缘条气泡与右下角卡片栈都整体落在工作区（已扣任务栏，上下左右皆可）之内。
"""

from __future__ import annotations

from collections.abc import Sequence

from wm.types import Rect
from wm.ui.edge_capsule_logic import DockState
from wm.ui.notify import _EDGE_MARGIN, _STACK_GAP, MAX_VISIBLE, Size, layout_bubble

MAX_BODY_LINES = 3  # 正文最多显示行数，超出以省略号截断
MAX_TITLE_LINES = 2


def max_card_height(work: Rect) -> int:
    """单张卡片的最大高度：保证 ``MAX_VISIBLE`` 张叠起来仍放得进工作区。"""
    # 卡片栈底边还要留 ``_EDGE_MARGIN``（layout_bubble 的屏幕边距），否则最上面一张会被夹紧而叠上去
    room = work.height - _EDGE_MARGIN - (MAX_VISIBLE - 1) * _STACK_GAP
    return max(1, room // MAX_VISIBLE)


def _shift_into(rects: list[Rect], work: Rect) -> list[Rect]:
    """把整组卡片作为整体平移进工作区；组内相对位置不变，所以不会产生新的重叠。"""
    if not rects:
        return rects
    left = min(r.x for r in rects)
    top = min(r.y for r in rects)
    right = max(r.x + r.width for r in rects)
    bottom = max(r.y + r.height for r in rects)
    dx = max(work.x - left, 0) + min(work.x + work.width - right, 0)
    dy = max(work.y - top, 0) + min(work.y + work.height - bottom, 0)
    return [Rect(r.x + dx, r.y + dy, r.width, r.height) for r in rects]


def card_rects(
    count: int,
    card_width: int,
    card_height: int,
    screen: Rect,
    work: Rect,
    dock: DockState | None,
) -> list[Rect]:
    """按出现顺序返回 ``count`` 张卡片本体的矩形（统一高度，整体落在 ``work`` 内）。

    边缘条的纵向比例是相对**整块屏幕**定义的，所以气泡先按完整屏幕几何计算，
    再整体平移进工作区；卡片栈本来就以工作区为基准。
    """
    size = Size(min(card_width, work.width), min(card_height, max_card_height(work)))
    area = work if dock is None else screen
    rects = [layout_bubble(dock, area, size, i) for i in range(count)]
    return _shift_into(rects, work)


def uniform_height(heights: Sequence[int]) -> int:
    """所有卡片共用的高度：取最高者；没有卡片时为 0。"""
    return max(heights, default=0)
