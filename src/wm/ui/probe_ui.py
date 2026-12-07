"""把探测浮层和结果提示卡片包装成一个对象，``ProbeFlow`` 只和它打交道。

窗口部件在第一次真正要显示时才创建：``AppController`` 可能在还没有
``QApplication`` 的情况下被构造（例如单元测试），提前创建 ``QWidget`` 会直接崩溃。
"""

from __future__ import annotations

from collections.abc import Callable
from typing import TYPE_CHECKING

from PySide6.QtCore import QObject, QRect, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QColor, QPainter, QPaintEvent, QPen
from PySide6.QtWidgets import QWidget

from wm.types import Rect
from wm.ui.texts import DEFAULT_TIMEOUT_MS, format_fine_tune_text, format_progress_text
from wm.ui.theme import Theme
from wm.ui.tokens import RADIUS, SIZE, SPACE, TYPE
from wm.ui.widgets import ThemeAware

if TYPE_CHECKING:
    from wm.ui.overlay import ProbeOverlay
    from wm.ui.toast import ResultToast


class ProbeUi(QObject):
    """探测相关界面的总开关。

    Signals（都在主线程发出，转发自提示卡片）:
        keep_requested (bool): 保留；参数表示是否为倒计时自动保留。
        undo_requested (): 撤销。
        fine_tune_requested (): 进入微调。
        save_requested (): 微调模式下点“保存”。
        back_requested (): 微调模式下点“返回”。
    """

    keep_requested = Signal(bool)
    undo_requested = Signal()
    fine_tune_requested = Signal()
    save_requested = Signal()
    back_requested = Signal()

    def __init__(self, parent: QObject | None = None) -> None:
        super().__init__(parent)
        self._overlay: ProbeOverlay | None = None
        self._toast: ResultToast | None = None

    @property
    def overlay(self) -> ProbeOverlay | None:
        """已创建的浮层（未创建时为 ``None``）。"""
        return self._overlay

    @property
    def toast(self) -> ResultToast | None:
        """已创建的提示卡片（未创建时为 ``None``）。"""
        return self._toast

    def _ensure_overlay(self) -> ProbeOverlay:
        if self._overlay is None:
            from wm.ui.overlay import ProbeOverlay

            self._overlay = ProbeOverlay()
        return self._overlay

    def _ensure_toast(self) -> ResultToast:
        if self._toast is None:
            from wm.ui.toast import ResultToast

            toast = ResultToast()
            toast.keep_requested.connect(self.keep_requested.emit)
            toast.undo_requested.connect(self.undo_requested.emit)
            toast.fine_tune_requested.connect(self.fine_tune_requested.emit)
            toast.save_requested.connect(self.save_requested.emit)
            toast.back_requested.connect(self.back_requested.emit)
            self._toast = toast
        return self._toast

    # -- 探测进度 ----------------------------------------------------------

    def show_progress(self, rect: Rect, step: int) -> None:
        """显示 / 刷新探测浮层（``rect`` 为物理像素，``step`` 为 0 表示还没开始第一步）。"""
        self._ensure_overlay().show_target(rect, format_progress_text(step, rect))

    def hide_progress(self) -> None:
        """隐藏浮层（探测进度浮层和微调边框是同一个窗口）。"""
        if self._overlay is not None:
            self._overlay.hide_animated()

    # -- 结果与微调 --------------------------------------------------------

    def show_result(self, text: str, work_area: Rect, timeout_ms: int = DEFAULT_TIMEOUT_MS) -> None:
        """显示结果提示卡片（只会有一张：重复调用会复用同一个窗口，倒计时重新开始）。"""
        toast = self._ensure_toast()
        toast.show_result(text, work_area, timeout_ms)
        overlay = self._overlay
        if overlay is not None and overlay.isVisible():
            overlay.finish_pulse()

    def show_fine_tune(self, rect: Rect) -> None:
        """进入微调：卡片切到微调模式，窗口外画边框（不带进度卡片）。"""
        self._ensure_toast().show_fine_tune(format_fine_tune_text(rect))
        self._ensure_overlay().show_target(rect, None)

    def update_fine_tune(self, rect: Rect) -> None:
        """微调每一步后刷新尺寸文字和边框位置。"""
        if self._toast is not None:
            self._toast.update_fine_tune(format_fine_tune_text(rect))
        if self._overlay is not None and self._overlay.isVisible():
            self._overlay.show_target(rect, None)

    def close_result(self) -> None:
        """关闭提示卡片和微调边框。"""
        if self._toast is not None:
            self._toast.close_toast()
        if self._overlay is not None:
            self._overlay.hide_animated()

    def close_all(self) -> None:
        """退出程序前关闭全部界面。"""
        self.close_result()
        self.hide_progress()


