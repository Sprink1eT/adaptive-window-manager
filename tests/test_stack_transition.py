"""叠放切换过渡的焦点窗口标志、图层交接与瞬切回退。"""

from __future__ import annotations

import os
from collections.abc import Callable, Iterator
from concurrent.futures import Future

import pytest
from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QImage
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication

from wm.types import Rect
from wm.ui import motion
from wm.ui.stack_preview import StackCaptures
from wm.ui.stack_transition import StackTransition

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
START = Rect(100, 100, 440, 300)
END = Rect(140, 140, 480, 340)


@pytest.fixture
def transition(
    monkeypatch: pytest.MonkeyPatch,
) -> Iterator[tuple[StackTransition, list[Callable[[QImage | None], None]]]]:
    QApplication.instance() or QApplication([])
    captures = StackCaptures()
    requests: list[Callable[[QImage | None], None]] = []

    def capture(hwnd: int, callback: Callable[[QImage | None], None]) -> Future[None]:
        assert hwnd == 42
        requests.append(callback)
        return Future()

    monkeypatch.setattr(captures, "request", capture)
    monkeypatch.setattr(motion, "animations_enabled", lambda: True)
    player = StackTransition(captures)
    yield player, requests
    player.cancel()
    if player._layer is not None:
        player._layer.deleteLater()
    QApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete)
    captures.shutdown()


def test_transition_finishes_before_hiding_the_input_transparent_layer(transition) -> None:
    player, requests = transition
    visibility_at_commit = []
    visibility_at_settle = []

    def activate() -> bool:
        visibility_at_commit.append(player._layer.isVisible())
        return True

    assert player.play_transition(
        42,
        START,
        END,
        activate,
        on_settled=lambda: visibility_at_settle.append(player._layer.isVisible()),
    )
    assert not visibility_at_commit

    image = QImage(440, 300, QImage.Format.Format_RGB888)
    image.fill(Qt.GlobalColor.blue)
    requests[0](image)
    layer = player._layer
    assert layer is not None and layer.isVisible()
    assert layer.windowFlags() & Qt.WindowType.WindowTransparentForInput
    assert layer.windowFlags() & Qt.WindowType.WindowDoesNotAcceptFocus
    assert layer.testAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
    assert layer.testAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
    assert not visibility_at_commit

    QTest.qWait(motion.duration("normal") + motion.FRAME_MS)
    assert visibility_at_commit == [True]
    assert visibility_at_settle == [False]
    assert not layer.isVisible()


@pytest.mark.parametrize("system_enabled, animation_allowed", [(False, True), (True, False)])
def test_no_screenshot_when_motion_or_privacy_disables_transition(
    transition, monkeypatch: pytest.MonkeyPatch, system_enabled: bool, animation_allowed: bool
) -> None:
    player, requests = transition
    monkeypatch.setattr(motion, "animations_enabled", lambda: system_enabled)
    calls = []
    assert not player.play_transition(
        42, START, END, lambda: bool(calls.append(42)), animated=animation_allowed
    )
    assert calls == [42]
    assert not requests


def test_capture_failure_and_timeout_commit_once_without_showing_layer(transition) -> None:
    player, requests = transition
    calls: list[int] = []

    def activate() -> bool:
        calls.append(42)
        return True

    assert player.play_transition(42, START, END, activate)
    requests[0](None)
    assert calls == [42]
    assert player._layer is None

    assert player.play_transition(42, START, END, activate)
    QTest.qWait(motion.duration("fast") + motion.FRAME_MS)
    late = QImage(440, 300, QImage.Format.Format_RGB888)
    requests[1](late)
    assert calls == [42, 42]
    assert player._layer is None


def test_switch_does_not_wait_for_pending_capture_warmup(transition) -> None:
    player, requests = transition
    warmup: Future[None] = Future()
    player._captures._warmup = warmup
    calls: list[int] = []

    def activate() -> bool:
        calls.append(42)
        return True

    assert player.play_transition(42, START, END, activate)
    assert calls == [42]
    assert not requests

    warmup.set_result(None)
    assert player.play_transition(42, START, END, activate)
    assert len(requests) == 1
