"""``FluentWindow``：所有顶层“窗口”（设置面板等）的基类。

负责三件事：

1. 背景：Windows 11 上启用 Mica，窗口自己画一层半透明的“内容层”；
   不支持 Mica（Win10 / 非 Windows / 调用失败）时画纯色背景。
2. 暗色标题栏：跟随当前主题。
3. 主题切换时重绘并重新应用标题栏 / 材质。

环境变量 ``AWM_NO_MICA=1`` 可强制关闭 Mica（排查显卡 / 远程桌面兼容问题用）。
"""

from __future__ import annotations

import os
import sys

from PySide6.QtCore import Qt
from PySide6.QtGui import QPainter, QPaintEvent, QShowEvent
from PySide6.QtWidgets import QWidget

from wm.ui import effects
from wm.ui.theme import Theme
from wm.ui.theme_manager import theme_manager
from wm.ui.widgets.base import ThemeAware


class FluentWindow(QWidget, ThemeAware):
    """带 Mica 的顶层窗口基类。"""

    def __init__(self, parent: QWidget | None = None, *, backdrop: bool = True) -> None:
        super().__init__(parent)
        self.setObjectName("FluentWindow")
        self._backdrop_wanted = (
            backdrop
            and sys.platform == "win32"
            and effects.mica_supported()
            and not os.environ.get("AWM_NO_MICA")
        )
        self._backdrop_active = False
        self._theme = theme_manager().theme
        if self._backdrop_wanted:
            # 必须在窗口创建前设置：客户区要有 alpha 通道，系统材质才能透出来
            self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self._watch_theme()

    @property
    def backdrop_active(self) -> bool:
        """Mica 当前是否已生效（图库 / 测试断言用）。"""
        return self._backdrop_active

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        if self._backdrop_wanted and self.isVisible():
            self._apply_backdrop()
        elif sys.platform == "win32" and self.isVisible():
            # 没有 Mica 时标题栏也要跟着亮 / 暗切换
            effects.set_dark_titlebar(int(self.winId()), theme.dark)
        self.update()

    def showEvent(self, event: QShowEvent) -> None:  # noqa: N802
        super().showEvent(event)
        # 每次显示都重新同步：面板隐藏期间系统主题可能已经变了
        theme_manager().refresh()
        if self._backdrop_wanted:
            self._apply_backdrop()
        elif sys.platform == "win32":
            effects.set_dark_titlebar(int(self.winId()), self._theme.dark)

    def _apply_backdrop(self) -> None:
        self._backdrop_active = effects.enable_backdrop(int(self.winId()), dark=self._theme.dark)
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        painter = QPainter(self)
        p = self._theme.p
        if self._backdrop_active:
            # 先擦成全透明让 Mica 透出来，再叠一层很淡的“内容层”
            painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_Source)
            painter.fillRect(self.rect(), Qt.GlobalColor.transparent)
            painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_SourceOver)
            painter.fillRect(self.rect(), _color(p.layer))
        else:
            painter.fillRect(self.rect(), _color(p.window))
        painter.end()


def _color(value: str) -> object:
    from PySide6.QtGui import QColor

    return QColor(value)
