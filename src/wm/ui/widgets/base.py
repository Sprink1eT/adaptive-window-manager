"""组件库公共基础：重新套样式、主题感知、按钮 / 标签便捷构造。"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from PySide6.QtCore import Qt
from PySide6.QtGui import QIcon
from PySide6.QtWidgets import QLabel, QPushButton, QToolButton, QWidget

from wm.ui import icons
from wm.ui.theme import Theme, flatten
from wm.ui.theme_manager import theme_manager


def repolish(widget: QWidget) -> None:
    """动态属性（``variant`` / ``role`` / ``tone``）改变后，让样式表对该控件重新生效。

    Qt 只在控件创建时按选择器匹配一次；改了属性必须 unpolish / polish 才会刷新，这是 Qt 的老坑。
    """
    style = widget.style()
    style.unpolish(widget)
    style.polish(widget)
    widget.update()


def set_props(widget: QWidget, **props: Any) -> None:
    """一次设置多个动态属性并重新套样式。"""
    for key, value in props.items():
        widget.setProperty(key, value)
    repolish(widget)


class ThemeAware:
    """混入类：让控件在主题变化时收到 ``on_theme_changed``。

    用法：``class Foo(QWidget, ThemeAware)``，构造末尾调用 ``self._watch_theme()``。
    连接绑定到控件自身的槽，控件销毁时 Qt 自动断开，不会泄漏。
    """

    def _watch_theme(self) -> None:
        theme_manager().changed.connect(self._on_theme_signal)
        self.on_theme_changed(theme_manager().theme)

    def _on_theme_signal(self, theme: object) -> None:
        if isinstance(theme, Theme):
            self.on_theme_changed(theme)

    def on_theme_changed(self, theme: Theme) -> None:  # pragma: no cover - 子类实现
        raise NotImplementedError


class Button(QPushButton, ThemeAware):
    """标准按钮。``variant``：``standard`` / ``primary`` / ``subtle`` / ``danger``。

    只接受键盘 Tab 焦点（``TabFocus``）：鼠标点击后不出现焦点框，和 Windows 11 一致，
    同时对“不抢目标窗口焦点”的浮层按钮也没有副作用。

    ``label`` 是给读屏器 / 自动化用的名称：有文字时不用填；**纯图标按钮必须填**，
    否则无障碍树里这个按钮没有名字（Qt 不会自己从图标猜）。
    """

    def __init__(
        self,
        text: str = "",
        variant: str = "standard",
        icon: str | None = None,
        on_click: Callable[[], object] | None = None,
        parent: QWidget | None = None,
        *,
        label: str = "",
    ) -> None:
        super().__init__(text, parent)
        self._icon_name = icon
        self.setObjectName("Button")
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        if label:
            self.setAccessibleName(label)
        if variant != "standard":
            self.setProperty("variant", variant)
        if on_click is not None:
            self.clicked.connect(lambda _checked=False: on_click())
        self._watch_theme()

    def set_variant(self, variant: str) -> None:
        set_props(self, variant=variant if variant != "standard" else None)
        self.on_theme_changed(theme_manager().theme)

    def set_icon(self, icon: str | None) -> None:
        """换图标（名字来自 ``wm.ui.icons``，``None`` 去掉图标），颜色仍随变体和主题。"""
        self._icon_name = icon
        if icon is None:
            self.setIcon(QIcon())
            return
        self.on_theme_changed(theme_manager().theme)

    def on_theme_changed(self, theme: Theme) -> None:
        if self._icon_name is None:
            return
        variant = self.property("variant")
        if variant == "primary":
            color = theme.accent.on_fill
        elif variant == "danger":
            color = flatten(theme.p.critical, theme.p.window)
        else:
            color = flatten(theme.p.text, theme.p.window)
        self.setIcon(icons.icon(self._icon_name, color, 16))


class IconButton(QToolButton, ThemeAware):
    """只有图标的无底按钮（刷新、关闭等），建议配合 ``setToolTip`` 提供文字说明。"""

    def __init__(
        self,
        icon: str,
        tooltip: str = "",
        on_click: Callable[[], object] | None = None,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._icon_name = icon
        self.setObjectName("IconButton")
        self.setProperty("variant", "subtle")
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.setToolTip(tooltip)
        self.setAccessibleName(tooltip)
        if on_click is not None:
            self.clicked.connect(lambda _checked=False: on_click())
        self._watch_theme()

    def on_theme_changed(self, theme: Theme) -> None:
        self.setIcon(icons.icon(self._icon_name, flatten(theme.p.text, theme.p.window), 16))


def text_label(text: str = "", role: str | None = None, *, wrap: bool = False) -> QLabel:
    """带文字角色的标签。``role`` 见 ``wm.ui.qss`` 文档；不传就是正文。"""
    label = QLabel(text)
    if role:
        label.setProperty("role", role)
    label.setWordWrap(wrap)
    return label
