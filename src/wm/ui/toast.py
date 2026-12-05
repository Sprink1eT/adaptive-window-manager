"""结果提示卡片：显示在目标窗口所在显示器工作区的右下角。

两种模式：

- **结果模式**：``已适配 1280×860，比原来小 23%`` + 按钮“保留 / 撤销 / 微调”，
  底部一条强调色细进度条倒计时，8 秒无操作自动保留。
- **微调模式**：``微调中 1280×860`` + 按键说明 + 按钮“保存 / 返回”（给不想用键盘的人），
  倒计时暂停。

和浮层一样，卡片用 ``Qt.Tool``（不进任务栏）+ ``WindowDoesNotAcceptFocus``
（``WS_EX_NOACTIVATE``）+ ``WA_ShowWithoutActivating``：弹出时不抢走目标窗口的焦点，
但按钮仍然可以点击（NOACTIVATE 窗口点击时不会被激活）。

视觉（Refined Fluent）：

- 左侧 3px 状态强调条区分模式：结果 = 强调色，微调 = 琥珀色；
- 按钮分主次层级：当前模式的主操作（“保留” / “保存”）是实心强调色，其余是描边次按钮；
- 底部倒计时条是圆角胶囊，剩余时间越少越短；
- 弹出时 150ms 淡入；点“撤销”时左侧状态条闪一下琥珀色作为微交互（信号仍然同步发出，
  微交互只做视觉反馈，不参与任何业务判断）。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import (
    QElapsedTimer,
    QPropertyAnimation,
    QRectF,
    Qt,
    QTimer,
    QVariantAnimation,
    Signal,
)
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPaintEvent, QPen
from PySide6.QtWidgets import QHBoxLayout, QLabel, QPushButton, QVBoxLayout, QWidget

from wm.types import Rect
from wm.ui.geometry import bottom_right_rect, physical_to_logical_rect, qt_screens
from wm.ui.texts import FINE_TUNE_HINT, format_countdown
from wm.ui.theme import CardColors, card_colors, is_dark_mode, read_accent_color
from wm.ui.tokens import animations_enabled

TOAST_WIDTH = 380  # 逻辑像素
DEFAULT_TIMEOUT_MS = 8000
_TICK_MS = 100  # 倒计时刷新间隔
_RADIUS = 10.0
_BAR_HEIGHT = 3
_ACCENT_BAR_WIDTH = 3  # 左侧状态强调条宽度
_FADE_MS = 150  # 弹出淡入时长
_FLASH_MS = 240  # 点“撤销”时状态条的闪烁时长
# 微调模式的琥珀色（暗色 / 亮色各一档），也用于撤销闪烁
_AMBER = {True: "#FBBF24", False: "#D97706"}


def toast_window_flags() -> Qt.WindowType:
    """提示卡片窗口标志（单独成函数，方便测试断言）。"""
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


def _css(color: str) -> str:
    """把 ``#AARRGGBB`` / ``#RRGGBB`` 转成样式表一定认识的 ``rgba(...)`` 写法。"""
    c = QColor(color)
    return f"rgba({c.red()}, {c.green()}, {c.blue()}, {c.alpha()})"


def _lerp(base: QColor, other: QColor, ratio: float) -> QColor:
    """两个颜色之间线性插值（``ratio``=0 原色，=1 全是 ``other``）。"""
    t = max(0.0, min(1.0, ratio))
    return QColor(
        round(base.red() + (other.red() - base.red()) * t),
        round(base.green() + (other.green() - base.green()) * t),
        round(base.blue() + (other.blue() - base.blue()) * t),
    )


