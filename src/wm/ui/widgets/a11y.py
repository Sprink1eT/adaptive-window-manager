"""无障碍小工具：状态事件通知，以及给自绘控件垫底的“隐形真实子控件”。

为什么单独一个文件：自绘控件（``paintEvent`` 画的）Qt 默认只当它是空容器，
要让读屏器 / UIA 看到正确的角色和状态，就得挂真实子控件或自定义 interface。
这些垫底控件和 ``controls.py`` 的绘制逻辑无关，放在一起会把两个文件都撑大。
"""

from __future__ import annotations

from PySide6.QtCore import Qt
from PySide6.QtGui import QAccessible, QAccessibleEvent, QPaintEvent
from PySide6.QtWidgets import QRadioButton, QWidget


def notify_state_changed(widget: QWidget) -> None:
    """告诉读屏器 / UIA 这个控件的状态变了，否则它们看到的还是旧状态。"""
    QAccessible.updateAccessibility(QAccessibleEvent(widget, QAccessible.Event.StateChanged))


class SegmentOption(QRadioButton):
    """分段选择器里的一项：只为无障碍树 / UIA 提供一个真实控件，外观仍由父控件统一绘制。

    为什么不自己写 ``QAccessibleInterface``：Qt 已经把 ``QRadioButton`` 暴露成“单选按钮 +
    选中态 + 可 Invoke”，只要让它不画东西、不抢鼠标和焦点，就白拿到正确的角色、状态和动作。

    ``autoExclusive`` 保持开启：Qt 只有在“同一组互斥”时才把单选按钮报成 ``RadioButton``，
    关掉会退化成 ``CheckBox``，读屏器就分不清“几选一”了。
    """

    def __init__(self, key: str, label: str, parent: QWidget) -> None:
        super().__init__(label, parent)
        self.key = key
        self.setObjectName("SegmentOption")
        # 鼠标和键盘都交给父控件；选中态由父控件统一同步。
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event  # 父控件已经画好整排分段，这里什么都不画
