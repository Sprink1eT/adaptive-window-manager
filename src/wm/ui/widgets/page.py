"""页面骨架：可滚动、内容居中限宽、带页面标题的内容页。"""

from __future__ import annotations

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QFrame,
    QHBoxLayout,
    QLayout,
    QScrollArea,
    QVBoxLayout,
    QWidget,
)

from wm.ui.tokens import SIZE, SPACE
from wm.ui.widgets.base import text_label


class Page(QScrollArea):
    """导航栏右侧的一页内容。

    结构::

        ┌──────────────── 滚动区 ────────────────┐
        │   标题（28 px 半粗体）                 │
        │   副标题（次要色）                     │
        │   ┌ 内容列（最宽 960，居中）┐          │
        │   │ section(...) / add(...) │          │
        │   └─────────────────────────┘          │
        └────────────────────────────────────────┘

    用法：``page.add(widget)`` 追加内容；``page.section("快捷键")`` 追加一个小节标题。
    """

    def __init__(self, title: str, subtitle: str = "", parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setWidgetResizable(True)
        self.setFrameShape(QFrame.Shape.NoFrame)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.setObjectName("Page")

        inner = QWidget()
        inner.setObjectName("PageInner")
        self.setWidget(inner)
        outer = QHBoxLayout(inner)
        outer.setContentsMargins(
            SIZE["page_margin_x"], SPACE["xl"], SIZE["page_margin_x"], SPACE["xl"]
        )
        outer.addStretch(1)
        column = QWidget()
        column.setMaximumWidth(SIZE["page_max_width"])
        column.setSizePolicy(
            column.sizePolicy().horizontalPolicy(), column.sizePolicy().verticalPolicy()
        )
        outer.addWidget(column, 100)
        outer.addStretch(1)

        self._column = QVBoxLayout(column)
        self._column.setContentsMargins(0, 0, 0, 0)
        self._column.setSpacing(SPACE["xs"])

        self.title_label = text_label(title, "title")
        self._column.addWidget(self.title_label)
        self.subtitle_label = text_label(subtitle, "secondary", wrap=True)
        if not subtitle:
            self.subtitle_label.hide()
        self._column.addWidget(self.subtitle_label)
        self._column.addSpacing(SPACE["md"])
        self._tail_stretch = True
        self._column.addStretch(1)

    def add(self, item: QWidget | QLayout, stretch: int = 0) -> None:
        """在页面末尾（弹性空白之前）追加内容。"""
        index = self._column.count() - 1
        if isinstance(item, QWidget):
            self._column.insertWidget(index, item, stretch)
        else:
            self._column.insertLayout(index, item, stretch)

    def relayout(self) -> None:
        """内容里有自动换行的文字被改写后调用：重算各层的“宽度换高度”缓存和滚动范围。

        Qt 不会因为换行标签的文字变了就重算外层布局缓存，滚动区的范围会停在旧值，
        窄窗口下末尾的卡片会被底栏遮住一半，要手动改一次窗口大小才恢复。
        """
        inner = self.widget()
        if inner is None:
            return
        for child in [inner, *inner.findChildren(QWidget)]:
            child_layout = child.layout()
            if child_layout is not None:
                child_layout.invalidate()
            child.updateGeometry()

    def section(self, title: str) -> None:
        """追加小节标题（“快捷键”“选项”……），上方留出较大间距。"""
        index = self._column.count() - 1
        self._column.insertSpacing(index, SPACE["md"])
        self._column.insertWidget(index + 1, text_label(title, "section"))
        self._column.insertSpacing(index + 2, SPACE["xs"])

    def spacing(self, px: int) -> None:
        self._column.insertSpacing(self._column.count() - 1, px)

    def remove_tail_stretch(self) -> None:
        """让最后一个内容撑满剩余高度（表格页用）。"""
        if self._tail_stretch:
            item = self._column.takeAt(self._column.count() - 1)
            del item
            self._tail_stretch = False