class ResultToast(QWidget):
    """右下角结果提示卡片。

    Signals:
        keep_requested (bool): 点“保留”（参数 ``False``）或倒计时结束（参数 ``True``）。
        undo_requested (): 点“撤销”。
        fine_tune_requested (): 点“微调”。
        save_requested (): 微调模式下点“保存”（等同 Enter）。
        back_requested (): 微调模式下点“返回”（等同 Esc：回到探测结果，重新显示本卡片）。
    """

    keep_requested = Signal(bool)
    undo_requested = Signal()
    fine_tune_requested = Signal()
    save_requested = Signal()
    back_requested = Signal()

    def __init__(self) -> None:
        super().__init__(None, toast_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 结果")
        self.setFixedWidth(TOAST_WIDTH)

        self._colors: CardColors = card_colors(False)
        self._dark = False
        self._mode = "hidden"  # "hidden" / "result" / "fine_tune"
        self._timeout_ms = DEFAULT_TIMEOUT_MS
        self._remaining_ms = 0
        self._area: Rect | None = None  # 工作区（逻辑坐标），用于右下角定位
        self._elapsed = QElapsedTimer()
        self._timer = QTimer(self)
        self._timer.setInterval(_TICK_MS)
        self._timer.timeout.connect(self._on_tick)

        # 弹出淡入（windowOpacity）与“撤销”状态条闪烁；两者都只是视觉，不改业务状态
        self._fade = QPropertyAnimation(self, b"windowOpacity", self)
        self._fade.setDuration(_FADE_MS)
        self._flash = 0.0
        self._flash_anim = QVariantAnimation(self)
        self._flash_anim.setDuration(_FLASH_MS)
        self._flash_anim.setStartValue(1.0)
        self._flash_anim.setEndValue(0.0)
        self._flash_anim.valueChanged.connect(self._on_flash)

        self._title = QLabel(self)
        self._title.setObjectName("title")
        self._title.setWordWrap(True)
        self._detail = QLabel(self)
        self._detail.setObjectName("detail")
        self._detail.setWordWrap(True)

        self._keep_btn = self._make_button(
            "保留", lambda: self.keep_requested.emit(False), primary=True
        )
        self._undo_btn = self._make_button("撤销", self._on_undo_clicked)
        self._fine_btn = self._make_button("微调", self.fine_tune_requested.emit)
        self._save_btn = self._make_button("保存", self.save_requested.emit, primary=True)
        self._back_btn = self._make_button("返回", self.back_requested.emit)

        buttons = QHBoxLayout()
        buttons.setSpacing(8)
        buttons.addStretch(1)
        for btn in (
            self._keep_btn,
            self._undo_btn,
            self._fine_btn,
            self._save_btn,
            self._back_btn,
        ):
            buttons.addWidget(btn)

        layout = QVBoxLayout(self)
        # 左边距多留 3px：给左侧状态强调条让位
        layout.setContentsMargins(16 + _ACCENT_BAR_WIDTH, 14, 16, 14 + _BAR_HEIGHT)
        layout.setSpacing(6)
        layout.addWidget(self._title)
        layout.addWidget(self._detail)
        layout.addLayout(buttons)

    def _make_button(
        self, text: str, slot: Callable[[], object], *, primary: bool = False
    ) -> QPushButton:
        btn = QPushButton(text, self)
        # 按钮不接受焦点：点击时不会把键盘焦点从目标窗口拉过来
        btn.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        btn.setCursor(Qt.CursorShape.PointingHandCursor)
        # 主/次层级交给样式表按 kind 属性渲染
        btn.setProperty("kind", "primary" if primary else "secondary")
        btn.clicked.connect(slot)
        return btn

    # -- 只读状态（测试与日志用） ------------------------------------------

    @property
    def mode(self) -> str:
        return self._mode

    @property
    def title_text(self) -> str:
        return self._title.text()

    @property
    def detail_text(self) -> str:
        return self._detail.text()

    @property
    def remaining_ms(self) -> int:
        return self._remaining_ms

    @property
    def countdown_running(self) -> bool:
        return self._timer.isActive()

    def button(self, text: str) -> QPushButton | None:
        """按文字找按钮（测试用）。"""
        for btn in (
            self._keep_btn,
            self._undo_btn,
            self._fine_btn,
            self._save_btn,
            self._back_btn,
        ):
            if btn.text() == text:
                return btn
        return None

    # -- 公共操作 ----------------------------------------------------------

    def show_result(self, text: str, work_area: Rect, timeout_ms: int = DEFAULT_TIMEOUT_MS) -> None:
        """以结果模式显示，并开始 ``timeout_ms`` 毫秒的自动保留倒计时。

        Args:
            text: 主文案（见 ``texts.format_toast_text``）。
            work_area: 目标窗口所在显示器工作区（物理像素），卡片放在它的右下角。
            timeout_ms: 自动保留倒计时，单位：毫秒。
        """
        self._apply_theme()
        self._mode = "result"
        self._area = physical_to_logical_rect(work_area, qt_screens())
        self._timeout_ms = max(1, timeout_ms)
        self._remaining_ms = self._timeout_ms
        self._title.setText(text)
        self._detail.setText(format_countdown(self._remaining_ms))
        self._set_buttons(result=True)
        self._reposition()
        self._elapsed.start()
        self._timer.start()
        self._fade_in()
        self.show()
        self.update()

    def show_fine_tune(self, text: str) -> None:
        """切换到微调模式：倒计时暂停，显示按键说明和“保存 / 返回”按钮。"""
        self._timer.stop()
        self._apply_theme()
        self._mode = "fine_tune"
        self._title.setText(text)
        self._detail.setText(FINE_TUNE_HINT)
        self._set_buttons(result=False)
        self._reposition()
        if not self.isVisible():
            self._fade_in()
        self.show()
        self.update()

    def update_fine_tune(self, text: str) -> None:
        """微调过程中刷新尺寸文字。"""
        if self._mode == "fine_tune":
            self._title.setText(text)

    def close_toast(self) -> None:
        """隐藏卡片并停止倒计时（不发任何信号）。"""
        self._timer.stop()
        self._mode = "hidden"
        self._fade.stop()
        # 复位不透明度：下次弹出时重新淡入，否则会停在上一次的半透明状态
        self.setWindowOpacity(1.0)
        self.hide()

    # -- 内部实现 ----------------------------------------------------------

    def _set_buttons(self, *, result: bool) -> None:
        for btn in (self._keep_btn, self._undo_btn, self._fine_btn):
            btn.setVisible(result)
        for btn in (self._save_btn, self._back_btn):
            btn.setVisible(not result)

    def _reposition(self) -> None:
        self.adjustSize()
        if self._area is None:
            return
        rect = bottom_right_rect(self._area, self.width(), self.height())
        self.move(rect.x, rect.y)

    def _on_tick(self) -> None:
        if self._mode != "result":
            self._timer.stop()
            return
        self._remaining_ms = max(0, self._timeout_ms - int(self._elapsed.elapsed()))
        self._detail.setText(format_countdown(self._remaining_ms))
        self.update()
        if self._remaining_ms <= 0:
            self._timer.stop()
            self.keep_requested.emit(True)

    def _on_undo_clicked(self) -> None:
        """点“撤销”：先同步发信号（业务逻辑不等动画），再闪一下状态条。"""
        self.undo_requested.emit()
        if animations_enabled():
            self._flash_anim.stop()
            self._flash_anim.start()

    def _on_flash(self, value: object) -> None:
        self._flash = float(value)  # type: ignore[arg-type]
        self.update()

    def _fade_in(self) -> None:
        """弹出时 150ms 淡入；关掉动效（或动画没机会跑）时必须保证最终完全可见。"""
        if not animations_enabled():
            self.setWindowOpacity(1.0)
            return
        self._fade.stop()
        self._fade.setStartValue(0.0)
        self._fade.setEndValue(1.0)
        self._fade.start()
        # 兜底：动画被事件循环卡住时也要恢复不透明度，避免卡片“看不见”
        QTimer.singleShot(_FADE_MS + 80, lambda: self.setWindowOpacity(1.0))

    def _apply_theme(self) -> None:
        dark = is_dark_mode()
        colors = card_colors(dark, read_accent_color())
        self._colors = colors
        self._dark = dark
        accent_hover = QColor(colors.accent).lighter(112)
        self.setStyleSheet(
            f"""
            QLabel#title {{ color: {_css(colors.text)}; font-size: 15px; font-weight: 600; }}
            QLabel#detail {{ color: {_css(colors.secondary)}; font-size: 12px; }}
            QPushButton {{
                color: {_css(colors.text)};
                background: {_css(colors.button)};
                border: 1px solid {_css(colors.border)};
                border-radius: 5px;
                padding: 4px 14px;
                font-size: 13px;
            }}
            QPushButton:hover {{ background: {_css(colors.button_hover)}; }}
            QPushButton[kind="primary"] {{
                background: {_css(colors.accent)};
                color: #FFFFFF;
                border-color: {_css(colors.accent)};
            }}
            QPushButton[kind="primary"]:hover {{ background: {_css(accent_hover.name())}; }}
            """
        )

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        colors = self._colors
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        card = QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5)
        path = QPainterPath()
        path.addRoundedRect(card, _RADIUS, _RADIUS)
        painter.setPen(QPen(QColor(colors.border), 1))
        painter.setBrush(QColor(colors.background))
        painter.drawPath(path)

        # 左侧状态强调条：结果 = 强调色，微调 = 琥珀色；点“撤销”时向琥珀色闪一下
        bar_color = (
            QColor(colors.accent) if self._mode != "fine_tune" else QColor(_AMBER[self._dark])
        )
        if self._flash > 0.0:
            bar_color = _lerp(bar_color, QColor(_AMBER[self._dark]), self._flash)
        painter.save()
        painter.setClipPath(path)  # 裁到卡片圆角内，状态条才不会戳出圆角
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(bar_color)
        painter.drawRect(QRectF(card.left(), card.top(), _ACCENT_BAR_WIDTH, card.height()))
        painter.restore()

        # 倒计时细进度条：剩余时间越少越短；微调模式下不画
        if self._mode == "result" and self._timeout_ms > 0:
            frac = max(0.0, min(1.0, self._remaining_ms / self._timeout_ms))
            bar_w = (card.width() - _RADIUS * 2) * frac
            bar = QRectF(card.x() + _RADIUS, card.bottom() - _BAR_HEIGHT - 4, bar_w, _BAR_HEIGHT)
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(QColor(colors.accent))
            painter.drawRoundedRect(bar, _BAR_HEIGHT / 2, _BAR_HEIGHT / 2)
        painter.end()
