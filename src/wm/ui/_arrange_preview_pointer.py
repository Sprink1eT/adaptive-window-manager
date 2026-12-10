"""排布预览浮层的鼠标交互：悬停换指针、拖动移动 / 缩放、点击设主角（规格 4、5）。

做成混入类是为了让浮层主文件保持在可读长度；它只依赖下面声明的几个属性和方法，
全部由 ``ArrangePreviewOverlay`` 提供。
"""

from __future__ import annotations

from collections.abc import Mapping

from PySide6.QtCore import QPointF, QRectF, Qt, SignalInstance
from PySide6.QtGui import QMouseEvent, QPainter
from PySide6.QtWidgets import QWidget

from wm.types import ArrangePlan, ArrangeWindowInput, Rect, WindowRole
from wm.ui._arrange_preview_card import _PreviewArt, size_readout
from wm.ui._arrange_preview_common import GhostBox
from wm.ui._arrange_preview_drag import (
    CLICK_SLOP,
    MOVE,
    DragSession,
    Grab,
    hit_grab,
    start_drag,
)
from wm.ui.geometry import ScreenGeom, find_screen
from wm.ui.theme import Theme
from wm.ui.tokens import SPACE

# 抓取部位 → 鼠标指针形状
_CURSORS: dict[str, Qt.CursorShape] = {
    MOVE: Qt.CursorShape.SizeAllCursor,
    "left": Qt.CursorShape.SizeHorCursor,
    "right": Qt.CursorShape.SizeHorCursor,
    "top": Qt.CursorShape.SizeVerCursor,
    "bottom": Qt.CursorShape.SizeVerCursor,
    "top-left": Qt.CursorShape.SizeFDiagCursor,
    "bottom-right": Qt.CursorShape.SizeFDiagCursor,
    "top-right": Qt.CursorShape.SizeBDiagCursor,
    "bottom-left": Qt.CursorShape.SizeBDiagCursor,
}


