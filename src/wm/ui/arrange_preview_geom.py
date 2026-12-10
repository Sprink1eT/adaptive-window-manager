from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass, replace
from typing import Literal

from wm.types import LayoutCandidate, Rect

Point = tuple[int, int]
Size = tuple[int, int]
Handle = Literal[
    "left", "right", "top", "bottom", "top-left", "top-right", "bottom-left", "bottom-right"
]


@dataclass
class Layout:
    """保留原始候选，并由预览和编辑操作共享当前候选。"""

    original: LayoutCandidate
    candidate: LayoutCandidate

    @classmethod
    def from_candidate(cls, candidate: LayoutCandidate) -> Layout:
        return cls(candidate, candidate)


def _snap_axis(
    start: int, length: int, targets: Sequence[int], origin: int, grid: int, threshold: int
) -> int:
    candidates = [target - edge for target in targets for edge in (start, start + length)]
    for edge in (start, start + length):
        offset = edge - origin
        lower = offset // grid * grid + origin
        candidates.extend((lower - edge, lower + grid - edge))
    choices = [delta for delta in candidates if abs(delta) <= threshold]
    return start + min(choices, key=lambda delta: (abs(delta), delta)) if choices else start


def snap_rect(
    rect: Rect,
    others: Sequence[Rect],
    screen: Rect,
    *,
    grid: int,
    threshold: int = 12,
    disabled: bool = False,
) -> Rect:
    """以物理像素吸附两个轴，保持大小，网格以屏幕起点为原点。"""
    if disabled:
        return rect
    if grid <= 0 or threshold < 0:
        raise ValueError("grid 必须为正数，threshold 不能为负数")
    xs = [screen.x, screen.x + screen.width]
    ys = [screen.y, screen.y + screen.height]
    for other in others:
        xs.extend((other.x, other.x + other.width))
        ys.extend((other.y, other.y + other.height))
    return Rect(
        _snap_axis(rect.x, rect.width, xs, screen.x, grid, threshold),
        _snap_axis(rect.y, rect.height, ys, screen.y, grid, threshold),
        rect.width,
        rect.height,
    )


def resize_rect(
    rect: Rect, handle: Handle, delta: Point, min_size: Size, *, bounds: Rect | None = None
) -> Rect:
    """锚定未拖动的边；边界内无法满足拖动轴的最小尺寸时保持原矩形。"""
    handles = {
        "left",
        "right",
        "top",
        "bottom",
        "top-left",
        "top-right",
        "bottom-left",
        "bottom-right",
    }
    if handle not in handles or min_size[0] <= 0 or min_size[1] <= 0:
        raise ValueError("无效的拖拽手柄或最小尺寸")
    left, top, right, bottom = rect.x, rect.y, rect.x + rect.width, rect.y + rect.height
    if bounds is not None and (
        left < bounds.x
        or top < bounds.y
        or right > bounds.x + bounds.width
        or bottom > bounds.y + bounds.height
    ):
        raise ValueError("原矩形必须位于 bounds 内")
    if "left" in handle:
        left = min(left + delta[0], right - min_size[0])
        if bounds is not None:
            left = max(bounds.x, left)
    if "right" in handle:
        right = max(right + delta[0], left + min_size[0])
        if bounds is not None:
            right = min(bounds.x + bounds.width, right)
    if "top" in handle:
        top = min(top + delta[1], bottom - min_size[1])
        if bounds is not None:
            top = max(bounds.y, top)
    if "bottom" in handle:
        bottom = max(bottom + delta[1], top + min_size[1])
        if bounds is not None:
            bottom = min(bounds.y + bounds.height, bottom)
    if (("left" in handle or "right" in handle) and right - left < min_size[0]) or (
        ("top" in handle or "bottom" in handle) and bottom - top < min_size[1]
    ):
        return rect
    return Rect(left, top, right - left, bottom - top)


def commit_user_edit(layout: Layout, edited: Mapping[int, Rect]) -> None:
    """替换当前候选，保留原候选供确认时比较和学习。"""
    placements = layout.candidate.placements
    known = {p.hwnd for p in placements}
    if edited.keys() - known:
        raise ValueError("编辑包含不属于布局的窗口")
    updated = tuple(replace(p, rect=edited[p.hwnd]) if p.hwnd in edited else p for p in placements)
    if updated == layout.original.placements:
        layout.candidate = layout.original
    elif updated != placements:
        layout.candidate = replace(layout.candidate, placements=updated)
