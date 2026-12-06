"""结果提示卡片：显示在目标窗口所在显示器工作区的右下角（Fluent 2 浮出卡片）。

两种模式：

- **结果模式**：左侧强调色圆形对勾，右侧标题 ``已适配 1280×860`` + 次要说明
  ``比原来小 23% · 8 秒后自动保留``；按钮行右对齐“撤销（无底）/ 微调（标准）/ 保留（主要）”；
  卡片底边内侧一条 2 px 强调色细线随倒计时缩短，8 秒无操作自动保留。
  鼠标悬停在卡片上时倒计时暂停（和 Windows 通知一致：用户正在看 / 准备点，就别替他做决定）。
- **微调模式**：标题 ``微调中 1280×860`` + 两行键帽说明 + 按钮“返回（标准）/ 保存（主要）”，
  倒计时停止并隐藏。

窗口约束和探测浮层一样：``Qt.Tool``（不进任务栏）+ ``WindowDoesNotAcceptFocus``
（``WS_EX_NOACTIVATE``）+ ``WA_ShowWithoutActivating``：弹出时不抢走目标窗口的焦点，
按钮仍然可以点击（NOACTIVATE 窗口被点击时不会被激活），按钮本身也不接受焦点。

尺寸：卡片本体宽 ``TOAST_WIDTH``（逻辑像素），窗口四周再留出阴影外圈（``shadow_extent``）。
定位时把阴影外圈算进去，保证**卡片本体**距工作区右边 / 下边正好 ``SPACE["lg"]``。
文字宽度超出时卡片自动变宽，绝不截断。
"""

from __future__ import annotations

from PySide6.QtCore import QElapsedTimer, QEvent, QMarginsF, QRectF, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QEnterEvent, QPainter, QPainterPath, QPaintEvent
from PySide6.QtWidgets import (
    QGridLayout,
    QHBoxLayout,
    QPushButton,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)

from wm.types import Rect
from wm.ui import icons
from wm.ui.geometry import bottom_right_rect, physical_to_logical_rect, qt_screens
from wm.ui.texts import (
    FINE_TUNE_HINT,
    FINE_TUNE_KEYS,
    SEP,
    format_countdown,
    split_toast_text,
)
from wm.ui.theme import Theme
from wm.ui.tokens import RADIUS, SIZE, SPACE
from wm.ui.widgets import Button, FlyoutSurface, KeyCaps, ThemeAware, text_label

TOAST_WIDTH = 380  # 卡片本体宽度（逻辑像素，不含阴影外圈）
DEFAULT_TIMEOUT_MS = 8000
# 倒计时刷新：30 帧 / 秒足够让 2 px 细线平滑缩短；只重画底边那一条，开销很小
_TICK_MS = 1000 // 30
_BAR_HEIGHT = SIZE["focus_stroke"]  # 倒计时细线 2 px
_GLYPH_ICON = 12  # 状态圆里的图标尺寸（圆直径 SIZE["icon_card"] = 20）
_GLYPH_STROKE = 2.5  # 小尺寸图标加粗描边，压在强调色上才不发虚


def toast_window_flags() -> Qt.WindowType:
    """提示卡片窗口标志（单独成函数，方便测试断言）。"""
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


class _StatusGlyph(QWidget, ThemeAware):
    """状态圆：强调色实心圆 + ``on_fill`` 色线性图标（结果 = 对勾，微调 = 缩放）。"""

    def __init__(self, icon: str, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setFixedSize(SIZE["icon_card"], SIZE["icon_card"])
        self._icon = icon
        self._theme: Theme | None = None
        self._watch_theme()

    @property
    def icon_name(self) -> str:
        return self._icon

    def set_icon(self, name: str) -> None:
        if name != self._icon:
            self._icon = name
            self.update()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        if self._theme is None:
            return
        a = self._theme.accent
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(a.fill))
        painter.drawEllipse(QRectF(self.rect()))
        pm = icons.pixmap(
            self._icon, a.on_fill, _GLYPH_ICON, dpr=self.devicePixelRatioF(), stroke=_GLYPH_STROKE
        )
        offset = (self.width() - _GLYPH_ICON) / 2
        painter.drawPixmap(QRectF(offset, offset, _GLYPH_ICON, _GLYPH_ICON), pm, QRectF(pm.rect()))
        painter.end()


