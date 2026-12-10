"""排布预览卡片的无障碍节点（规格 7）。

卡片是浮层自己画出来的，读屏器 / UIA 看不到。办法是给每张卡配一个**不画任何东西**的子控件：
几何和卡片重合、鼠标穿透、不接受焦点，只负责带上 ``accessibleName``（应用名 + “目标位置”）和
描述（角色与目标尺寸）。Qt 会把这些子控件自动暴露成 UIA 节点，所以不用自己实现
``QAccessibleInterface``。
"""

from __future__ import annotations

from collections.abc import Callable, Sequence

from PySide6.QtCore import QRectF, Qt
from PySide6.QtWidgets import QWidget

from wm.ui._arrange_preview_common import ROLE_LABELS, GhostBox

NAME_FORMAT = "{name} 目标位置"
DESCRIPTION_FORMAT = "{role}，{width}×{height}"


class _CardNode(QWidget):
    """一张卡片的无障碍节点（无绘制、鼠标穿透、不抢焦点）。"""

    def __init__(self, parent: QWidget) -> None:
        super().__init__(parent)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)


class CardAccessors:
    """按当前卡片列表增删、定位、命名节点。"""

    def __init__(self, parent: QWidget) -> None:
        self._parent = parent
        self._nodes: dict[int, _CardNode] = {}

    def node(self, hwnd: int) -> QWidget | None:
        return self._nodes.get(hwnd)

    def sync(self, boxes: Sequence[GhostBox], rect_of: Callable[[GhostBox], QRectF]) -> None:
        for hwnd in [h for h in self._nodes if h not in {b.hwnd for b in boxes}]:
            self._nodes.pop(hwnd).deleteLater()
        for box in boxes:
            node = self._nodes.get(box.hwnd)
            if node is None:
                node = self._nodes[box.hwnd] = _CardNode(self._parent)
            node.setGeometry(rect_of(box).toAlignedRect())
            node.setAccessibleName(NAME_FORMAT.format(name=box.app_name))
            node.setAccessibleDescription(
                DESCRIPTION_FORMAT.format(
                    role=ROLE_LABELS.get(box.role, box.role.value),
                    width=box.target.width,
                    height=box.target.height,
                )
            )
            node.show()

    def clear(self) -> None:
        for node in self._nodes.values():
            node.deleteLater()
        self._nodes.clear()
