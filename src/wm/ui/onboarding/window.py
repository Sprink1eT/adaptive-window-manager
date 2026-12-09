"""首次使用引导窗口：四张卡 + 循环 Demo。

交互：左右方向键 / 点圆点 / 上一步下一步翻页；Esc 或右上“跳过”随时结束；最后一张按钮是“开始使用”。
结束（跳过、开始使用、直接点右上角关闭）都发 ``completed``，由调用方负责持久化“已看过”；
应用退出时用 ``shutdown()`` 静默关闭，不发信号（用户没看完不该被记成已完成）。
"""

from __future__ import annotations

from collections.abc import Callable, Mapping

from PySide6.QtCore import QRectF, QSize, Qt, Signal
from PySide6.QtGui import (
    QAccessible,
    QAccessibleEvent,
    QCloseEvent,
    QGuiApplication,
    QKeySequence,
    QPainter,
    QPaintEvent,
    QPen,
    QShortcut,
)
from PySide6.QtWidgets import QAbstractButton, QHBoxLayout, QLabel, QVBoxLayout, QWidget

from wm.ui.onboarding import content as ct
from wm.ui.onboarding.demo_paint import qcolor
from wm.ui.onboarding.demos import DemoCanvas
from wm.ui.theme import Theme
from wm.ui.tokens import SIZE, SPACE
from wm.ui.widgets import Button, KeyCaps, text_label
from wm.ui.widgets.a11y import CHECKED_STATE, notify_state_changed
from wm.ui.widgets.base import ThemeAware
from wm.ui.widgets.window import FluentWindow

WINDOW_SIZE = QSize(680, 700)  # 理想大小
MIN_SIZE = QSize(560, 540)  # 小屏（如 1366×768 @125%）也要放得下
_SCREEN_FILL = 0.92  # 初始大小最多占可用区域的比例
_MAX_KEY_ROWS = max(len(card.keys) for card in ct.CARDS)
_DOT_SIZE = SIZE["control_h_compact"]  # 圆点按钮的可点击区域（视觉上的点更小）
_DOT_RADIUS_RATIO = 0.2  # 圆点半径占点击区域的比例
_ACTIVE_STRETCH = 2.2  # 当前页的圆点被拉成胶囊：宽度是普通点的这么多倍


class _Dot(QAbstractButton, ThemeAware):
    """底部的一个圆点：可 Tab 聚焦、可点击，读屏器读到“第 N 步：标题”。"""

    def __init__(self, index: int, parent: QWidget) -> None:
        super().__init__(parent)
        self.index = index
        self.setObjectName("OnboardingDot")
        self.setCheckable(True)
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setAccessibleName(ct.dot_name(index))
        self.setFixedSize(_DOT_SIZE, _DOT_SIZE)
        self._theme: Theme | None = None
        self._watch_theme()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        if self._theme is None:
            return
        t, painter = self._theme, QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        radius = self.width() * _DOT_RADIUS_RATIO
        width = radius * 2 * (_ACTIVE_STRETCH if self.isChecked() else 1.0)
        rect = QRectF(self.width() / 2 - width / 2, self.height() / 2 - radius, width, radius * 2)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(qcolor(t.accent.fill if self.isChecked() else t.p.text_tertiary))
        painter.drawRoundedRect(rect, radius, radius)
        if self.hasFocus():  # 键盘焦点环
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.setPen(QPen(qcolor(t.accent.text), SIZE["focus_stroke"]))
            painter.drawRoundedRect(rect.adjusted(-3, -3, 3, 3), radius + 3, radius + 3)
        painter.end()


