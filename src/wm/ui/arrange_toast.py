"""排布结果提示卡片：应用候选排布后弹出的右下角卡片。

复用 ``wm.ui.toast.ResultToast`` 的全部约定——右下角定位、8 秒自动保留倒计时（底边 2 px
强调色细线）、悬停暂停、不抢焦点、不进任务栏——只把按钮行从“撤销 / 微调 / 保留”换成
“撤销 / 为什么 / 保留”：排布是一次性应用，没有微调环节；“为什么”用来回看求解器的解释。

文案里不带逗号，所以 ``split_toast_text`` 整段当标题，补充说明就是倒计时文字。
"""

from __future__ import annotations

from PySide6.QtCore import QSize, Qt, Signal
from PySide6.QtGui import QColor, QPainter, QPaintEvent
from PySide6.QtWidgets import QHBoxLayout, QVBoxLayout, QWidget

from wm.types import Rect
from wm.ui.theme import Theme
from wm.ui.toast import DEFAULT_TIMEOUT_MS, ResultToast
from wm.ui.tokens import SPACE
from wm.ui.widgets import Button, ThemeAware

WHY_LABEL = "为什么"
UNDO_LABEL = "撤销"
KEEP_LABEL = "保留"
FINE_TUNE_LABEL = "微调"


def format_arranged_text(count: int) -> str:
    """结果卡片主文案：``已排布 4 个窗口``。"""
    return f"已排布 {count} 个窗口"


class ArrangeToast(ResultToast):
    """排布结果卡片。

    Signals:
        keep_requested (bool): 点“保留”（``False``）或倒计时结束（``True``）。
        undo_requested (): 点“撤销”。
        why_requested (): 点“为什么”（由调用方决定怎么解释，例如重新打开预览的“为什么”面板）。
    """

    why_requested = Signal()

    def __init__(self) -> None:
        super().__init__()
        self._why_btn = self._make_button(WHY_LABEL, "standard", self.why_requested.emit)
        row = self._button_row()
        index = row.indexOf(self._keep_btn)  # 插到“保留”之前，保持层级递增
        row.insertWidget(index if index >= 0 else row.count(), self._why_btn)
        self._set_mode_widgets(result=True)
        self.setWindowTitle("自适应窗口管理器 - 排布结果")

    def _button_row(self) -> QHBoxLayout:
        """父类布局里的按钮行（``head`` 之后的第一行）。"""
        root = self.layout()
        assert isinstance(root, QVBoxLayout)
        item = root.itemAt(1)
        assert item is not None
        row = item.layout()
        assert isinstance(row, QHBoxLayout)
        return row

    def _buttons(self) -> tuple[Button, ...]:
        """按钮清单：把“微调”换成“为什么”（父类构造期间还没有“为什么”按钮）。"""
        why = getattr(self, "_why_btn", None)
        if why is None:
            return super()._buttons()
        return (self._undo_btn, why, self._keep_btn, self._back_btn, self._save_btn)

    def _set_mode_widgets(self, *, result: bool) -> None:
        super()._set_mode_widgets(result=result)
        self._fine_btn.setVisible(False)  # 排布结果没有微调
        why = getattr(self, "_why_btn", None)
        if why is not None:
            why.setVisible(result)

    def show_arranged(
        self, count: int, work_area: Rect, timeout_ms: int = DEFAULT_TIMEOUT_MS
    ) -> None:
        """显示“已排布 N 个窗口”，并开始 ``timeout_ms`` 毫秒的自动保留倒计时。"""
        self.show_result(format_arranged_text(count), work_area, timeout_ms)


class _ToastCanvas(QWidget, ThemeAware):
    """图库用底板：纯色 ``window``，让卡片在截图里有一个中性背景。"""

    def __init__(self, size: QSize) -> None:
        super().__init__()
        self.setFixedSize(size)
        self._theme: Theme | None = None
        self._watch_theme()

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        if self._theme is None:
            return
        painter = QPainter(self)
        painter.fillRect(self.rect(), QColor(self._theme.p.window))
        painter.end()


def preview_arrange_toast(count: int = 4, *, fraction: float = 0.62) -> QWidget:
    """图库用：构造一张“摆好样子”的排布结果卡片（不定位、不计时、不显示）。"""
    toast = ArrangeToast()
    toast._apply_result(format_arranged_text(count), DEFAULT_TIMEOUT_MS)  # noqa: SLF001 - 子类
    toast._remaining_ms = round(DEFAULT_TIMEOUT_MS * fraction)  # noqa: SLF001 - 子类
    toast._refresh_detail()  # noqa: SLF001 - 子类
    toast.adjustSize()
    pad = SPACE["sm"]
    canvas = _ToastCanvas(QSize(toast.width() + pad * 2, toast.height() + pad * 2))
    toast.setParent(canvas, Qt.WindowType.Widget)
    toast.move(pad, pad)
    toast.show()
    return canvas


__all__ = [
    "KEEP_LABEL",
    "UNDO_LABEL",
    "WHY_LABEL",
    "ArrangeToast",
    "format_arranged_text",
    "preview_arrange_toast",
]