class ResultToast(FlyoutSurface):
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
        super().__init__(toast_window_flags())
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 结果")

        self._mode = "hidden"  # "hidden" / "result" / "fine_tune"
        self._timeout_ms = DEFAULT_TIMEOUT_MS
        self._remaining_ms = 0
        self._run_base_ms = 0  # 本段计时开始时的剩余毫秒（悬停暂停后从这里续上）
        self._hover_paused = False
        self._summary = ""  # “比原来小 23%”
        self._area: Rect | None = None  # 工作区（逻辑坐标），用于右下角定位
        self._elapsed = QElapsedTimer()
        self._timer = QTimer(self)
        self._timer.setInterval(_TICK_MS)
        self._timer.timeout.connect(self._on_tick)

        # -- 文字列：标题 / 说明（结果模式）/ 键帽说明（微调模式）
        self._glyph = _StatusGlyph("check")
        self._title = text_label("", "section")
        self._detail = text_label("", "caption")
        self._keys = self._build_key_grid()

        texts = QVBoxLayout()
        texts.setContentsMargins(0, 0, 0, 0)
        texts.setSpacing(0)
        texts.addWidget(self._title)
        texts.addWidget(self._detail)
        texts.addWidget(self._keys)

        head = QHBoxLayout()
        head.setContentsMargins(0, 0, 0, 0)
        head.setSpacing(SPACE["md"])
        head.addWidget(self._glyph, 0, Qt.AlignmentFlag.AlignTop)
        head.addLayout(texts, 1)

        # -- 按钮行：右对齐，从左到右层级递增（无底 → 标准 → 主要），主要按钮落在最靠角落处
        self._undo_btn = self._make_button("撤销", "subtle", self.undo_requested.emit)
        self._fine_btn = self._make_button("微调", "standard", self.fine_tune_requested.emit)
        self._keep_btn = self._make_button(
            "保留", "primary", lambda: self.keep_requested.emit(False)
        )
        self._back_btn = self._make_button("返回", "standard", self.back_requested.emit)
        self._save_btn = self._make_button("保存", "primary", self.save_requested.emit)
        buttons = QHBoxLayout()
        buttons.setContentsMargins(0, 0, 0, 0)
        buttons.setSpacing(SPACE["sm"])
        buttons.addStretch(1)
        for btn in self._buttons():
            buttons.addWidget(btn)

        inset = self._surface_insets()
        pad = SPACE["lg"]
        root = QVBoxLayout(self)
        root.setContentsMargins(
            round(inset.left()) + pad,
            round(inset.top()) + pad,
            round(inset.right()) + pad,
            round(inset.bottom()) + pad,
        )
        root.setSpacing(SPACE["lg"])
        root.addLayout(head)
        root.addLayout(buttons)
        # 卡片本体至少 TOAST_WIDTH 宽；内容更宽（长文案、大字体）时由布局撑开，不截断
        self.setMinimumWidth(TOAST_WIDTH + round(inset.left() + inset.right()))
        self._set_mode_widgets(result=True)

    # -- 构造辅助 ----------------------------------------------------------

    def _make_button(self, text: str, variant: str, slot: object) -> Button:
        btn = Button(text, variant, on_click=slot)  # type: ignore[arg-type]
        # 按钮不接受焦点：点击时不会把键盘焦点从目标窗口拉过来
        btn.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        btn.setCursor(Qt.CursorShape.PointingHandCursor)
        return btn

    def _buttons(self) -> tuple[Button, ...]:
        return (self._undo_btn, self._fine_btn, self._keep_btn, self._back_btn, self._save_btn)

    def _build_key_grid(self) -> QWidget:
        """两行键帽说明：每一项是“键帽 + 说明”紧挨在一起，各项按列左对齐。

        为什么不把键帽和说明拆成两列：键帽宽度差很多（``Shift`` vs ``←``），拆开后短键帽的
        说明会离得很远，读起来像两件事。
        """
        host = QWidget()
        grid = QGridLayout(host)
        grid.setContentsMargins(0, SPACE["sm"], 0, 0)  # 和标题隔开一档
        grid.setHorizontalSpacing(SPACE["md"])
        grid.setVerticalSpacing(SPACE["sm"])
        for row, items in enumerate(FINE_TUNE_KEYS):
            for col, (combo, label) in enumerate(items):
                item = QWidget()
                line = QHBoxLayout(item)
                line.setContentsMargins(0, 0, 0, 0)
                line.setSpacing(SPACE["xs"] + SPACE["xxs"])
                caps = KeyCaps(combo)
                caps.setSizePolicy(QSizePolicy.Policy.Fixed, QSizePolicy.Policy.Fixed)
                line.addWidget(caps)
                line.addWidget(text_label(label, "caption"))
                grid.addWidget(item, row, col, Qt.AlignmentFlag.AlignLeft)
        grid.setColumnStretch(grid.columnCount(), 1)
        return host

    def _surface_insets(self) -> QMarginsF:
        """卡片本体相对窗口四边的内缩量（阴影外圈；下边比上边多，因为阴影向下偏移）。"""
        outer = QRectF(self.rect())
        card = self.surface_rect()
        return QMarginsF(
            card.left() - outer.left(),
            card.top() - outer.top(),
            outer.right() - card.right(),
            outer.bottom() - card.bottom(),
        )

    # -- 只读状态（测试与日志用） ------------------------------------------

    @property
    def mode(self) -> str:
        return self._mode

    @property
    def title_text(self) -> str:
        return self._title.text()

    @property
    def detail_text(self) -> str:
        """结果模式：``比原来小 23% · 8 秒后自动保留``；微调模式：按键说明纯文字版。"""
        if self._mode == "fine_tune":
            return FINE_TUNE_HINT
        return self._detail.text()

    @property
    def remaining_ms(self) -> int:
        return self._remaining_ms

    @property
    def countdown_running(self) -> bool:
        return self._timer.isActive()

    @property
    def countdown_fraction(self) -> float:
        """倒计时剩余比例 0–1（细线长度 = 卡片宽 × 比例）；非结果模式为 0。"""
        if self._mode != "result" or self._timeout_ms <= 0:
            return 0.0
        return max(0.0, min(1.0, self._remaining_ms / self._timeout_ms))

    @property
    def key_hints(self) -> QWidget:
        """微调模式的键帽说明区域（测试用）。"""
        return self._keys

    @property
    def glyph_icon(self) -> str:
        return self._glyph.icon_name

    def card_rect(self) -> QRectF:
        """卡片本体在屏幕上的矩形（逻辑坐标，不含阴影外圈）。"""
        # 用静止位置而不是当前位置：入场上浮动画中途读取也得到同一个答案
        x, y = self._rest_pos if self._rest_pos is not None else (self.x(), self.y())
        return self.surface_rect().translated(x, y)

    def countdown_bar_rect(self) -> QRectF | None:
        """倒计时细线在窗口内的矩形（未裁圆角前）；不显示时为 ``None``。"""
        if self._mode != "result":
            return None
        card = self.surface_rect()
        return QRectF(
            card.left(),
            card.bottom() - _BAR_HEIGHT,
            card.width() * self.countdown_fraction,
            _BAR_HEIGHT,
        )

    def button(self, text: str) -> QPushButton | None:
        """按文字找按钮（测试用）。"""
        for btn in self._buttons():
            if btn.text() == text:
                return btn
        return None

    # -- 公共操作 ----------------------------------------------------------

    def show_result(self, text: str, work_area: Rect, timeout_ms: int = DEFAULT_TIMEOUT_MS) -> None:
        """以结果模式显示，并开始 ``timeout_ms`` 毫秒的自动保留倒计时。

        Args:
            text: 主文案（见 ``texts.format_toast_text``），逗号前是标题、后面是补充说明。
            work_area: 目标窗口所在显示器工作区（物理像素），卡片放在它的右下角。
            timeout_ms: 自动保留倒计时，单位：毫秒。
        """
        self._area = physical_to_logical_rect(work_area, qt_screens())
        self._apply_result(text, timeout_ms)
        self._reposition()
        self._hover_paused = False
        self._run_base_ms = self._remaining_ms
        self._elapsed.start()
        self._timer.start()
        self.show_animated()

    def show_fine_tune(self, text: str) -> None:
        """切换到微调模式：倒计时停止并隐藏，显示键帽说明和“返回 / 保存”按钮。"""
        self._timer.stop()
        self._hover_paused = False
        self._apply_fine_tune(text)
        self._reposition()
        if not self.isVisible() or self._fade_hiding:
            self.show_animated()
        else:
            self.update()

    def update_fine_tune(self, text: str) -> None:
        """微调过程中刷新尺寸文字。"""
        if self._mode == "fine_tune":
            self._title.setText(text)

    def close_toast(self) -> None:
        """淡出隐藏卡片并停止倒计时（不发任何信号）。"""
        self._timer.stop()
        self._hover_paused = False
        self._mode = "hidden"
        self.hide_animated()

    # -- 内容切换（图库预览也用） ------------------------------------------

    def _apply_result(self, text: str, timeout_ms: int) -> None:
        head, summary = split_toast_text(text)
        self._mode = "result"
        self._summary = summary
        self._timeout_ms = max(1, timeout_ms)
        self._remaining_ms = self._timeout_ms
        self._title.setText(head)
        self._glyph.set_icon("check")
        self._refresh_detail()
        self._set_mode_widgets(result=True)
        self.setAccessibleDescription(self._detail.text())

    def _apply_fine_tune(self, text: str) -> None:
        self._mode = "fine_tune"
        self._title.setText(text)
        self._glyph.set_icon("resize")
        self._set_mode_widgets(result=False)
        self.setAccessibleDescription(FINE_TUNE_HINT)

    def _refresh_detail(self) -> None:
        parts = [p for p in (self._summary, format_countdown(self._remaining_ms)) if p]
        text = SEP.join(parts)
        if text != self._detail.text():
            self._detail.setText(text)

    def _set_mode_widgets(self, *, result: bool) -> None:
        self._detail.setVisible(result)
        self._keys.setVisible(not result)
        for btn in (self._undo_btn, self._fine_btn, self._keep_btn):
            btn.setVisible(result)
        for btn in (self._back_btn, self._save_btn):
            btn.setVisible(not result)
        self.update()

    def _reposition(self) -> None:
        """按内容重算尺寸，并让**卡片本体**距工作区右边 / 下边 ``SPACE["lg"]``。"""
        self.adjustSize()
        if self._area is None:
            return
        inset = self._surface_insets()
        card_w = round(self.width() - inset.left() - inset.right())
        card_h = round(self.height() - inset.top() - inset.bottom())
        card = bottom_right_rect(self._area, card_w, card_h, SPACE["lg"])
        self.move(card.x - round(inset.left()), card.y - round(inset.top()))
        self._rest_pos = (self.x(), self.y())  # 入场动画的终点（show_animated 也会重新记录）

    # -- 倒计时 ------------------------------------------------------------

    def _on_tick(self) -> None:
        if self._mode != "result":
            self._timer.stop()
            return
        self._remaining_ms = max(0, self._run_base_ms - int(self._elapsed.elapsed()))
        self._refresh_detail()
        self._update_bar()
        if self._remaining_ms <= 0:
            self._timer.stop()
            self.keep_requested.emit(True)

    def _update_bar(self) -> None:
        """只重画底边那一条（圆角区域也包含在内）。"""
        card = self.surface_rect()
        r = RADIUS["flyout"]
        self.update(
            card.adjusted(0, card.height() - r - _BAR_HEIGHT, 0, 0)
            .toAlignedRect()
            .adjusted(-1, -1, 1, 1)
        )

    def enterEvent(self, event: QEnterEvent) -> None:  # noqa: N802 - Qt 命名
        """鼠标移入卡片：暂停自动保留倒计时。"""
        if self._mode == "result" and self._timer.isActive():
            self._timer.stop()
            self._hover_paused = True
        super().enterEvent(event)

    def leaveEvent(self, event: QEvent) -> None:  # noqa: N802 - Qt 命名
        """鼠标移出：从暂停处继续倒计时。"""
        if self._hover_paused and self._mode == "result":
            self._hover_paused = False
            self._run_base_ms = self._remaining_ms
            self._elapsed.start()
            self._timer.start()
        super().leaveEvent(event)

    # -- 绘制 --------------------------------------------------------------

    def paint_content(self, painter: QPainter, card: QRectF) -> None:
        """底边内侧的倒计时细线：从左往右缩短，裁剪在卡片圆角之内。"""
        bar = self.countdown_bar_rect()
        if bar is None or bar.width() <= 0:
            return
        r = float(RADIUS["flyout"])
        clip = QPainterPath()
        clip.addRoundedRect(card, r, r)
        painter.save()
        painter.setClipPath(clip)
        painter.fillRect(bar, QColor(self._theme.accent.fill))
        painter.restore()


def preview_toast(mode: str, *, fraction: float = 0.62) -> ResultToast:
    """图库用：构造一张“摆好样子”的卡片（不定位、不计时、不显示）。

    Args:
        mode: ``"result"`` 或 ``"fine_tune"``。
        fraction: 结果模式下倒计时剩余比例（让截图里能看到细线缩短了一截）。
    """
    toast = ResultToast()
    if mode == "fine_tune":
        toast._apply_fine_tune("微调中 1280×860")  # noqa: SLF001 - 同模块
    else:
        toast._apply_result("已适配 1280×860，比原来小 23%", DEFAULT_TIMEOUT_MS)  # noqa: SLF001
        toast._remaining_ms = round(DEFAULT_TIMEOUT_MS * fraction)  # noqa: SLF001
        toast._refresh_detail()  # noqa: SLF001
    toast.adjustSize()
    return toast


__all__ = [
    "DEFAULT_TIMEOUT_MS",
    "TOAST_WIDTH",
    "ResultToast",
    "preview_toast",
    "toast_window_flags",
]
