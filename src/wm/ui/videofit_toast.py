"""视频黑边提示卡片：检测到持续黑边时右下角弹出，一键适配或忽略。

复用 ``ResultToast`` 的全部约定（右下角、倒计时细线、悬停暂停、不抢焦点）。按钮行只留两个：
“忽略”（原“撤销”位）和“适配”（原“保留”位，主要按钮）。倒计时结束等同忽略。
"""

from __future__ import annotations

from PySide6.QtCore import Signal

from wm.types import Rect
from wm.ui.toast import ResultToast
from wm.ui.widgets import Button

IGNORE_LABEL = "忽略"
FIT_LABEL = "适配"
HINT_TIMEOUT_MS = 10_000


def format_hint_text(ratio: float, saving: float) -> str:
    """``检测到视频黑边，适配为 16:9 可省约 23% 面积``：逗号前是标题，后面是补充说明。"""
    return f"检测到视频黑边，适配为 {ratio:.2f}:1 可省约 {round(saving * 100)}% 面积"


class VideoFitToast(ResultToast):
    """黑边提示卡片。

    Signals:
        fit_requested (): 点“适配”。
        ignored (): 点“忽略”或倒计时结束。
    """

    fit_requested = Signal()
    ignored = Signal()

    def __init__(self) -> None:
        super().__init__()
        self.setWindowTitle("自适应窗口管理器 - 视频黑边")
        self._undo_btn.setText(IGNORE_LABEL)
        self._keep_btn.setText(FIT_LABEL)
        self.undo_requested.connect(self._on_ignore)
        self.keep_requested.connect(self._on_keep)
        self._decided = False

    def _buttons(self) -> tuple[Button, ...]:
        return (self._undo_btn, self._keep_btn, self._back_btn, self._save_btn)

    def _set_mode_widgets(self, *, result: bool) -> None:
        super()._set_mode_widgets(result=result)
        self._fine_btn.setVisible(False)

    def show_hint(self, ratio: float, saving: float, work_area: Rect) -> None:
        self._decided = False
        self.show_result(format_hint_text(ratio, saving), work_area, HINT_TIMEOUT_MS)
        self._glyph.set_icon("resize")

    def _on_ignore(self) -> None:
        if self._decided:
            return
        self._decided = True
        self.close_toast()
        self.ignored.emit()

    def _on_keep(self, timed_out: bool) -> None:
        if self._decided:
            return
        self._decided = True
        self.close_toast()
        if timed_out:
            self.ignored.emit()
        else:
            self.fit_requested.emit()
