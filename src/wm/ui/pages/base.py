"""页面基类：统一“页头（由壳层渲染）+ 可滚动内容区”的骨架。

壳层（``settings_window.SettingsWindow``）负责页头、侧边栏与底部动作条，
页面只提供标题、副标题、可选页级动作与可滚动内容区——这样四个页面的滚动行为、
内边距、卡片间距完全一致，页面代码里只剩“摆控件”。
"""

from __future__ import annotations

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QFrame, QScrollArea, QVBoxLayout, QWidget

from wm.ui.tokens import CARD_GAP, CONTENT_PAD_X, CONTENT_PAD_Y


class PageBase(QWidget):
    """所有页面的基类。"""

    def __init__(self, title: str, subtitle: str = "", parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._title = title
        self._subtitle = subtitle
        self._scroll = QScrollArea(self)
        self._scroll.setWidgetResizable(True)
        self._scroll.setFrameShape(QFrame.Shape.NoFrame)
        # 页面只在纵向滚动：横向溢出要靠弹性布局解决，而不是出现横向滚动条
        self._scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self._content = QWidget()
        self._content.setObjectName("PageContent")
        self._body = QVBoxLayout(self._content)
        self._body.setContentsMargins(CONTENT_PAD_X, CONTENT_PAD_Y, CONTENT_PAD_X, CONTENT_PAD_Y)
        self._body.setSpacing(CARD_GAP)
        self._scroll.setWidget(self._content)
        outer = QVBoxLayout(self)
        outer.setContentsMargins(0, 0, 0, 0)
        outer.setSpacing(0)
        outer.addWidget(self._scroll)

    @property
    def title(self) -> str:
        """页头主标题。"""
        return self._title

    @property
    def subtitle(self) -> str:
        """页头副标题。"""
        return self._subtitle

    def body(self) -> QVBoxLayout:
        """页面内容布局（已带统一内边距与卡片间距）。"""
        return self._body

    def header_actions(self) -> list[QWidget]:
        """页头右侧动作控件（默认没有）。"""
        return []

    def add_stretch(self) -> None:
        """在页面底部留一段弹性空白，避免内容被拉伸到整屏高。"""
        self._body.addStretch(1)
