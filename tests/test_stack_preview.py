"""悬停去抖、缓存、隐私回退与 WGC 截图线程。"""

from __future__ import annotations

import os
import threading
import time
from collections.abc import Callable, Iterator
from concurrent.futures import Future

import numpy as np
import pytest
from PySide6.QtCore import QEvent, QPoint, QSize, Qt, QTimer
from PySide6.QtGui import QImage
from PySide6.QtTest import QSignalSpy, QTest
from PySide6.QtWidgets import QApplication

from wm import capture
from wm.types import MonitorInfo, Rect, WindowInfo
from wm.ui.stack_dock import StackDock, make_item
from wm.ui.stack_preview import StackCaptures, StackPreview
from wm.ui.tokens import MOTION

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
ITEMS = [make_item(i, label, label) for i, label in enumerate(("Edge", "文本", "微信"), 1)]
ANCHOR = QPoint(350, 400)
DELAY = MOTION["stack_preview_delay"]
PreviewRequest = tuple[int, Callable[[QImage | None], None]]


def wait_for_hover_timeout(timer: QTimer, hover: Callable[[], None]) -> None:
    # 每轮先监听再启动，避免把上一轮的 timeout 当成当前结果。
    spy = QSignalSpy(timer.timeout)
    hover()
    assert spy.wait(2000), "悬停计时器未在限时内触发"
    assert spy.count() == 1


@pytest.fixture
def preview(
    monkeypatch: pytest.MonkeyPatch,
) -> Iterator[tuple[StackDock, StackPreview, list[PreviewRequest], list[str]]]:
    QApplication.instance() or QApplication([])
    captures = StackCaptures()
    requests: list[PreviewRequest] = []
    releases: list[str] = []

    def request(
        hwnd: int, callback: Callable[[QImage | None], None], *, thumbnail: QSize
    ) -> Future[None]:
        assert thumbnail.isValid()
        requests.append((hwnd, callback))
        return Future()

    monkeypatch.setattr(captures, "request", request)
    monkeypatch.setattr(captures, "release", lambda: releases.append("close_all"))
    dock = StackDock(lambda _hwnd: None)
    dock.set_items(ITEMS, 1)
    controller = StackPreview(dock, captures, lambda: ["wechat.exe"])
    rect = Rect(120, 150, 800, 600)
    monitor = MonitorInfo(handle=1, work_area=rect, dpi=96, resolution=(1920, 1080))
    names = ("msedge.exe", "notepad.exe", "WeChat.EXE")
    controller.set_windows(
        [WindowInfo(i, name, "test", name, rect, monitor, None) for i, name in enumerate(names, 1)]
    )
    dock.show()
    yield dock, controller, requests, releases
    dock.close()
    dock.deleteLater()
    QApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete)
    captures.shutdown()


def test_hover_debounces_reuses_image_and_hides_immediately(preview) -> None:
    dock, controller, requests, _ = preview
    dock.hover_changed.emit(ITEMS[0], ANCHOR)
    QTest.qWait(DELAY // 4)

    def switch_hover() -> None:
        dock.hover_changed.emit(ITEMS[1], ANCHOR)
        assert not requests

    wait_for_hover_timeout(controller._timer, switch_hover)
    assert [hwnd for hwnd, _ in requests] == [2]

    image = QImage(640, 400, QImage.Format.Format_RGB888)
    image.fill(Qt.GlobalColor.blue)
    requests[0][1](image)
    assert controller._card.isVisible()
    assert controller._card.windowFlags() & Qt.WindowType.WindowTransparentForInput
    dock.hover_changed.emit(None, QPoint())
    assert not controller._card.isVisible()

    wait_for_hover_timeout(controller._timer, lambda: dock.hover_changed.emit(ITEMS[1], ANCHOR))
    assert len(requests) == 1
    assert controller._card.isVisible()
    captured_at, image = controller._cache[2]
    controller._cache[2] = (captured_at - 2, image)
    dock.hover_changed.emit(None, QPoint())
    wait_for_hover_timeout(controller._timer, lambda: dock.hover_changed.emit(ITEMS[1], ANCHOR))
    assert len(requests) == 2


def test_private_placeholder_and_dock_hide_discard_pending_screenshots(preview) -> None:
    dock, controller, requests, releases = preview
    wait_for_hover_timeout(controller._timer, lambda: dock.hover_changed.emit(ITEMS[2], ANCHOR))
    assert not requests
    assert controller._card.isVisible()
    assert controller._card._title.text() == "微信"
    assert not controller._card._thumbnail.pixmap().isNull()

    wait_for_hover_timeout(controller._timer, lambda: dock.hover_changed.emit(ITEMS[0], ANCHOR))
    assert len(requests) == 1
    dock.hide()
    requests[0][1](QImage(640, 480, QImage.Format.Format_RGB888))
    assert releases == ["close_all"]
    assert not controller._card.isVisible()
    assert not controller._cache


def test_capture_worker_and_cleanup_are_off_the_gui_thread(monkeypatch) -> None:
    QApplication.instance() or QApplication([])
    gui_thread = threading.get_ident()
    threads: list[int] = []
    results: list[tuple[int, QImage | None]] = []

    def grab(hwnd: int) -> np.ndarray:
        assert hwnd == 5
        threads.append(threading.get_ident())
        return np.full((24, 32, 3), 128, dtype=np.uint8)

    monkeypatch.setattr(capture, "capture_window", grab)
    monkeypatch.setattr(capture, "close_all", lambda: threads.append(threading.get_ident()))
    captures = StackCaptures()
    try:
        future = captures.request(5, lambda image: results.append((threading.get_ident(), image)))
        captures.release()
        future.result(timeout=2)
        deadline = time.monotonic() + 2
        while (not results or len(threads) < 3) and time.monotonic() < deadline:
            QApplication.processEvents()
            time.sleep(0.01)
        assert len(threads) == 3 and len(set(threads)) == 1 and threads[0] != gui_thread
        assert len(results) == 1 and results[0][0] == gui_thread
        image = results[0][1]
        assert image is not None and image.width() == 32 and image.height() == 24
    finally:
        captures.shutdown()
