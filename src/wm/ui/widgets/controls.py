"""自绘交互控件：开关、分段选择器、导航栏。

这几个控件 Qt 没有现成的 Fluent 版本，所以自己画。共同点：

- 颜色只读 ``Theme``，主题切换后自动重绘；
- 状态变化用 ``motion.make_animation`` 做过渡（系统关闭动画时直接跳变）；
- 键盘可操作（Tab 聚焦、空格 / 方向键切换），焦点环用 2 px 强调色。
"""

from __future__ import annotations

import weakref

from PySide6.QtCore import QEvent, QObject, QPointF, QRectF, QSize, Qt, Signal
from PySide6.QtGui import (
    QAccessible,
    QAccessibleInterface,
    QColor,
    QFocusEvent,
    QFontMetrics,
    QKeyEvent,
    QPainter,
    QPaintEvent,
    QPen,
    QResizeEvent,
)
from PySide6.QtWidgets import (
    QAbstractButton,
    QAccessibleWidget,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)

from wm.ui import icons, motion
from wm.ui.theme import Theme, flatten
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import RADIUS, SIZE, SPACE
from wm.ui.widgets.a11y import CHECKED_STATE, SegmentOption, notify_state_changed
from wm.ui.widgets.base import ThemeAware


def _qcolor(value: str) -> QColor:
    """``#AARRGGBB`` → ``QColor``（Qt 的 ``QColor(str)`` 本来就按 ARGB 解析）。"""
    return QColor(value)


# 工厂返回的无障碍 interface 按控件缓存（弱引用，控件销毁时一起释放）
_GROUP_INTERFACES: weakref.WeakKeyDictionary[QWidget, QAccessibleInterface] = (
    weakref.WeakKeyDictionary()
)


