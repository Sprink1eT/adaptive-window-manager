"""动效底层：弹簧、帧时钟、错峰、幻影、浮层跟随（离屏运行，不依赖 Windows）。"""

from __future__ import annotations

import os
import time
from collections.abc import Callable

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest  # noqa: E402
from PySide6.QtWidgets import QApplication  # noqa: E402

from wm.arrange import apply as arrange_apply  # noqa: E402
from wm.types import Rect  # noqa: E402
from wm.ui import ghost, motion  # noqa: E402
from wm.ui.overlay import ProbeOverlay  # noqa: E402
from wm.ui.tokens import MOTION, SPRING  # noqa: E402


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    return QApplication.instance() or QApplication([])  # type: ignore[return-value]


def _wait(qapp: QApplication, cond: Callable[[], bool], timeout_s: float = 3.0) -> bool:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        qapp.processEvents()
        if cond():
            return True
        time.sleep(0.005)
    return cond()


@pytest.mark.parametrize("preset", sorted(SPRING))
def test_spring_converges_and_snaps(preset: str) -> None:
    s = motion.Spring(0.0, preset)
    s.retarget(100.0)
    for _ in range(200):
        s.step(0.016)
        if s.at_rest:
            break
    assert s.at_rest and s.value == 100.0 and s.velocity == 0.0


def test_spring_smooth_does_not_overshoot_and_keeps_velocity_on_retarget() -> None:
    s = motion.Spring(0.0, "smooth")
    s.retarget(100.0)
    peak = 0.0
    for _ in range(10):
        peak = max(peak, s.step(0.016))
    v = s.velocity
    assert v > 0 and peak <= 100.0
    s.retarget(50.0)  # 中途换目标：速度不归零
    assert s.velocity == v


def test_spring_survives_huge_dt() -> None:
    s = motion.Spring(0.0, "snappy")
    s.retarget(10.0)
    s.step(5.0)  # 卡顿后的超大 dt 被截断，不爆炸
    assert abs(s.value) < 100


def test_stagger_delay_is_capped() -> None:
    assert motion.stagger_delay(0, 1) == 0.0
    assert motion.stagger_delay(1, 3) == pytest.approx(MOTION["stagger"] / 1000.0)
    assert motion.stagger_delay(9, 10) <= MOTION["stagger_cap"] / 1000.0 + 1e-9


def test_rect_spring_staggers_edges() -> None:
    rs = motion.RectSpring((0, 0, 100, 100))
    rs.retarget((50, 50, 200, 200))
    rs.step(0.016)
    left, top, right, bottom = rs.value
    assert left > 0 and bottom == 100.0  # 最后一条边还在等待自己的错峰延迟
    for _ in range(100):
        rs.step(0.016)
    assert rs.at_rest and rs.value == (50.0, 50.0, 200.0, 200.0)


def test_frame_clock_stops_without_subscribers(qapp: QApplication) -> None:
    clock = motion.FrameClock.shared()
    seen: list[float] = []
    sid = clock.subscribe(seen.append)
    assert _wait(qapp, lambda: len(seen) >= 2)
    clock.unsubscribe(sid)
    assert not clock._timer.isActive()


def test_overlay_follows_target_with_spring_then_settles(qapp: QApplication) -> None:
    overlay = ProbeOverlay()
    overlay.show_target(Rect(100, 100, 400, 300), None)
    assert overlay.isVisible()
    first = overlay.geometry()
    overlay.show_target(Rect(300, 200, 400, 300), None)
    assert overlay.geometry() == first or overlay.geometry().x() < 300 - 20  # 还在路上
    final_x = 300 - 24  # HALO 之类外圈由 compute_layout 决定，这里只比较“靠近终点”
    assert _wait(qapp, lambda: motion.FrameClock.shared()._timer.isActive() is False)
    assert overlay.geometry().x() > first.x()
    assert overlay.geometry().x() >= final_x - 40
    overlay.hide()
    overlay.deleteLater()


def test_overlay_hide_animated_fades_out(qapp: QApplication) -> None:
    overlay = ProbeOverlay()
    overlay.show_target(Rect(100, 100, 400, 300), None)
    overlay.hide_animated()
    assert _wait(qapp, lambda: not overlay.isVisible())
    overlay.deleteLater()


def test_ghost_plays_then_hides(qapp: QApplication) -> None:
    g = ghost.TrailGhost()
    assert g.play([(Rect(100, 100, 400, 300), Rect(300, 200, 500, 400))])
    assert g.isVisible() and g.active and g.count == 1
    assert _wait(qapp, lambda: not g.isVisible(), timeout_s=3.0)
    assert not g.active


def test_ghost_skips_tiny_moves(qapp: QApplication) -> None:
    g = ghost.TrailGhost()
    assert not g.play([(Rect(100, 100, 400, 300), Rect(102, 101, 400, 300))])
    assert not g.isVisible()


def test_move_listener_receives_applied_moves() -> None:
    got: list[list[tuple[Rect, Rect]]] = []

    class Backend:
        rects = {1: Rect(0, 0, 100, 100)}

        def get_window_rect(self, hwnd: int) -> Rect:
            return self.rects[hwnd]

        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            self.rects[hwnd] = rect
            return True

    arrange_apply.set_move_listener(got.append)
    try:
        out = arrange_apply._apply_round(Backend(), {1: Rect(50, 50, 100, 100)}, {})  # type: ignore[arg-type]
    finally:
        arrange_apply.set_move_listener(None)
    assert out.moved == [1]
    assert got == [[(Rect(0, 0, 100, 100), Rect(50, 50, 100, 100))]]
