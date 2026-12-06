"""黑边提示卡片：适配 / 忽略 / 倒计时结束的信号，只触发一次。"""

from __future__ import annotations

import os

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from test_settings_window import qapp  # noqa: E402,F401

from wm.types import Rect  # noqa: E402
from wm.ui.videofit_toast import FIT_LABEL, IGNORE_LABEL, VideoFitToast, format_hint_text  # noqa: E402


def test_text() -> None:
    assert format_hint_text(16 / 9, 0.234) == "检测到视频黑边，适配为 1.78:1 可省约 23% 面积"


def test_signals(qapp: object) -> None:  # noqa: F811
    toast = VideoFitToast()
    fits: list[int] = []
    ignores: list[int] = []
    toast.fit_requested.connect(lambda: fits.append(1))
    toast.ignored.connect(lambda: ignores.append(1))
    area = Rect(0, 0, 2560, 1400)
    toast.show_hint(16 / 9, 0.2, area)
    assert toast.button(FIT_LABEL) is not None and toast.button(IGNORE_LABEL) is not None
    toast.keep_requested.emit(False)
    toast.keep_requested.emit(True)  # 已决定，重复信号被忽略
    assert fits == [1] and ignores == []
    toast.show_hint(16 / 9, 0.2, area)
    toast.keep_requested.emit(True)
    assert ignores == [1]
    toast.show_hint(16 / 9, 0.2, area)
    toast.undo_requested.emit()
    assert ignores == [1, 1] and fits == [1]
    toast.hide()