class ToggleSwitch(QAbstractButton, ThemeAware):
    """Windows 11 开关：40×20 的胶囊轨道 + 圆形滑块，右侧带“开 / 关”文字。"""

    def __init__(
        self,
        checked: bool = False,
        *,
        on_text: str = "开",
        off_text: str = "关",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("ToggleSwitch")
        self.setCheckable(True)
        self.setChecked(checked)
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.setCursor(Qt.CursorShape.ArrowCursor)
        self._on_text = on_text
        self._off_text = off_text
        self._pos = 1.0 if checked else 0.0  # 滑块位置 0（左）– 1（右）
        self._hover = False
        self._theme = theme_manager().theme
        self._anim = motion.make_animation(self, self._pos, self._pos, speed="fast")
        self._anim.valueChanged.connect(self._on_anim)
        self.toggled.connect(self._on_toggled)
        self.setSizePolicy(QSizePolicy.Policy.Fixed, QSizePolicy.Policy.Fixed)
        self._watch_theme()

    # -- 外观数据 ---------------------------------------------------------

    def _text(self) -> str:
        return self._on_text if self.isChecked() else self._off_text

    def sizeHint(self) -> QSize:  # noqa: N802
        text_w = max(
            QFontMetrics(self.font()).horizontalAdvance(t) for t in (self._on_text, self._off_text)
        )
        gap = SPACE["md"] if text_w else 0
        return QSize(SIZE["toggle_w"] + gap + text_w + 4, SIZE["control_h_compact"])

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    # -- 动画 -------------------------------------------------------------

    def _on_toggled(self, checked: bool) -> None:
        self._anim.stop()
        self._anim.setStartValue(self._pos)
        self._anim.setEndValue(1.0 if checked else 0.0)
        self._anim.setDuration(motion.duration("fast"))
        self._anim.start()
        self.update()
        notify_state_changed(self, CHECKED_STATE)

    def _on_anim(self, value: object) -> None:
        if isinstance(value, float):
            self._pos = value
            self.update()

    def enterEvent(self, event: object) -> None:  # noqa: N802
        self._hover = True
        self.update()
        super().enterEvent(event)  # type: ignore[arg-type]

    def leaveEvent(self, event: QEvent) -> None:  # noqa: N802
        self._hover = False
        self.update()
        super().leaveEvent(event)

    # -- 绘制 -------------------------------------------------------------

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        t, p = self._theme, self._theme.p
        enabled = self.isEnabled()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        w, h = SIZE["toggle_w"], SIZE["toggle_h"]
        track = QRectF(0.5, (self.height() - h) / 2 + 0.5, w - 1, h - 1)

        if self._anim.state() != self._anim.State.Running:
            # 没在动画时以勾选状态为准：blockSignals 下 setChecked 不会发 toggled，
            # 滑块位置要在这里纠正，否则会出现“开关显示关、文字显示开”
            self._pos = 1.0 if self.isChecked() else 0.0
        on = self._pos  # 0..1：用位置同时驱动颜色过渡
        if on > 0.5:
            fill = t.accent.fill_hover if self._hover else t.accent.fill
            if not enabled:
                fill = p.control_disabled
            painter.setBrush(_qcolor(fill))
            painter.setPen(Qt.PenStyle.NoPen)
            knob_color = _qcolor(t.accent.on_fill if enabled else p.text_disabled)
        else:
            painter.setBrush(_qcolor(p.control_hover if self._hover else p.control_alt))
            painter.setPen(
                QPen(_qcolor(p.control_stroke_strong if enabled else p.text_disabled), 1)
            )
            knob_color = _qcolor(p.text_secondary if enabled else p.text_disabled)
        painter.drawRoundedRect(track, h / 2, h / 2)

        knob_d = 14.0 if (self._hover or self.isDown()) and enabled else 12.0
        cx = 10 + (w - 20) * self._pos  # 圆心从 x=10（左）滑到 x=w-10（右）
        cy = track.center().y()
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(knob_color)
        painter.drawEllipse(QPointF(cx, cy), knob_d / 2, knob_d / 2)

        if self.hasFocus() and enabled:
            focus = QPen(_qcolor(t.accent.text), SIZE["focus_stroke"])
            painter.setPen(focus)
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.drawRoundedRect(track.adjusted(-2, -2, 2, 2), h / 2 + 2, h / 2 + 2)

        painter.setPen(_qcolor(p.text if enabled else p.text_disabled))
        text_rect = QRectF(w + SPACE["md"], 0, self.width() - w - SPACE["md"], self.height())
        painter.drawText(
            text_rect, Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft, self._text()
        )
        painter.end()

    def keyPressEvent(self, event: QKeyEvent) -> None:  # noqa: N802
        if event.key() in (Qt.Key.Key_Space, Qt.Key.Key_Return, Qt.Key.Key_Enter):
            self.toggle()
            return
        super().keyPressEvent(event)


class SegmentedControl(QWidget, ThemeAware):
    """分段选择器：几个互斥选项排成一排，选中项有“浮起”的底块（滑动动画）。

    适合 2–4 个短选项（如“窗口高度风格”）；选项更多时用 ``QComboBox``。
    无障碍：整组暴露成“分组”，每一项是单选按钮（见 ``a11y.SegmentOption``）。
    """

    currentChanged = Signal(str)  # noqa: N815 - Qt 信号命名习惯

    def __init__(self, items: list[tuple[str, str]], parent: QWidget | None = None) -> None:
        super().__init__(parent)
        if not items:
            raise ValueError("SegmentedControl 至少需要一个选项")
        self._items = list(items)
        self._index = 0
        self._slide = 0.0  # 底块当前位置（以“第几段”为单位，动画中为小数）
        self._hover = -1
        self._syncing = False  # _sync_options 改勾选态期间为 True，用来挡住 toggled 回环
        self._theme = theme_manager().theme
        self.setObjectName("SegmentedControl")
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.setMouseTracking(True)
        self._anim = motion.make_animation(self, 0, 0, speed="fast")
        self._anim.valueChanged.connect(self._on_anim)
        self.setFixedHeight(SIZE["control_h"])
        self._options = [self._make_option(key, label) for key, label in self._items]
        self._options[0].setChecked(True)
        self._watch_theme()

    def _make_option(self, key: str, label: str) -> SegmentOption:
        option = SegmentOption(key, label, self)
        # UIA 的 Invoke 不需要焦点：读屏器 / Computer Use 点这一项就走这里
        option.clicked.connect(lambda _checked=False, k=key: self._select_key(k))
        # 无障碍客户端还能走 Toggle 动作，它只发 toggled 不发 clicked，必须单独接
        option.toggled.connect(lambda checked, k=key: self._on_option_toggled(k, checked))
        return option

    def _on_option_toggled(self, key: str, checked: bool) -> None:
        """无障碍 Toggle 动作改了某项勾选态时，把父控件的选中项同步过去。

        ``_sync_options`` 自己改勾选态时会先立起 ``_syncing``，这里直接返回，避免回环。
        """
        if self._syncing:
            return
        if checked:
            self._select_key(key)
        elif key == self.current_key():
            # 当前项被取消勾选：互斥组不该出现这种情况，补回来以免父控件与无障碍树不一致
            self._sync_options()

    # -- 公共 API ---------------------------------------------------------

    def current_key(self) -> str:
        return self._items[self._index][0]

    def set_current(self, key: str, *, animate: bool = True) -> None:
        for i, (k, _label) in enumerate(self._items):
            if k == key and i != self._index:
                self._move_to(i, animate=animate)
                return

    def _select_key(self, key: str) -> None:
        """某一“项”被 Invoke（读屏器 / 自动化）时调用；点已选中的项要把选中态补回来。"""
        for i, (k, _label) in enumerate(self._items):
            if k != key:
                continue
            if i != self._index:
                self._move_to(i, animate=True)
            else:
                self._sync_options()

    def _move_to(self, index: int, *, animate: bool) -> None:
        self._index = index
        self._anim.stop()
        if animate:
            self._anim.setStartValue(self._slide)
            self._anim.setEndValue(float(index))
            self._anim.setDuration(motion.duration("fast"))
            self._anim.start()
        else:
            self._slide = float(index)
        self.update()
        self._sync_options()
        self.currentChanged.emit(self._items[index][0])

    def _sync_options(self) -> None:
        """把每一项的选中态对齐到当前索引，并通知无障碍树。

        先勾选当前项（互斥组会自动取消其它项），再把其余项补成未选；
        反过来先取消的话，互斥组会拒绝取消“当前唯一被选中的那项”。
        """
        self._syncing = True
        try:
            current = self._options[self._index]
            if not current.isChecked():
                current.setChecked(True)
                notify_state_changed(current, CHECKED_STATE)
            for i, option in enumerate(self._options):
                if i != self._index and option.isChecked():
                    option.setChecked(False)
                    notify_state_changed(option, CHECKED_STATE)
        finally:
            self._syncing = False

    def resizeEvent(self, event: QResizeEvent) -> None:  # noqa: N802
        super().resizeEvent(event)
        seg = (self.width() - 4) / len(self._items)
        for i, option in enumerate(self._options):
            option.setGeometry(int(2 + i * seg), 2, int(seg), self.height() - 4)

    # -- 布局 -------------------------------------------------------------

    def _segment_width(self) -> int:
        fm = QFontMetrics(self.font())
        return max(fm.horizontalAdvance(label) for _k, label in self._items) + 2 * SPACE["lg"]

    def sizeHint(self) -> QSize:  # noqa: N802
        return QSize(self._segment_width() * len(self._items) + 4, SIZE["control_h"])

    def minimumSizeHint(self) -> QSize:  # noqa: N802
        return self.sizeHint()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def _on_anim(self, value: object) -> None:
        if isinstance(value, float):
            self._slide = value
            self.update()

    # -- 交互 -------------------------------------------------------------

    def _index_at(self, x: float) -> int:
        seg = (self.width() - 4) / len(self._items)
        return max(0, min(len(self._items) - 1, int((x - 2) // seg)))

    def mouseMoveEvent(self, event: object) -> None:  # noqa: N802
        self._hover = self._index_at(event.position().x())  # type: ignore[attr-defined]
        self.update()

    def leaveEvent(self, event: object) -> None:  # noqa: N802
        self._hover = -1
        self.update()
        super().leaveEvent(event)  # type: ignore[arg-type]

    def mousePressEvent(self, event: object) -> None:  # noqa: N802
        index = self._index_at(event.position().x())  # type: ignore[attr-defined]
        if index != self._index:
            self._move_to(index, animate=True)

    def keyPressEvent(self, event: QKeyEvent) -> None:  # noqa: N802
        step = {Qt.Key.Key_Left: -1, Qt.Key.Key_Right: 1}.get(Qt.Key(event.key()))
        if step is None:
            super().keyPressEvent(event)
            return
        target = max(0, min(len(self._items) - 1, self._index + step))
        if target != self._index:
            self._move_to(target, animate=True)

    # -- 绘制 -------------------------------------------------------------

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        t, p = self._theme, self._theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        outer = QRectF(0.5, 0.5, self.width() - 1, self.height() - 1)
        painter.setPen(QPen(_qcolor(p.control_stroke), 1))
        painter.setBrush(_qcolor(p.control_alt))
        radius = RADIUS["control"] + 2
        painter.drawRoundedRect(outer, radius, radius)

        seg = (self.width() - 4) / len(self._items)
        thumb = QRectF(2 + self._slide * seg, 2, seg, self.height() - 4)
        painter.setPen(QPen(_qcolor(p.control_stroke), 1))
        painter.setBrush(
            _qcolor(flatten(p.control_hover if t.dark else p.control_active, p.window))
        )
        painter.drawRoundedRect(thumb, radius - 2, radius - 2)

        for i, (_k, label) in enumerate(self._items):
            rect = QRectF(2 + i * seg, 2, seg, self.height() - 4)
            selected = i == self._index
            color = p.text if selected or i == self._hover else p.text_secondary
            painter.setPen(_qcolor(flatten(color, p.window)))
            font = painter.font()
            font.setWeight(font.Weight.DemiBold if selected else font.Weight.Normal)
            painter.setFont(font)
            painter.drawText(rect, Qt.AlignmentFlag.AlignCenter, label)

        if self.hasFocus():
            painter.setPen(QPen(_qcolor(t.accent.text), SIZE["focus_stroke"]))
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.drawRoundedRect(outer.adjusted(-1, -1, 1, 1), radius + 1, radius + 1)
        painter.end()


class NavButton(QAbstractButton, ThemeAware):
    """导航栏的一项：图标 + 文字，选中时左侧有强调色指示条（滑入动画）。

    ``set_compact(True)`` 进入“仅图标”模式（导航栏收起时）：图标居中、不画文字，
    文字改放进 tooltip 和无障碍名称，鼠标悬停 / 读屏仍能知道这是哪一页。
    """

    def __init__(self, icon_name: str, text: str, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("NavButton")
        self.setCheckable(True)
        self.setText(text)
        self._icon_name = icon_name
        self._hover = False
        self._bar = 0.0  # 指示条高度比例 0–1
        self._compact = False
        self._keyboard_focus = False
        self._theme = theme_manager().theme
        self.setAccessibleName(text)
        self.setFixedHeight(SIZE["nav_item_h"])
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self._anim = motion.make_animation(self, 0, 0, speed="fast")
        self._anim.valueChanged.connect(self._on_anim)
        self.toggled.connect(self._on_toggled)
        self._watch_theme()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def nextCheckState(self) -> None:  # noqa: N802 - Qt 命名
        """点击不自己切换选中状态：选中由 ``NavRail.set_current`` 统一决定。

        否则点击一个未选中的按钮会先让它自己变成选中，此时旧按钮还没取消，
        导航栏上同时出现两个指示条（像多选），要再点一次才真正切页。
        """

    def focusInEvent(self, event: QFocusEvent) -> None:  # noqa: N802
        # 只有键盘（Tab / Shift+Tab）带来的焦点才画焦点环；窗口激活时自动落到第一项的焦点不画，
        # 否则每次打开窗口第一项都套着一个框（Win11 的行为也是这样）
        self._keyboard_focus = event.reason() in (
            Qt.FocusReason.TabFocusReason,
            Qt.FocusReason.BacktabFocusReason,
            Qt.FocusReason.ShortcutFocusReason,
        )
        super().focusInEvent(event)

    @property
    def compact(self) -> bool:
        return self._compact

    def set_compact(self, compact: bool) -> None:
        """切换“仅图标”模式；文字在收起时进 tooltip。"""
        self._compact = compact
        self.setToolTip(self.text() if compact else "")
        self.updateGeometry()
        self.update()

    def sizeHint(self) -> QSize:  # noqa: N802
        width = SIZE["nav_width_compact"] if self._compact else SIZE["nav_width"]
        return QSize(width, SIZE["nav_item_h"])

    def _on_toggled(self, checked: bool) -> None:
        self._anim.stop()
        self._anim.setStartValue(self._bar)
        self._anim.setEndValue(1.0 if checked else 0.0)
        self._anim.setDuration(motion.duration("fast"))
        self._anim.start()
        self.update()
        notify_state_changed(self, CHECKED_STATE)

    def _on_anim(self, value: object) -> None:
        if isinstance(value, float):
            self._bar = value
            self.update()

    def enterEvent(self, event: object) -> None:  # noqa: N802
        self._hover = True
        self.update()
        super().enterEvent(event)  # type: ignore[arg-type]

    def leaveEvent(self, event: QEvent) -> None:  # noqa: N802
        self._hover = False
        self.update()
        super().leaveEvent(event)

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        t, p = self._theme, self._theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        body = QRectF(self.rect()).adjusted(0, 2, 0, -2)
        fill: str | None
        if self.isChecked():
            fill = p.subtle_hover if not self.isDown() else p.subtle_pressed
        elif self.isDown():
            fill = p.subtle_pressed
        else:
            fill = p.subtle_hover if self._hover else None
        if fill:
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(_qcolor(fill))
            painter.drawRoundedRect(body, RADIUS["control"], RADIUS["control"])
        if self._bar > 0:
            bar_h = 16 * self._bar
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(_qcolor(t.accent.fill))
            painter.drawRoundedRect(QRectF(0, body.center().y() - bar_h / 2, 3, bar_h), 1.5, 1.5)

        color = flatten(p.text if self.isChecked() else p.text_secondary, p.window)
        icon_px = SIZE["icon"] + 2
        pm = icons.pixmap(self._icon_name, color, icon_px, dpr=self.devicePixelRatioF())
        # 收起时图标水平居中；展开时与文字一起左对齐（14 = 指示条 3 + 留白，与 WinUI 一致）
        icon_x = (self.width() - icon_px) // 2 if self._compact else 14
        painter.drawPixmap(icon_x, int(body.center().y() - icon_px / 2), pm)
        if not self._compact:
            painter.setPen(_qcolor(flatten(p.text, p.window)))
            font = painter.font()
            font.setWeight(font.Weight.DemiBold if self.isChecked() else font.Weight.Normal)
            painter.setFont(font)
            painter.drawText(
                QRectF(44, 0, self.width() - 52, self.height()),
                Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft,
                self.text(),
            )
        if self.hasFocus() and self._keyboard_focus:
            painter.setPen(QPen(_qcolor(t.accent.text), SIZE["focus_stroke"]))
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.drawRoundedRect(
                body.adjusted(1, 1, -1, -1), RADIUS["control"], RADIUS["control"]
            )
        painter.end()


class NavRail(QWidget):
    """左侧导航栏：一组互斥的 ``NavButton``，信号 ``currentChanged(key)``。

    ``set_compact(True)`` 把宽度收到 ``SIZE["nav_width_compact"]``，所有导航项只显示图标。
    """

    currentChanged = Signal(str)  # noqa: N815

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setFixedWidth(SIZE["nav_width"])
        self._layout = QVBoxLayout(self)
        self._layout.setContentsMargins(SPACE["sm"], SPACE["sm"], SPACE["sm"], SPACE["sm"])
        self._layout.setSpacing(SPACE["xxs"])
        self._buttons: dict[str, NavButton] = {}
        self._compact = False

    @property
    def compact(self) -> bool:
        return self._compact

    def set_compact(self, compact: bool) -> None:
        """收起 / 展开导航栏（宽度在 ``nav_width`` 与 ``nav_width_compact`` 之间切换）。"""
        if compact == self._compact:
            return
        self._compact = compact
        self.setFixedWidth(SIZE["nav_width_compact"] if compact else SIZE["nav_width"])
        for btn in self._buttons.values():
            btn.set_compact(compact)

    def add_item(self, key: str, icon_name: str, text: str) -> NavButton:
        btn = NavButton(icon_name, text)
        btn.set_compact(self._compact)
        btn.clicked.connect(lambda _c=False, k=key: self.set_current(k))
        self._layout.addWidget(btn)
        self._buttons[key] = btn
        if len(self._buttons) == 1:
            btn.setChecked(True)
        return btn

    def add_widget(self, widget: QWidget) -> None:
        """在导航项下方放任意控件（版本号、状态等）。"""
        self._layout.addWidget(widget)

    def add_stretch(self) -> None:
        self._layout.addStretch(1)

    def button(self, key: str) -> NavButton:
        return self._buttons[key]

    def current_key(self) -> str:
        for key, btn in self._buttons.items():
            if btn.isChecked():
                return key
        return ""

    def set_current(self, key: str) -> None:
        if key not in self._buttons:
            return
        changed = self.current_key() != key
        for k, btn in self._buttons.items():
            btn.setChecked(k == key)  # 同步修正：保证任何时候只有一项选中
        if changed:
            self.currentChanged.emit(key)


def _accessible_factory(_key: str, obj: QObject) -> QAccessibleInterface | None:
    """自绘控件的无障碍角色：分段选择器整组报“分组”，里面的单选按钮由 Qt 默认暴露。

    工厂返回的 interface 是 Python 对象，Qt 只拿指针不持引用；不自己留着就会被回收，
    Qt 之后再用就是悬空指针（实测会段错误），所以按控件缓存一份。
    """
    if not isinstance(obj, SegmentedControl):
        return None
    interface = _GROUP_INTERFACES.get(obj)
    if interface is None:
        interface = QAccessibleWidget(obj, QAccessible.Role.Grouping)
        _GROUP_INTERFACES[obj] = interface
    return interface


QAccessible.installFactory(_accessible_factory)  # 模块导入时注册一次；其他控件返回 None 不受影响

__all__ = ["NavButton", "NavRail", "SegmentedControl", "ToggleSwitch"]
