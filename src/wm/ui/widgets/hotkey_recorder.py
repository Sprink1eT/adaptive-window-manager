"""安全地暂挂全局热键并采集单个组合。"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import Qt, Signal
from PySide6.QtGui import QFocusEvent, QHideEvent, QKeyEvent, QKeySequence
from PySide6.QtWidgets import QKeySequenceEdit, QLineEdit

from wm.ui.widgets.a11y import CHECKED_STATE, notify_state_changed


class HotkeyRecorder(QKeySequenceEdit):
    """录制期间持有暂挂，所有退出路径都释放。"""

    recordingEnded = Signal()  # noqa: N815
    cancelled = Signal()
    sequenceCaptured = Signal()  # noqa: N815

    def __init__(self, action: str, title: str) -> None:
        super().__init__()
        self.setObjectName(f"hotkey.recorder.{action}")
        self.setAccessibleName(f"录制{title}快捷键")
        line_edit = self.findChild(QLineEdit)
        if line_edit is not None:
            line_edit.setAccessibleName(f"录制{title}快捷键输入")
            line_edit.setObjectName(f"hotkey.recorder_input.{action}")
        self.setMaximumSequenceLength(1)
        self._suspend: Callable[[], None] = lambda: None
        self._resume: Callable[[], list[str]] = lambda: []
        self._report: Callable[[str], None] = lambda _message: None
        self._recording = False
        self._resume_failed = False
        self.handling_key = False
        self._original = QKeySequence()

    def configure(
        self,
        suspend: Callable[[], None],
        resume: Callable[[], list[str]],
        report: Callable[[str], None],
    ) -> None:
        self._suspend, self._resume, self._report = suspend, resume, report

    def start(self) -> bool:
        if self._recording:
            return True
        self._original = self.keySequence()
        self._resume_failed = False
        self._recording = True
        try:
            self._suspend()
        except Exception:
            self.finish(cancel=True)
            self._report("无法开始录制，快捷键可能未完全恢复")
            return False
        notify_state_changed(self, CHECKED_STATE)
        return True

    def finish(self, *, cancel: bool = False) -> None:
        if not self._recording:
            return
        self._recording = False
        self.handling_key = True
        try:
            if cancel:
                self.setKeySequence(self._original)
                self.cancelled.emit()
        finally:
            try:
                failed = self._resume()
                if failed:
                    self._resume_failed = True
                    self._report("恢复快捷键失败：" + "、".join(failed))
            except Exception:
                self._resume_failed = True
                self._report("恢复快捷键失败，请重新启动程序")
            notify_state_changed(self, CHECKED_STATE)
            try:
                self.recordingEnded.emit()
            finally:
                self.handling_key = False

    def focusOutEvent(self, event: QFocusEvent) -> None:  # noqa: N802
        super().focusOutEvent(event)
        self.finish(cancel=True)

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802
        self.finish(cancel=True)
        super().hideEvent(event)

    def keyPressEvent(self, event: QKeyEvent) -> None:  # noqa: N802
        if event.key() == Qt.Key.Key_Escape and event.modifiers() == Qt.KeyboardModifier.NoModifier:
            self.finish(cancel=True)
            event.accept()
            return
        if event.key() == Qt.Key.Key_AltGr:
            event.accept()
            return
        self.handling_key = True
        try:
            super().keyPressEvent(event)
        finally:
            self.handling_key = False
        if event.key() not in (
            Qt.Key.Key_Control,
            Qt.Key.Key_Alt,
            Qt.Key.Key_Shift,
            Qt.Key.Key_Meta,
            Qt.Key.Key_AltGr,
        ):
            self.sequenceCaptured.emit()

    def keyReleaseEvent(self, event: QKeyEvent) -> None:  # noqa: N802
        if event.key() == Qt.Key.Key_AltGr:
            event.accept()
            return
        super().keyReleaseEvent(event)
