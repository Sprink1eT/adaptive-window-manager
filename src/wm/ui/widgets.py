"""基础控件库：卡片、键帽、状态胶囊、分段控件、开关、路径标签、空态、横幅、导航项。

这些控件只关心“怎么画”，不碰任何后端数据；页面（``pages/*``）负责把数据摆进来。

统一约定：

- 需要随主题变色的控件都实现 ``refresh_theme()``，主控制台换主题时遍历调用一次；
- 颜色一律来自 ``tokens``，控件里不写死色值；
- 微动效统一 ``OutCubic``、120–180 ms，并可通过 ``tokens.animations_enabled()`` 一键降级。
"""

from __future__ import annotations

import math
from collections.abc import Callable, Sequence

from PySide6.QtCore import (
    QEasingCurve,
    QElapsedTimer,
    QEvent,
    QObject,
    QPointF,
    QRectF,
    QSize,
    Qt,
    QTimer,
    QVariantAnimation,
    Signal,
)
from PySide6.QtGui import (
    QColor,
    QEnterEvent,
    QFontMetrics,
    QPainter,
    QPaintEvent,
    QPalette,
    QPen,
)
from PySide6.QtWidgets import (
    QAbstractButton,
    QFrame,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)

from wm.ui.tokens import (
    CARD_PAD,
    MOTION_FAST_MS,
    MOTION_PULSE_MS,
    RADIUS_LG,
    SPACE_MD,
    SPACE_SM,
    TYPE_BODY,
    active_palette,
    animations_enabled,
    keycap_qss,
    make_font,
    pill_qss,
    qcolor,
    resolve_color,
    with_alpha,
)
from wm.ui.visuals import GlyphWidget, draw_glyph

# ---------------------------------------------------------------------------
# 小工具
# ---------------------------------------------------------------------------


def label(text: str = "", role: str = "body", parent: QWidget | None = None) -> QLabel:
    """带“文字角色”的标签：颜色 / 字号全部交给 QSS，控件里不写死。"""
    widget = QLabel(text, parent)
    widget.setProperty("role", role)
    return widget


def set_role(widget: QWidget, role: str) -> None:
    """运行期切换文字角色（属性变了必须重新抛光，QSS 才会重新匹配）。"""
    widget.setProperty("role", role)
    style = widget.style()
    style.unpolish(widget)
    style.polish(widget)


def make_button(text: str, kind: str = "secondary", parent: QWidget | None = None) -> QPushButton:
    """统一风格的按钮；``kind`` 取 ``primary`` / ``secondary`` / ``danger`` / ``ghost``。"""
    button = QPushButton(text, parent)
    button.setProperty("kind", kind)
    button.setCursor(Qt.CursorShape.PointingHandCursor)
    return button


def refresh_theme_tree(root: QWidget) -> None:
    """遍历整棵控件树，调用每个控件的 ``refresh_theme()``（没有就跳过）。

    换主题时主控制台只需要调用一次：QSS 负责标准控件，自绘 / 胶囊 / 键帽靠这里重画。
    """
    for widget in [root, *root.findChildren(QWidget)]:
        refresh = getattr(widget, "refresh_theme", None)
        if callable(refresh):
            refresh()


class PhaseClock(QObject):
    """循环相位发生器：0.0 → 1.0 循环，供呼吸光晕 / 滑动进度条取用。

    用 40 ms 定时器 + ``QElapsedTimer`` 而不是 ``QPropertyAnimation``：呼吸是无限循环的，
    定时器方案在隐藏时 ``stop()`` 之后不会残留动画对象，也不会因为动画生命周期踩坑。
    """

    def __init__(
        self,
        period_ms: int,
        on_phase: Callable[[float], None],
        parent: QObject | None = None,
    ) -> None:
        super().__init__(parent)
        self._period = max(1, period_ms)
        self._on_phase = on_phase
        self._elapsed = QElapsedTimer()
        self._timer = QTimer(self)
        self._timer.setInterval(40)
        self._timer.timeout.connect(self._tick)
        self.phase = 0.5

    def start(self) -> None:
        self._elapsed.start()
        self._timer.start()

    def stop(self) -> None:
        self._timer.stop()
        self.phase = 0.5

    def running(self) -> bool:
        return self._timer.isActive()

    def _tick(self) -> None:
        self.phase = (self._elapsed.elapsed() % self._period) / self._period
        self._on_phase(self.phase)