class PageDots(QWidget):
    """一排圆点，点哪个跳哪页。"""

    selected = Signal(int)

    def __init__(self, count: int, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        layout = QHBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(0)
        self._dots = [_Dot(i, self) for i in range(count)]
        for dot in self._dots:
            dot.clicked.connect(lambda _=False, i=dot.index: self._on_dot_clicked(i))
            layout.addWidget(dot)

    def _on_dot_clicked(self, index: int) -> None:
        self.selected.emit(index)
        # 点当前页的圆点时 Qt 会把它切成未选中，而翻页逻辑因页号没变提前返回，这里补回选中态
        self.set_current(index)

    def set_current(self, index: int) -> None:
        for dot in self._dots:
            on = dot.index == index
            if dot.isChecked() != on:
                dot.setChecked(on)
                dot.update()
                notify_state_changed(dot, CHECKED_STATE)

    @property
    def dots(self) -> list[_Dot]:
        return self._dots


class OnboardingWindow(FluentWindow):
    """引导窗口。``hotkeys`` 每次翻页时调用，保证显示的永远是用户当前实际的快捷键。"""

    completed = Signal()

    def __init__(
        self,
        hotkeys: Callable[[], Mapping[str, str]],
        *,
        animated: bool = True,
        page: int = 0,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("OnboardingWindow")
        self.setWindowTitle(ct.WINDOW_TITLE)
        self.setAccessibleName(ct.WINDOW_TITLE)
        self.setMinimumSize(MIN_SIZE)
        self.resize(self._initial_size())
        self._hotkeys = hotkeys
        self._finished = False
        self._page = -1
        self._build(animated)
        for key, slot in (
            (Qt.Key.Key_Escape, self.skip),
            (Qt.Key.Key_Left, self.go_back),
            (Qt.Key.Key_Right, self.go_forward),
        ):
            QShortcut(QKeySequence(key), self, slot)
        self.set_page(page)
        self._center_on_screen()

    # -- 构造 -----------------------------------------------------------------

    def _build(self, animated: bool) -> None:
        self._step = text_label("", "caption")
        self._step.setObjectName("OnboardingStep")
        self._skip_btn = Button(ct.BTN_SKIP, "subtle", on_click=self.skip)
        self._skip_btn.setObjectName("OnboardingSkip")
        head = QHBoxLayout()
        head.addWidget(self._step, 1)
        head.addWidget(self._skip_btn)

        self._title = text_label("", "title", wrap=True)
        self._title.setObjectName("OnboardingTitle")
        self._desc = text_label("", "secondary", wrap=True)
        self._desc.setObjectName("OnboardingDescription")
        self._canvas = DemoCanvas(animated=animated)
        self._key_rows = [_KeyRow(self) for _ in range(_MAX_KEY_ROWS)]

        self._back_btn = Button(ct.BTN_BACK, on_click=self.go_back)
        self._back_btn.setObjectName("OnboardingBack")
        self._next_btn = Button(ct.BTN_NEXT, "primary", on_click=self.go_next)
        self._next_btn.setObjectName("OnboardingNext")
        self._dots = PageDots(ct.CARD_COUNT)
        self._dots.selected.connect(self.set_page)
        foot = QHBoxLayout()
        foot.addWidget(self._back_btn)
        foot.addStretch(1)
        foot.addWidget(self._dots)
        foot.addStretch(1)
        foot.addWidget(self._next_btn)

        root = QVBoxLayout(self)
        margin = SPACE["xl"]
        root.setContentsMargins(margin, SPACE["lg"], margin, margin)
        root.setSpacing(SPACE["md"])
        root.addLayout(head)
        for widget in (self._title, self._desc, *self._key_rows):
            root.addWidget(widget)
        root.addWidget(self._canvas, 1)
        root.addLayout(foot)

    def _initial_size(self) -> QSize:
        """理想大小，但不超过当前屏幕可用区域（逻辑像素，已扣除任务栏）。"""
        screen = QGuiApplication.primaryScreen()
        if screen is None:
            return WINDOW_SIZE
        avail = screen.availableGeometry()
        return QSize(
            max(MIN_SIZE.width(), min(WINDOW_SIZE.width(), int(avail.width() * _SCREEN_FILL))),
            max(MIN_SIZE.height(), min(WINDOW_SIZE.height(), int(avail.height() * _SCREEN_FILL))),
        )

    def _center_on_screen(self) -> None:
        screen = QGuiApplication.primaryScreen()
        if screen is not None:
            self.move(screen.availableGeometry().center() - self.rect().center())

    # -- 翻页 -----------------------------------------------------------------

    @property
    def page(self) -> int:
        return self._page

    @property
    def canvas(self) -> DemoCanvas:
        return self._canvas

    def set_page(self, index: int) -> None:
        index = max(0, min(ct.CARD_COUNT - 1, index))
        if index == self._page:
            return
        self._page = index
        self._render_page()
        self._announce()

    def go_next(self) -> None:
        if self._page >= ct.CARD_COUNT - 1:
            self.finish()
        else:
            self.set_page(self._page + 1)

    def go_forward(self) -> None:
        """右方向键：翻到下一页；末页停留，只有按钮 / 回车才算“开始使用”。"""
        if self._page < ct.CARD_COUNT - 1:
            self.set_page(self._page + 1)

    def go_back(self) -> None:
        self.set_page(self._page - 1)

    def refresh_hotkeys(self) -> None:
        """设置里改了快捷键后刷新当前页显示。"""
        self._render_keys()

    def _render_page(self) -> None:
        card = ct.CARDS[self._page]
        self._step.setText(ct.step_text(self._page))
        self._title.setText(card.title)
        self._desc.setText(card.description)
        self._canvas.setAccessibleName(card.demo_name)
        self._canvas.setAccessibleDescription(card.demo_description)
        self._canvas.set_kind(card.kind)
        self._render_keys()
        last = self._page == ct.CARD_COUNT - 1
        self._next_btn.setText(ct.BTN_START if last else ct.BTN_NEXT)
        self._back_btn.setEnabled(self._page > 0)
        self._dots.set_current(self._page)

    def _render_keys(self) -> None:
        bound = self._hotkeys()
        entries = [(bound.get(name, ""), label) for name, label in ct.CARDS[self._page].keys]
        entries = [(combo, label) for combo, label in entries if combo]
        for i, row in enumerate(self._key_rows):
            row.setVisible(i < len(entries))
            if i < len(entries):
                row.set_entry(*entries[i])

    def _announce(self) -> None:
        """翻页后通知读屏器：标题 / Demo 描述变了（否则只会读到旧内容）。"""
        for widget, kind in (
            (self._title, QAccessible.Event.NameChanged),
            (self._canvas, QAccessible.Event.NameChanged),
            (self._canvas, QAccessible.Event.DescriptionChanged),
        ):
            QAccessible.updateAccessibility(QAccessibleEvent(widget, kind))

    # -- 结束 -----------------------------------------------------------------

    def skip(self) -> None:
        self.finish()

    def finish(self) -> None:
        """跳过或开始使用：停动画、通知调用方记录“已完成”，然后关闭。"""
        if self._finished:
            return
        self._finished = True
        self._canvas.stop()
        self.completed.emit()
        self.close()

    def shutdown(self) -> None:
        """应用退出：静默关闭，不记为完成。"""
        self._finished = True
        self._canvas.stop()
        self.close()

    def closeEvent(self, event: QCloseEvent) -> None:  # noqa: N802
        if not self._finished:  # 点右上角 × 等同跳过，免得每次启动都弹
            self._finished = True
            self._canvas.stop()
            self.completed.emit()
        super().closeEvent(event)


class _KeyRow(QWidget):
    """“[键帽] 说明文字”一行。"""

    def __init__(self, parent: QWidget) -> None:
        super().__init__(parent)
        self.setObjectName("OnboardingKeyRow")
        layout = QHBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(SPACE["md"])
        self._caps = KeyCaps("")
        self._label = QLabel("")
        self._label.setProperty("role", "secondary")
        layout.addWidget(self._caps)
        layout.addWidget(self._label, 1)
        self.setAccessibleName("")

    @property
    def combo(self) -> str:
        return self._caps.combo

    def set_entry(self, combo: str, label: str) -> None:
        self._caps.set_combo(combo)
        self._label.setText(label)
        self.setAccessibleName(f"{label}：{combo}")


def gallery_screens() -> dict[str, Callable[[], QWidget]]:
    """图库：四张卡的静态关键帧（不订阅帧时钟，亮 / 暗主题都能离屏渲染）。"""
    from wm.settings import DEFAULT_HOTKEYS

    def build(index: int) -> Callable[[], QWidget]:
        def make() -> QWidget:
            return OnboardingWindow(lambda: DEFAULT_HOTKEYS, animated=False, page=index)

        return make

    return {f"onboarding-card-{i + 1}": build(i) for i in range(ct.CARD_COUNT)}