# ---------------------------------------------------------------------------
# 图库（scripts/ui_gallery.py）：离线渲染，不建真实浮层窗口、不依赖 Windows
# ---------------------------------------------------------------------------


class _PreviewCanvas(QWidget, ThemeAware):
    """图库画布：画 ``window`` 底色；可选画一个模拟的“被测窗口”并叠上浮层效果。"""

    def __init__(
        self,
        size: QSize,
        *,
        target: QRect | None = None,
        caption: str | None = None,
        fine_tune: bool = False,
    ) -> None:
        super().__init__()
        self.setFixedSize(size)
        self._target = target
        self._caption = caption
        self._fine_tune = fine_tune
        self._theme: Theme | None = None
        self._watch_theme()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        t = self._theme
        if t is None:
            return
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.fillRect(self.rect(), QColor(t.p.window))
        if self._target is not None:
            self._paint_mock_window(painter, QRectF(self._target), t)
            if self._caption is not None or self._fine_tune:
                from wm.ui.overlay import ProbeOverlay

                ProbeOverlay.render_preview(
                    painter,
                    self._target,
                    self._caption,
                    self.rect(),
                    size_text=("1280", "860") if self._fine_tune else None,
                    theme=t,
                )
        painter.end()

    @staticmethod
    def _paint_mock_window(painter: QPainter, rect: QRectF, t: Theme) -> None:
        """模拟被测窗口：卡片底 + 标题栏 + 几行骨架条（只用主题色）。"""
        p = t.p
        r = float(RADIUS["window"])
        painter.save()
        painter.setPen(QPen(QColor(p.card_stroke), SIZE["stroke"]))
        painter.setBrush(QColor(p.control_active))
        painter.drawRoundedRect(rect.adjusted(0.5, 0.5, -0.5, -0.5), r, r)
        bar_h = SIZE["control_h"]
        painter.setPen(QColor(p.text_secondary))
        font = painter.font()
        font.setPixelSize(TYPE["caption"].size)
        painter.setFont(font)
        painter.drawText(
            QRectF(rect.left() + SPACE["md"], rect.top(), rect.width(), bar_h),
            Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft,
            "被测窗口",
        )
        painter.fillRect(
            QRectF(rect.left(), rect.top() + bar_h, rect.width(), SIZE["stroke"]), QColor(p.divider)
        )
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(p.divider))
        y = rect.top() + bar_h + SPACE["lg"]
        widths = (0.62, 0.84, 0.48, 0.76, 0.55)
        for frac in widths:
            if y + SPACE["md"] > rect.bottom() - SPACE["lg"]:
                break
            line = QRectF(
                rect.left() + SPACE["lg"], y, (rect.width() - SPACE["xxl"]) * frac, SPACE["sm"]
            )
            painter.drawRoundedRect(line, SPACE["xs"], SPACE["xs"])
            y += SPACE["lg"] + SPACE["xs"]
        painter.restore()


def _toast_screen(mode: str) -> QWidget:
    from wm.ui.toast import preview_toast

    toast = preview_toast(mode)
    pad = SPACE["sm"]
    canvas = _PreviewCanvas(QSize(toast.width() + pad * 2, toast.height() + pad * 2))
    toast.setParent(canvas, Qt.WindowType.Widget)
    toast.move(pad, pad)
    toast.show()
    return canvas


def _overlay_screen(fine_tune: bool) -> QWidget:
    target = QRect(160, 136, 480, 320)
    caption = None if fine_tune else "正在测量 · 第 3 步 · 1280×860 · Esc 取消"
    return _PreviewCanvas(QSize(800, 540), target=target, caption=caption, fine_tune=fine_tune)


def gallery_screens() -> dict[str, Callable[[], QWidget]]:
    """图库渲染器：结果卡片 / 微调卡片 / 探测浮层 / 微调浮层（全部假数据）。"""
    return {
        "toast-result": lambda: _toast_screen("result"),
        "toast-finetune": lambda: _toast_screen("fine_tune"),
        "overlay-probing": lambda: _overlay_screen(False),
        "overlay-finetune": lambda: _overlay_screen(True),
    }