class PointerMixin(QWidget):
    """鼠标拖动：按下记起点，移动时只改 ``_shown`` 做实时反馈，松手才 ``edit_rects`` 提交。"""

    # 由 ArrangePreviewOverlay 提供
    role_change_requested: SignalInstance
    _plan: ArrangePlan | None
    _closing: bool
    _boxes: tuple[GhostBox, ...]
    _shown: dict[int, QRectF]
    _selected: int | None
    _windows: dict[int, ArrangeWindowInput]
    _screens: list[ScreenGeom]
    _work_area: Rect
    _art: _PreviewArt
    _theme: Theme

    def _map(self, rect: Rect) -> QRectF:
        raise NotImplementedError

    def _sync_hud(self) -> None:
        raise NotImplementedError

    def edit_rects(self, edited: Mapping[int, Rect]) -> None:
        raise NotImplementedError

    def _init_pointer(self) -> None:
        self.setMouseTracking(True)  # 悬停时按部位换指针形状
        self._drag: DragSession | None = None
        self._drag_hwnd: int | None = None
        self._drag_rect: Rect | None = None  # 拖动中的当前矩形（物理像素），松手才提交
        self._press_pos = QPointF()
        self._dragging = False  # 已越过点击容差，进入真正的拖动
        self._last_press_pos: QPointF | None = None  # 上一次按下的位置：连点同一处时循环选叠放卡片

    def _paint_drag_readout(self, painter: QPainter) -> None:
        """拖动中：在被拖卡片底部显示实时尺寸与占工作区比例。"""
        if not self._dragging or self._drag_hwnd is None or self._drag_rect is None:
            return
        shown = self._shown.get(self._drag_hwnd)
        if shown is None:
            return
        rect = self._drag_rect
        text = size_readout(rect.width, rect.height, self._work_area.width, self._work_area.height)
        self._art.paint_readout(painter, shown, text, self._theme)

    # -- 鼠标：拖动移动 / 缩放（规格 4、5）----------------------------------

    def _dpr(self) -> float:
        """工作区所在屏幕的缩放比例：把逻辑像素位移换成物理像素位移。"""
        cx = self._work_area.x + self._work_area.width // 2
        cy = self._work_area.y + self._work_area.height // 2
        screen = find_screen(cx, cy, self._screens)
        return screen.dpr if screen is not None and screen.dpr > 0 else 1.0

    def _card_at(self, pos: QPointF, *, cycle: bool = False) -> tuple[GhostBox, QRectF] | None:
        """点中的卡片。叠放时默认优先已选中的那张（拖动不会突然换人）。

        ``cycle=True``（鼠标按下）且在**同一位置**再次按下时，按 z 序（上 → 下）轮到下一张：
        否则两张矩形完全相同的卡片，下面那张永远选不到。
        """
        hits = [
            (box, rect)
            for box in self._boxes
            if (rect := self._shown.get(box.hwnd)) is not None and rect.contains(pos)
        ]
        if not hits:
            return None
        stack = hits[::-1]  # 后画的在上面：栈顶在前
        current = next((i for i, hit in enumerate(stack) if hit[0].hwnd == self._selected), None)
        if current is None:
            return stack[0]
        if cycle and len(stack) > 1 and self._same_spot(pos):
            return stack[(current + 1) % len(stack)]
        return stack[current]

    def _same_spot(self, pos: QPointF) -> bool:
        last = self._last_press_pos
        return (
            last is not None and max(abs(pos.x() - last.x()), abs(pos.y() - last.y())) <= CLICK_SLOP
        )

    def _grab_at(
        self, pos: QPointF, *, cycle: bool = False
    ) -> tuple[GhostBox, QRectF, Grab] | None:
        hit = self._card_at(pos, cycle=cycle)
        if hit is None:
            return None
        grab = hit_grab(hit[1], pos)
        return (hit[0], hit[1], grab) if grab is not None else None

    def mousePressEvent(self, event: QMouseEvent) -> None:  # noqa: N802 - Qt 命名
        if self._plan is None or self._closing or event.button() != Qt.MouseButton.LeftButton:
            return
        grabbed = self._grab_at(event.position(), cycle=True)
        self._last_press_pos = event.position() if grabbed is not None else None
        if grabbed is None:
            return
        box, _rect, grab = grabbed
        if box.hwnd != self._selected:
            self._selected = box.hwnd
            self._sync_hud()
            self.update()  # 焦点环换了卡片；没换选中项时按下不需要重绘整屏
        window = self._windows.get(box.hwnd)
        others = [b.target for b in self._boxes if b.hwnd != box.hwnd]
        self._drag = start_drag(
            grab,
            box.target,
            others,
            self._work_area,
            window.window.min_size if window is not None else None,
        )
        self._drag_hwnd = box.hwnd
        self._drag_rect = box.target
        self._press_pos = event.position()
        self._dragging = False
        event.accept()

    def mouseMoveEvent(self, event: QMouseEvent) -> None:  # noqa: N802 - Qt 命名
        pos = event.position()
        if self._drag is None or self._drag_hwnd is None:
            grabbed = self._grab_at(pos) if self._plan is not None and not self._closing else None
            self.setCursor(_CURSORS[grabbed[2]] if grabbed else Qt.CursorShape.ArrowCursor)
            return
        delta = pos - self._press_pos
        if not self._dragging and max(abs(delta.x()), abs(delta.y())) <= CLICK_SLOP:
            return
        self._dragging = True
        dpr = self._dpr()
        # Alt 临时关闭吸附：鼠标事件自带当时的修饰键，不用另外监听键盘
        snap = not (event.modifiers() & Qt.KeyboardModifier.AltModifier)
        rect = self._drag.rect_at(round(delta.x() * dpr), round(delta.y() * dpr), snap=snap)
        self._drag_rect = rect
        old = self._shown.get(self._drag_hwnd)
        new = self._map(rect)
        self._shown[self._drag_hwnd] = new
        # 只重绘受影响的区域（旧位置 ∪ 新位置 + 读数胶囊 / 焦点环的余量），保证帧间隔
        region = new if old is None else old.united(new)
        margin = SPACE["xl"]
        self.update(region.adjusted(-margin, -margin, margin, margin).toAlignedRect())
        event.accept()

    def mouseReleaseEvent(self, event: QMouseEvent) -> None:  # noqa: N802 - Qt 命名
        if self._drag is None or self._drag_hwnd is None:
            return
        hwnd, rect, moved = self._drag_hwnd, self._drag_rect, self._dragging
        self._cancel_drag()
        if moved and rect is not None:
            # 松手直接落在吸附后的位置，走与键盘微调同一个“用户修改”通道（计入偏好学习）
            self.edit_rects({hwnd: rect})
        elif event.button() == Qt.MouseButton.LeftButton:
            self.role_change_requested.emit(hwnd, WindowRole.PRIMARY)  # 点一下卡片 = 设为主角
        self.update()
        event.accept()

    def _cancel_drag(self) -> None:
        self._drag = None
        self._drag_hwnd = None
        self._drag_rect = None
        self._dragging = False
