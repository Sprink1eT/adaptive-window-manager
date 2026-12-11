"""帧间隔探针：用 ``QQuickWindow.frameSwapped`` 记录每次真正提交的帧。

静止时渲染循环应当停下，``frameSwapped`` 不再触发——这正是“空闲零开销”的判据。
"""

from __future__ import annotations

import time

from PySide6.QtCore import QObject
from PySide6.QtQuick import QQuickWindow


class FrameProbe(QObject):
    def __init__(self, window: QQuickWindow) -> None:
        super().__init__(window)
        self.stamps_ns: list[int] = []
        window.frameSwapped.connect(self._on_swapped)

    def _on_swapped(self) -> None:
        self.stamps_ns.append(time.perf_counter_ns())

    def reset(self) -> None:
        self.stamps_ns.clear()
