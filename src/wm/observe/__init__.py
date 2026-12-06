"""日常摆放观察：从用户平时拖动窗口的行为里隐式学习排布偏好。

只记录 ``app_id``、相对工作区的归一化矩形、Z 序、分辨率与 DPI，
**不含窗口标题、截图和 URL**。纯逻辑部分不依赖 Win32，可在 Linux 上单测。
"""

from __future__ import annotations

from wm.observe.stability import (
    DesktopState,
    DesktopWindow,
    EventKind,
    Snapshot,
    SnapshotWindow,
    StabilityDetector,
    WindowEvent,
)

__all__ = [
    "DesktopState",
    "DesktopWindow",
    "EventKind",
    "Snapshot",
    "SnapshotWindow",
    "StabilityDetector",
    "WindowEvent",
]
