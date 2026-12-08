"""卡片 / 信息条 / 徽章 / 键帽 / 空状态：只读展示类组件。"""

from __future__ import annotations

from PySide6.QtCore import QSize, Qt
from PySide6.QtGui import QPixmap
from PySide6.QtWidgets import (
    QAbstractButton,
    QFrame,
    QHBoxLayout,
    QLabel,
    QVBoxLayout,
    QWidget,
)

from wm.ui import icons
from wm.ui.theme import Theme, flatten
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import SIZE, SPACE
from wm.ui.widgets.base import Button, IconButton, ThemeAware, set_props, text_label

_TONE_ICONS = {
    "neutral": "info",
    "accent": "info",
    "success": "check",
    "caution": "warning",
    "critical": "error",
}


# 这些控件的 ``text()`` 会被 Qt 当成无障碍名称；其它控件的 ``text()`` 不算
# （``QSpinBox.text()`` 返回的是“值”，无障碍名称仍然是空的，借标题才有用）。
_NAME_FROM_TEXT = (QAbstractButton, QLabel)


def _has_own_name(widget: QWidget) -> bool:
    """这个控件在无障碍树里是否已经有名字（自己设过 ``accessibleName``，或者本身有文字）。

    注意不能只看 ``accessibleName()``：``QPushButton("保存")`` 的属性是空的，
    但 Qt 会把按钮文字当成无障碍名称；这时再塞卡片标题就把原名字盖掉了。
    """
    if widget.accessibleName():
        return True
    return isinstance(widget, _NAME_FROM_TEXT) and bool(widget.text())


class Card(QFrame):
    """通用卡片容器（``QFrame#Card``）：自己带一个 ``QVBoxLayout``，内边距 16。"""

    def __init__(self, parent: QWidget | None = None, *, padding: int = SPACE["lg"]) -> None:
        super().__init__(parent)
        self.setObjectName("Card")
        self.body = QVBoxLayout(self)
        self.body.setContentsMargins(padding, padding, padding, padding)
        self.body.setSpacing(SPACE["sm"])


class Divider(QFrame):
    """1 px 分割线。"""

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("Divider")
        self.setFixedHeight(1)