# ---------------------------------------------------------------------------
# 容器
# ---------------------------------------------------------------------------


class Card(QFrame):
    """卡片容器：surface 底色 + 1px 语义边框 + 10px 圆角，不加阴影（高 DPI 下阴影易裁剪）。"""

    def __init__(
        self,
        title: str = "",
        subtitle: str = "",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("Card")
        # 自定义容器靠 QSS 上背景色时必须打开 WA_StyledBackground，否则背景透明
        self.setAttribute(Qt.WidgetAttribute.WA_StyledBackground, True)
        self._body = QVBoxLayout(self)
        self._body.setContentsMargins(CARD_PAD, CARD_PAD, CARD_PAD, CARD_PAD)
        self._body.setSpacing(SPACE_MD)
        self._header: QHBoxLayout | None = None
        if title or subtitle:
            self._ensure_header(title, subtitle)

    def body(self) -> QVBoxLayout:
        """卡片内容布局（标题行之后的区域）。"""
        return self._body

    def add(self, widget: QWidget) -> None:
        self._body.addWidget(widget)

    def add_layout(self, layout: QHBoxLayout | QVBoxLayout) -> None:
        self._body.addLayout(layout)

    def add_header_widget(self, widget: QWidget) -> None:
        """在标题行右侧放一个页级动作（靠右对齐）。"""
        self._ensure_header()
        assert self._header is not None
        self._header.addWidget(widget)

    def _ensure_header(self, title: str = "", subtitle: str = "") -> None:
        if self._header is None:
            self._header = QHBoxLayout()
            self._header.setContentsMargins(0, 0, 0, 0)
            self._header.setSpacing(SPACE_SM)
            self._body.insertLayout(0, self._header)
        if title:
            self._header.addWidget(label(title, "section_title"))
        if subtitle:
            self._header.addWidget(label(subtitle, "caption"))
        self._header.addStretch(1)


class Divider(QFrame):
    """1px 语义分隔线。"""

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("Divider")
        self.setAttribute(Qt.WidgetAttribute.WA_StyledBackground, True)
        self.setFixedHeight(1)


class Banner(QFrame):
    """横幅提示条：``danger``（热键冲突）/ ``info``（探测中）两种语义。"""

    def __init__(self, text: str, tone: str = "danger", parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._tone = tone
        self.setObjectName("Banner" if tone == "danger" else "InfoBanner")
        self.setAttribute(Qt.WidgetAttribute.WA_StyledBackground, True)
        layout = QHBoxLayout(self)
        layout.setContentsMargins(SPACE_MD, SPACE_SM, SPACE_MD, SPACE_SM)
        layout.setSpacing(SPACE_SM)
        self._glyph = GlyphWidget("warning" if tone == "danger" else "info", 16, tone)
        self._label = label(text, "body")
        self._label.setWordWrap(True)
        layout.addWidget(self._glyph)
        layout.addWidget(self._label, 1)

    def set_text(self, text: str) -> None:
        self._label.setText(text)

    def text(self) -> str:
        return self._label.text()

    def add_action(self, button: QPushButton) -> None:
        """右侧动作按钮（例如“前往设置”）。"""
        button.setProperty("kind", "ghost")
        layout = self.layout()
        assert isinstance(layout, QHBoxLayout)
        layout.addWidget(button)


# ---------------------------------------------------------------------------
# 键帽 / 胶囊 / 状态点
# ---------------------------------------------------------------------------


class Keycap(QLabel):
    """键帽：等宽字体 + 细边框 + 底部加粗描边，和普通输入框区分开。"""

    def __init__(self, text: str, parent: QWidget | None = None) -> None:
        super().__init__(text, parent)
        self.setObjectName("Keycap")
        self.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._active = False
        self.refresh_theme()

    def set_active(self, active: bool) -> None:
        self._active = active
        self.refresh_theme()

    def refresh_theme(self) -> None:
        self.setStyleSheet(keycap_qss(active_palette(), active=self._active))


class KeycapRow(QWidget):
    """把 ``Ctrl+Alt+F`` 渲染成一排键帽；空字符串时显示占位提示。"""

    def __init__(
        self,
        combo: str = "",
        placeholder: str = "未设置",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._placeholder = placeholder
        self._layout = QHBoxLayout(self)
        self._layout.setContentsMargins(0, 0, 0, 0)
        self._layout.setSpacing(SPACE_SM // 2)
        self.set_combo(combo)

    def set_combo(self, combo: str) -> None:
        """重建键帽（组合键变化不频繁，直接重建比逐个改文字更简单）。"""
        while self._layout.count():
            item = self._layout.takeAt(0)
            widget = item.widget()
            if widget is not None:
                widget.setParent(None)
                widget.deleteLater()
        parts = [part.strip() for part in combo.split("+") if part.strip()]
        if not parts:
            self._layout.addWidget(label(self._placeholder, "muted"))
        else:
            for part in parts:
                self._layout.addWidget(Keycap(part))
        self._layout.addStretch(1)

    def refresh_theme(self) -> None:
        for keycap in self.findChildren(Keycap):
            keycap.refresh_theme()


class StatusPill(QLabel):
    """状态胶囊：语义色文字 + 浅底 + 胶囊圆角（运行中 / 被占用 / 已适配 …）。"""

    def __init__(
        self,
        text: str = "",
        tone: str = "neutral",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(text, parent)
        self.setObjectName("StatusPill")
        self.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._tone = tone
        self.refresh_theme()

    def set_tone(self, tone: str) -> None:
        self._tone = tone
        self.refresh_theme()

    def refresh_theme(self) -> None:
        self.setStyleSheet(pill_qss(active_palette(), self._tone))


class StatusDot(QWidget):
    """状态圆点；``pulse=True`` 时带呼吸光晕（探测中）。"""

    def __init__(
        self,
        tone: str = "success",
        diameter: int = 10,
        pulse: bool = False,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._tone = tone
        self._diameter = diameter
        self._pulse = pulse
        self.setFixedSize(diameter + 10, diameter + 10)
        self._clock = PhaseClock(MOTION_PULSE_MS, self._on_phase, self)
        if pulse and animations_enabled():
            self._clock.start()

    def set_tone(self, tone: str) -> None:
        self._tone = tone
        self.update()

    def set_pulse(self, pulse: bool) -> None:
        self._pulse = pulse
        if pulse and animations_enabled():
            self._clock.start()
        else:
            self._clock.stop()
        self.update()

    def refresh_theme(self) -> None:
        self.update()

    def hideEvent(self, event: QEvent) -> None:  # noqa: N802 - Qt 命名
        super().hideEvent(event)
        self._clock.stop()

    def _on_phase(self, phase: float) -> None:
        del phase
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        color = resolve_color(palette, self._tone)
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        center = QPointF(self.width() / 2.0, self.height() / 2.0)
        radius = self._diameter / 2.0
        if self._pulse:
            # 呼吸光晕：相位 0→1 走一个完整正弦，亮度平滑往返
            strength = 0.5 - 0.5 * math.cos(2 * math.pi * self._clock.phase)
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(qcolor(with_alpha(color, 0.14 + 0.24 * strength)))
            painter.drawEllipse(center, radius + 4.0, radius + 4.0)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(qcolor(color))
        painter.drawEllipse(center, radius, radius)
        painter.end()


class IndeterminateBar(QWidget):
    """探测中的不确定进度条：细长强调色滑块左右往返。"""

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setFixedHeight(3)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        self._clock = PhaseClock(MOTION_PULSE_MS, self._on_phase, self)

    def start(self) -> None:
        if animations_enabled():
            self._clock.start()
        self.update()

    def stop(self) -> None:
        self._clock.stop()
        self.update()

    def refresh_theme(self) -> None:
        self.update()

    def hideEvent(self, event: QEvent) -> None:  # noqa: N802 - Qt 命名
        super().hideEvent(event)
        self._clock.stop()

    def _on_phase(self, phase: float) -> None:
        del phase
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        track = QRectF(0.0, 0.0, float(self.width()), float(self.height()))
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(qcolor(palette.surface_elevated))
        painter.drawRoundedRect(track, 1.5, 1.5)
        segment = max(24.0, self.width() * 0.28)
        travel = max(0.0, self.width() - segment)
        # 相位走正弦往返，滑块不会在两端“瞬移”
        offset = travel * (0.5 - 0.5 * math.cos(2 * math.pi * self._clock.phase))
        painter.setBrush(qcolor(palette.accent))
        painter.drawRoundedRect(QRectF(offset, 0.0, segment, float(self.height())), 1.5, 1.5)
        painter.end()


# ---------------------------------------------------------------------------
# 交互控件
# ---------------------------------------------------------------------------


class SegmentedControl(QWidget):
    """分段控件（全部 / 手动偏好 / 自动探测）：互斥单选，选中项用卡片底色浮起。"""

    currentChanged = Signal(str)

    def __init__(
        self,
        items: Sequence[tuple[str, str]],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("SegmentedControl")
        self.setAttribute(Qt.WidgetAttribute.WA_StyledBackground, True)
        layout = QHBoxLayout(self)
        layout.setContentsMargins(2, 2, 2, 2)
        layout.setSpacing(2)
        self._buttons: dict[str, QPushButton] = {}
        self._current = ""
        for key, text in items:
            button = QPushButton(text, self)
            button.setProperty("kind", "segment")
            button.setCheckable(True)
            button.setCursor(Qt.CursorShape.PointingHandCursor)
            button.clicked.connect(lambda _checked=False, k=key: self.set_current_key(k))
            layout.addWidget(button)
            self._buttons[key] = button
        if items:
            self.set_current_key(items[0][0])

    def current_key(self) -> str:
        return self._current

    def set_current_key(self, key: str) -> None:
        if key not in self._buttons:
            return
        changed = key != self._current
        self._current = key
        for name, button in self._buttons.items():
            button.setChecked(name == key)
        if changed:
            self.currentChanged.emit(key)


class ToggleSwitch(QAbstractButton):
    """开关：轨道 + 滑块自绘，120 ms 过渡；点击 / 空格 / 回车都能切换。"""

    TRACK_W = 36
    TRACK_H = 20

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setCheckable(True)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self._offset = 1.0 if self.isChecked() else 0.0
        self._anim = QVariantAnimation(self)
        self._anim.setDuration(MOTION_FAST_MS)
        self._anim.setEasingCurve(QEasingCurve.Type.OutCubic)
        self._anim.valueChanged.connect(self._on_value)
        self.toggled.connect(self._on_toggled)

    def sizeHint(self) -> QSize:
        return QSize(self.TRACK_W + 2, self.TRACK_H + 2)

    def minimumSizeHint(self) -> QSize:
        return self.sizeHint()

    def refresh_theme(self) -> None:
        self.update()

    def _on_value(self, value: object) -> None:
        self._offset = float(value)  # type: ignore[arg-type]
        self.update()

    def _on_toggled(self, checked: bool) -> None:
        target = 1.0 if checked else 0.0
        if not animations_enabled():
            self._offset = target
            self.update()
            return
        self._anim.stop()
        self._anim.setStartValue(self._offset)
        self._anim.setEndValue(target)
        self._anim.start()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        checked = self.isChecked()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        top = (self.height() - self.TRACK_H) / 2.0
        track = QRectF(1.0, top, self.TRACK_W, self.TRACK_H)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(qcolor(palette.accent if checked else palette.border_strong))
        painter.drawRoundedRect(track, self.TRACK_H / 2.0, self.TRACK_H / 2.0)

        knob = self.TRACK_H - 6.0
        travel = self.TRACK_W - knob - 6.0
        knob_rect = QRectF(
            track.left() + 3.0 + travel * self._offset, track.top() + 3.0, knob, knob
        )
        painter.setBrush(qcolor(palette.accent_on if checked else palette.text_primary))
        painter.drawEllipse(knob_rect)

        if self.hasFocus():
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.setPen(QPen(qcolor(palette.accent), 1.0))
            painter.drawRoundedRect(
                track.adjusted(-1.5, -1.5, 1.5, 1.5), self.TRACK_H / 2.0, self.TRACK_H / 2.0
            )
        painter.end()


# ---------------------------------------------------------------------------
# 文本
# ---------------------------------------------------------------------------


class PathLabel(QLabel):
    """长路径：等宽小字 + 自动换行 + 可鼠标选中复制，完整内容同时进 tooltip。

    路径必须能被选中复制（用户要贴进资源管理器），所以这里用换行而不是省略；
    同时把水平最小宽度压到 0，长路径不会把主窗口撑宽。
    """

    def __init__(self, text: str = "", parent: QWidget | None = None) -> None:
        super().__init__(text, parent)
        self.setProperty("role", "path")
        self.setWordWrap(True)
        self.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        self.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        self.setToolTip(text)

    def setText(self, text: str) -> None:  # noqa: N802 - Qt 命名
        super().setText(text)
        self.setToolTip(text)


class ElidedLabel(QLabel):
    """单行省略标签：宽度不足时中间省略，完整文本进 tooltip（用于不需要复制的场景）。"""

    def __init__(
        self,
        text: str = "",
        mode: Qt.TextElideMode = Qt.TextElideMode.ElideMiddle,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(text, parent)
        self._mode = mode
        self.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        self.setToolTip(text)

    def setText(self, text: str) -> None:  # noqa: N802 - Qt 命名
        super().setText(text)
        self.setToolTip(text)
        self.update()

    def minimumSizeHint(self) -> QSize:
        hint = super().minimumSizeHint()
        return QSize(0, hint.height())

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        painter = QPainter(self)
        painter.setFont(self.font())
        painter.setPen(self.palette().color(QPalette.ColorRole.WindowText))
        metrics = QFontMetrics(self.font())
        text = metrics.elidedText(self.text(), self._mode, max(10, self.width()))
        painter.drawText(self.rect(), int(Qt.AlignmentFlag.AlignVCenter), text)
        painter.end()


# ---------------------------------------------------------------------------
# 空态 / 导航
# ---------------------------------------------------------------------------


class EmptyState(QWidget):
    """空态：居中图标 + 主文案 + 辅助说明（可带键帽提示）+ 可选操作按钮。"""

    def __init__(
        self,
        title: str,
        description: str = "",
        *,
        icon: str = "records",
        keycaps: str = "",
        action_text: str = "",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("EmptyState")
        layout = QVBoxLayout(self)
        layout.setAlignment(Qt.AlignmentFlag.AlignCenter)
        layout.setSpacing(SPACE_SM)
        self._icon = GlyphWidget(icon, 40, "text_muted")
        self._title = label(title, "section_title")
        self._title.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._desc = label(description, "caption")
        self._desc.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._desc.setWordWrap(True)
        layout.addWidget(self._icon, 0, Qt.AlignmentFlag.AlignHCenter)
        layout.addWidget(self._title)
        if description:
            layout.addWidget(self._desc)
        self._keycaps: KeycapRow | None = None
        if keycaps:
            self._keycaps = KeycapRow(keycaps)
            layout.addWidget(self._keycaps, 0, Qt.AlignmentFlag.AlignHCenter)
        self._action: QPushButton | None = None
        if action_text:
            self._action = make_button(action_text, "secondary")
            layout.addWidget(self._action, 0, Qt.AlignmentFlag.AlignHCenter)

    def action_button(self) -> QPushButton | None:
        """空态里的操作按钮（例如“重置筛选”）。"""
        return self._action

    def description_label(self) -> QLabel:
        """辅助说明标签（页面需要按状态改文案时用）。"""
        return self._desc

    def set_texts(self, title: str, description: str = "") -> None:
        self._title.setText(title)
        self._desc.setText(description)
        self._desc.setVisible(bool(description))

    def set_keycaps(self, combo: str) -> None:
        """更新键帽提示（快捷键被用户改过时，引导文案要跟着变）。"""
        if self._keycaps is None:
            self._keycaps = KeycapRow(combo)
            layout = self.layout()
            assert isinstance(layout, QVBoxLayout)
            layout.addWidget(self._keycaps, 0, Qt.AlignmentFlag.AlignHCenter)
        else:
            self._keycaps.set_combo(combo)

    def refresh_theme(self) -> None:
        if self._keycaps is not None:
            self._keycaps.refresh_theme()
        self._icon.refresh_theme()


class NavItem(QAbstractButton):
    """侧边栏导航项：选中态 = 强调色浅底 + 左侧 3px 竖条（不用系统默认选中框）。"""

    def __init__(
        self,
        key: str,
        text: str,
        icon: str = "",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self._key = key
        self._icon = icon
        self._hover = False
        self.setCheckable(True)
        self.setText(text)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setMinimumHeight(36)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)

    def key(self) -> str:
        return self._key

    def enterEvent(self, event: QEnterEvent) -> None:  # noqa: N802 - Qt 命名
        self._hover = True
        self.update()
        super().enterEvent(event)

    def leaveEvent(self, event: QEvent) -> None:  # noqa: N802 - Qt 命名
        self._hover = False
        self.update()
        super().leaveEvent(event)

    def refresh_theme(self) -> None:
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        palette = active_palette()
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        rect = QRectF(self.rect()).adjusted(6.0, 2.0, -6.0, -2.0)
        checked = self.isChecked()
        painter.setPen(Qt.PenStyle.NoPen)
        if checked:
            painter.setBrush(qcolor(palette.accent_subtle))
            painter.drawRoundedRect(rect, RADIUS_LG, RADIUS_LG)
            bar = QRectF(rect.left(), rect.top() + 8.0, 3.0, rect.height() - 16.0)
            painter.setBrush(qcolor(palette.accent))
            painter.drawRoundedRect(bar, 1.5, 1.5)
        elif self._hover:
            painter.setBrush(qcolor(palette.surface_hover))
            painter.drawRoundedRect(rect, RADIUS_LG, RADIUS_LG)

        color = palette.text_primary if checked else palette.text_secondary
        icon_size = 18.0
        icon_rect = QRectF(
            rect.left() + 10.0,
            rect.center().y() - icon_size / 2.0,
            icon_size,
            icon_size,
        )
        painter.save()
        painter.translate(icon_rect.topLeft())
        painter.scale(icon_size / 24.0, icon_size / 24.0)
        draw_glyph(painter, self._icon, color)
        painter.restore()

        painter.setPen(QColor(color))
        painter.setFont(make_font(TYPE_BODY))
        text_rect = QRectF(
            icon_rect.right() + 10.0,
            rect.top(),
            max(10.0, rect.right() - icon_rect.right() - 14.0),
            rect.height(),
        )
        painter.drawText(
            text_rect,
            int(Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft),
            self.text(),
        )
        if self.hasFocus():
            painter.setBrush(Qt.BrushStyle.NoBrush)
            pen = QPen(qcolor(palette.accent), 1.0)
            pen.setStyle(Qt.PenStyle.DashLine)
            painter.setPen(pen)
            painter.drawRoundedRect(rect.adjusted(0.5, 0.5, -0.5, -0.5), RADIUS_LG, RADIUS_LG)
        painter.end()


# 控件库对外暴露的名字（页面按需导入，避免到处写 ``from wm.ui.widgets import *``）
__all__ = [
    "Banner",
    "Card",
    "Divider",
    "ElidedLabel",
    "EmptyState",
    "GlyphWidget",
    "IndeterminateBar",
    "Keycap",
    "KeycapRow",
    "NavItem",
    "PathLabel",
    "PhaseClock",
    "SegmentedControl",
    "StatusDot",
    "StatusPill",
    "ToggleSwitch",
    "label",
    "make_button",
    "refresh_theme_tree",
    "set_role",
]
