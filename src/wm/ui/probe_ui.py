"""把探测浮层和结果提示卡片包装成一个对象，``ProbeFlow`` 只和它打交道。

窗口部件在第一次真正要显示时才创建：``AppController`` 可能在还没有
``QApplication`` 的情况下被构造（例如单元测试），提前创建 ``QWidget`` 会直接崩溃。
"""

from __future__ import annotations

from PySide6.QtCore import QObject, Signal

from wm.types import Rect
from wm.ui.overlay import ProbeOverlay
from wm.ui.texts import format_fine_tune_text, format_progress_text
from wm.ui.toast import DEFAULT_TIMEOUT_MS, ResultToast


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
            self._overlay = ProbeOverlay()
        return self._overlay

    def _ensure_toast(self) -> ResultToast:
        if self._toast is None:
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
            self._overlay.hide()

    # -- 结果与微调 --------------------------------------------------------

    def show_result(self, text: str, work_area: Rect, timeout_ms: int = DEFAULT_TIMEOUT_MS) -> None:
        """显示结果提示卡片（只会有一张：重复调用会复用同一个窗口，倒计时重新开始）。"""
        self._ensure_toast().show_result(text, work_area, timeout_ms)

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
            self._overlay.hide()

    def close_all(self) -> None:
        """退出程序前关闭全部界面。"""
        self.close_result()
        self.hide_progress()