class SettingCard(QFrame, ThemeAware):
    """设置卡片：``[图标] 标题 / 说明 ........ [控件…]``，Windows 11 设置页的标准行。

    用法::

        card = SettingCard("开机自动启动", "登录 Windows 后在托盘常驻", icon="power")
        card.add_control(ToggleSwitch())
    """

    def __init__(
        self,
        title: str,
        description: str = "",
        icon: str | None = None,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("SettingCard")
        self.setMinimumHeight(SIZE["setting_card_h"])
        self._icon_name = icon
        self._icon_label = QLabel()
        self._icon_label.setFixedSize(SIZE["icon_card"], SIZE["icon_card"])
        # 尚未入布局的标签默认随父控件显示，提前 show 会创建原生顶层窗口。
        if icon is None:
            self._icon_label.hide()
        self._title = text_label(title)
        self._desc = text_label(description, "caption", wrap=True)
        if not description:
            self._desc.hide()

        texts = QVBoxLayout()
        texts.setSpacing(0)
        texts.addWidget(self._title)
        texts.addWidget(self._desc)

        self._controls = QHBoxLayout()
        self._controls.setSpacing(SPACE["sm"])
        self._auto_named: list[QWidget] = []  # 靠卡片标题自动命名的控件（改标题时要跟着改）

        layout = QHBoxLayout(self)
        layout.setContentsMargins(SPACE["lg"], SPACE["md"], SPACE["lg"], SPACE["md"])
        layout.setSpacing(SPACE["lg"])
        layout.addWidget(self._icon_label)
        layout.addLayout(texts, 1)
        layout.addLayout(self._controls)
        self._watch_theme()

    @property
    def title_label(self) -> QLabel:
        return self._title

    @property
    def description_label(self) -> QLabel:
        return self._desc

    def set_title(self, text: str) -> None:
        old = self._title.text()
        self._title.setText(text)
        # 只改“名字还是旧标题”的控件：有的控件入卡片之后才自己起名（比如键帽先加后设组合键），
        # 无条件覆盖会把它们的名字冲掉。
        for widget in self._auto_named:
            if widget.accessibleName() == old:
                widget.setAccessibleName(text)

    def set_description(self, text: str) -> None:
        self._desc.setText(text)
        self._desc.setVisible(bool(text))

    def add_control(self, widget: QWidget) -> None:
        """在卡片右侧追加一个控件（可多次调用，按顺序从左到右）。

        控件自己没起无障碍名称、也没有文字时（开关、分段选择器这类），用卡片标题当名称，
        这样读屏器和自动化脚本读到的是“开机自动启动 开关”，而不是一个没名字的开关。
        """
        if not _has_own_name(widget):
            widget.setAccessibleName(self._title.text())
            self._auto_named.append(widget)
        self._controls.addWidget(widget, 0, Qt.AlignmentFlag.AlignVCenter)

    def on_theme_changed(self, theme: Theme) -> None:
        if self._icon_name:
            color = flatten(theme.p.text_secondary, theme.p.window)
            size = SIZE["icon_card"]
            self._icon_label.setPixmap(
                icons.pixmap(self._icon_name, color, size, dpr=self.devicePixelRatioF())
            )


class Badge(QLabel):
    """胶囊徽章。``tone``：``neutral`` / ``accent`` / ``success`` / ``caution`` / ``critical``。"""

    def __init__(
        self, text: str = "", tone: str = "neutral", parent: QWidget | None = None
    ) -> None:
        super().__init__(text, parent)
        self.setObjectName("Badge")
        self.setProperty("tone", tone)
        self.setAlignment(Qt.AlignmentFlag.AlignCenter)

    def set_tone(self, tone: str) -> None:
        set_props(self, tone=tone)


class KeyCaps(QWidget):
    """把 ``Ctrl+Alt+F`` 显示成一排键帽（每个键一个 ``QLabel#KeyCap``）。

    无障碍：整组的名称是组合键文本，子键帽仍各自暴露成文本，读屏器会读出“Ctrl+Alt+F”。
    """

    def __init__(self, combo: str = "", parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("KeyCaps")
        self._layout = QHBoxLayout(self)
        self._layout.setContentsMargins(0, 0, 0, 0)
        self._layout.setSpacing(SPACE["xs"])
        self._combo = ""
        self.set_combo(combo)

    @property
    def combo(self) -> str:
        return self._combo

    def set_combo(self, combo: str) -> None:
        self._combo = combo
        self.setAccessibleName(combo)
        while self._layout.count():
            item = self._layout.takeAt(0)
            widget = item.widget() if item is not None else None
            if widget is not None:
                # 先隐藏再延迟删除：deleteLater 要等回到事件循环才执行，
                # 期间旧键帽仍会叠在新键帽下面绘制（半透明底色叠加后发灰）
                widget.hide()
                widget.deleteLater()
        for key in [k.strip() for k in combo.split("+") if k.strip()]:
            cap = QLabel(key)
            cap.setObjectName("KeyCap")
            cap.setAlignment(Qt.AlignmentFlag.AlignCenter)
            self._layout.addWidget(cap)
        self._layout.addStretch(1)


class InfoBar(QFrame, ThemeAware):
    """信息条：``[图标] 标题 消息 ...... [操作按钮] [×]``。``tone`` 同徽章。"""

    def __init__(
        self,
        tone: str = "neutral",
        title: str = "",
        message: str = "",
        *,
        closable: bool = False,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("InfoBar")
        self.setProperty("tone", tone)
        self._tone = tone
        self._icon_label = QLabel()
        self._icon_label.setFixedSize(SIZE["icon"] + 2, SIZE["icon"] + 2)
        self._title = text_label(title, "section")
        self._message = text_label(message, "secondary", wrap=True)
        if not title:
            self._title.hide()
        if not message:
            self._message.hide()

        texts = QVBoxLayout()
        texts.setSpacing(0)
        texts.addWidget(self._title)
        texts.addWidget(self._message)
        self._actions = QHBoxLayout()
        self._actions.setSpacing(SPACE["sm"])

        layout = QHBoxLayout(self)
        layout.setContentsMargins(SPACE["lg"], SPACE["md"], SPACE["md"], SPACE["md"])
        layout.setSpacing(SPACE["md"])
        layout.addWidget(self._icon_label, 0, Qt.AlignmentFlag.AlignTop)
        layout.addLayout(texts, 1)
        layout.addLayout(self._actions)
        if closable:
            layout.addWidget(IconButton("close", "关闭", self.hide), 0, Qt.AlignmentFlag.AlignTop)
        self._watch_theme()

    def set_tone(self, tone: str) -> None:
        self._tone = tone
        set_props(self, tone=tone)
        self.on_theme_changed(theme_manager().theme)

    def set_text(self, title: str, message: str = "") -> None:
        self._title.setText(title)
        self._title.setVisible(bool(title))
        self._message.setText(message)
        self._message.setVisible(bool(message))

    def add_action(self, button: Button) -> None:
        self._actions.addWidget(button, 0, Qt.AlignmentFlag.AlignVCenter)

    def on_theme_changed(self, theme: Theme) -> None:
        p = theme.p
        colors = {
            "success": p.success,
            "caution": p.caution,
            "critical": p.critical,
            "accent": theme.accent.text,
        }
        color = flatten(colors.get(self._tone, p.text_secondary), p.window)
        name = _TONE_ICONS.get(self._tone, "info")
        self._icon_label.setPixmap(
            icons.pixmap(name, color, SIZE["icon"] + 2, dpr=self.devicePixelRatioF())
        )


class EmptyState(QWidget, ThemeAware):
    """空状态：大图标 + 标题 + 说明（可选操作按钮），居中。"""

    def __init__(
        self,
        icon: str,
        title: str,
        description: str = "",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._icon_name = icon
        self._icon_label = QLabel()
        self._icon_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._icon_label.setFixedHeight(48)
        self._title = text_label(title, "section")
        self._title.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._desc = text_label(description, "secondary", wrap=True)
        self._desc.setAlignment(Qt.AlignmentFlag.AlignCenter)
        if not description:
            self._desc.hide()
        self._layout = QVBoxLayout(self)
        self._layout.setContentsMargins(SPACE["xl"], SPACE["xxl"], SPACE["xl"], SPACE["xxl"])
        self._layout.setSpacing(SPACE["sm"])
        self._layout.addStretch(1)
        self._layout.addWidget(self._icon_label)
        self._layout.addWidget(self._title)
        self._layout.addWidget(self._desc)
        self._layout.addStretch(1)
        self._watch_theme()

    @property
    def title_label(self) -> QLabel:
        return self._title

    @property
    def description_label(self) -> QLabel:
        return self._desc

    def set_text(self, title: str, description: str = "") -> None:
        self._title.setText(title)
        self._desc.setText(description)
        self._desc.setVisible(bool(description))

    def add_action(self, button: Button) -> None:
        self._layout.insertWidget(
            self._layout.count() - 1, button, 0, Qt.AlignmentFlag.AlignHCenter
        )

    def on_theme_changed(self, theme: Theme) -> None:
        color = flatten(theme.p.text_tertiary, theme.p.window)
        pm: QPixmap = icons.pixmap(self._icon_name, color, 40, dpr=self.devicePixelRatioF())
        self._icon_label.setPixmap(pm)

    def sizeHint(self) -> QSize:  # noqa: N802
        return QSize(320, 200)
