"""排布预览里的鼠标拖动：命中判断 + 拖动会话（物理像素，纯逻辑、不碰 Qt 控件）。

几何计算全部复用 55a 的 ``snap_rect`` / ``resize_rect``，这里只负责把“鼠标位移”翻译成
“新矩形”：

* 移动：整体平移 → 夹进工作区 → 吸附（保持大小）。
* 缩放：先算被拖动的边吸附到哪里（边 / 网格线），把吸附量并进位移，再交给 ``resize_rect``
  去处理最小尺寸和工作区夹紧——这样吸附不会绕过最小尺寸。
* 按住 Alt：关闭吸附（``snap=False``）。
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Literal, cast

from PySide6.QtCore import QPointF, QRectF

from wm.types import Rect
from wm.ui._arrange_preview_common import SNAP_GRID_COLUMNS, SNAP_THRESHOLD_PX
from wm.ui.arrange_preview_geom import Handle, resize_rect, snap_rect
from wm.ui.geometry import FINE_TUNE_MIN_SIZE_PX
from wm.ui.tokens import SPACE

MOVE: Literal["move"] = "move"
EDGE_BAND = SPACE["lg"]  # 边缘热区宽度（逻辑像素）
CLICK_SLOP = SPACE["xs"]  # 位移不超过它的按下—松开视为点击，不是拖动
Grab = Handle | Literal["move"]


def hit_grab(rect: QRectF, pos: QPointF) -> Grab | None:
    """鼠标在卡片的哪个部位：边 / 角 → 缩放手柄，内部 → 移动，卡片外 → ``None``。

    热区宽度取 ``EDGE_BAND`` 与短边 1/3 的较小者，小卡片也留得出中间的“移动”区。
    """
    if not rect.contains(pos):
        return None
    band = min(float(EDGE_BAND), min(rect.width(), rect.height()) / 3)
    left = pos.x() - rect.left() < band
    right = rect.right() - pos.x() < band
    top = pos.y() - rect.top() < band
    bottom = rect.bottom() - pos.y() < band
    vertical = "top" if top else "bottom" if bottom else ""
    horizontal = "left" if left else "right" if right else ""
    name = "-".join(part for part in (vertical, horizontal) if part)
    return cast(Grab, name or MOVE)


def snap_grid(bounds: Rect) -> int:
    """网格吸附间距：工作区宽度 ``SNAP_GRID_COLUMNS`` 等分（至少 1 px）。"""
    return max(1, bounds.width // SNAP_GRID_COLUMNS)


def default_min_size(min_size: tuple[int, int] | None) -> tuple[int, int]:
    """窗口声明的最小尺寸与微调下限取较大者，缩放时不会缩到没法用。"""
    mw, mh = min_size or (0, 0)
    return (max(mw, FINE_TUNE_MIN_SIZE_PX), max(mh, FINE_TUNE_MIN_SIZE_PX))


@dataclass(frozen=True)
class DragSession:
    """一次拖动：记住起点矩形，每次鼠标移动传入“相对按下点的物理位移”，返回当前矩形。"""

    grab: Grab
    start: Rect
    others: tuple[Rect, ...]
    bounds: Rect
    min_size: tuple[int, int]

    def rect_at(self, dx: int, dy: int, *, snap: bool = True) -> Rect:
        """位移 ``(dx, dy)`` 后的矩形（已吸附、已夹进工作区）。"""
        if self.grab == MOVE:
            return self._moved(dx, dy, snap)
        return self._resized(self.grab, dx, dy, snap)

    def _snap(self, rect: Rect, snap: bool) -> Rect:
        return snap_rect(
            rect,
            self.others,
            self.bounds,
            grid=snap_grid(self.bounds),
            threshold=SNAP_THRESHOLD_PX,
            disabled=not snap,
        )

    def _moved(self, dx: int, dy: int, snap: bool) -> Rect:
        b, s = self.bounds, self.start
        x = min(max(s.x + dx, b.x), b.x + b.width - s.width)
        y = min(max(s.y + dy, b.y), b.y + b.height - s.height)
        snapped = self._snap(Rect(x, y, s.width, s.height), snap)
        # 吸附后再夹一次：吸到的目标线可能让卡片探出工作区半个吸附量
        return Rect(
            min(max(snapped.x, b.x), b.x + b.width - s.width),
            min(max(snapped.y, b.y), b.y + b.height - s.height),
            s.width,
            s.height,
        )

    def _resized(self, handle: Handle, dx: int, dy: int, snap: bool) -> Rect:
        s = self.start
        if snap:
            # 只吸附被拖动的那条边：用零尺寸矩形代表这条边，复用 snap_rect 的目标线集合
            edge_x = s.x if "left" in handle else s.x + s.width
            edge_y = s.y if "top" in handle else s.y + s.height
            if "left" in handle or "right" in handle:
                dx += self._snap(Rect(edge_x + dx, edge_y, 0, 0), True).x - (edge_x + dx)
            if "top" in handle or "bottom" in handle:
                dy += self._snap(Rect(edge_x, edge_y + dy, 0, 0), True).y - (edge_y + dy)
        return resize_rect(s, handle, (dx, dy), self.min_size, bounds=self.bounds)


def start_drag(
    grab: Grab,
    start: Rect,
    others: Sequence[Rect],
    bounds: Rect,
    min_size: tuple[int, int] | None,
) -> DragSession:
    """创建拖动会话；``others`` 是其余卡片的当前矩形，用来吸附邻边。"""
    return DragSession(grab, start, tuple(others), bounds, default_min_size(min_size))


def nudge(rect: Rect, direction: str, step: int, bounds: Rect) -> Rect:
    """键盘微调：沿方向平移 ``step`` 物理像素，夹在工作区内。"""
    dx, dy = {"left": (-step, 0), "right": (step, 0), "up": (0, -step), "down": (0, step)}[
        direction
    ]
    return DragSession(MOVE, rect, (), bounds, (1, 1)).rect_at(dx, dy, snap=False)
