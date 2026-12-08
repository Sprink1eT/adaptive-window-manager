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
from wm.ui.tokens import (  # noqa: E402
    MOTION,
    SPRING,
    SPRING_BOUNCY,
    SPRING_EFFECTS,
    SPRING_SPATIAL,
)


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


def test_make_spring_uses_m3_spring_tokens() -> None:
    for kind, table, size in (
        ("spatial", SPRING_SPATIAL, "fast"),
        ("effects", SPRING_EFFECTS, "default"),
        ("bouncy", SPRING_BOUNCY, "strong"),
    ):
        spring = motion.make_spring(kind, size, value=3.0)
        assert (spring.stiffness, spring.damping, spring.mass) == table[size]
        assert spring.value == spring.target == 3.0


def test_effect_spring_rest_tolerances_fit_unit_range() -> None:
    # 效果弹簧处理 0–1 的透明度：沿用像素级阈值会在第一帧就判定“到位”
    spring = motion.make_spring("effects", "default")
    spring.retarget(0.2)
    spring.step(0.016)
    assert not spring.at_rest
    assert spring.value < 0.2


def test_effect_spring_full_fade_does_not_snap_early() -> None:
    spring = motion.make_spring("effects", "default")
    spring.retarget(1.0)
    for _ in range(5):  # 约 80 ms 时还在半路，不能直接跳到终点
        spring.step(0.016)
    assert not spring.at_rest and spring.value < 0.99
    for _ in range(400):
        if spring.at_rest:
            break
        spring.step(0.016)
    assert spring.at_rest and spring.value == 1.0


def test_make_spring_rejects_unknown_tokens() -> None:
    with pytest.raises(ValueError):
        motion.make_spring("warp", "fast")
    with pytest.raises(ValueError):
        motion.make_spring("spatial", "soft")


def test_speed_scale_matches_settings_and_falls_back() -> None:
    from wm.settings import DEFAULT_MOTION_STYLE_SPEED, MOTION_STYLE_SPEEDS

    # 两处常量必须同源同序：motion 是动画语义，settings 是持久化校验
    assert tuple(motion.SPEED_SCALES) == MOTION_STYLE_SPEEDS
    assert motion.speed_scale(DEFAULT_MOTION_STYLE_SPEED) == pytest.approx(1.0)
    assert motion.speed_scale("fast") == pytest.approx(0.6)
    assert motion.speed_scale("lavish") == pytest.approx(1.6)
    assert motion.speed_scale("unknown") == pytest.approx(1.0)
    assert motion.speed_scale() == pytest.approx(1.0)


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
    assert sid not in clock._subs  # 别的用例可能还有订阅者，只检查自己的退订生效


def test_overlay_follows_target_with_spring_then_settles(qapp: QApplication) -> None:
    overlay = ProbeOverlay()
    overlay.show_target(Rect(100, 100, 400, 300), None)
    assert overlay.isVisible()
    first = overlay.geometry()
    overlay.show_target(Rect(300, 200, 400, 300), None)
    assert overlay.geometry() == first or overlay.geometry().x() < 300 - 20  # 还在路上
    final_x = 300 - 24  # HALO 之类外圈由 compute_layout 决定，这里只比较“靠近终点”
    assert _wait(qapp, lambda: overlay._spring is not None and overlay._spring.at_rest)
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


@pytest.mark.usefixtures("enable_animations")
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


@pytest.mark.usefixtures("enable_animations")
def test_finish_pulse_expands_ring_then_hides(qapp: QApplication) -> None:
    overlay = ProbeOverlay()
    overlay.show_target(Rect(100, 100, 400, 300), "正在测量 · 第 1 步 · 400×300 · Esc 取消")
    assert overlay.finish_pulse()
    assert _wait(qapp, lambda: overlay._pulse_t > 0.3, timeout_s=1.0)
    assert _wait(qapp, lambda: not overlay.isVisible(), timeout_s=2.0)
    overlay.deleteLater()


def test_finish_pulse_ignored_when_hidden(qapp: QApplication) -> None:
    overlay = ProbeOverlay()
    assert not overlay.finish_pulse()
    overlay.deleteLater()


def test_settings_page_slide_effect_progress(qapp: QApplication) -> None:
    from PySide6.QtWidgets import QWidget

    from wm.ui.settings_window import _SlideFadeEffect

    page = QWidget()
    page.resize(100, 100)
    effect = _SlideFadeEffect(page)
    page.setGraphicsEffect(effect)
    effect.set_progress(2.0)  # 越界被夹到 1
    assert effect._progress == 1.0
    effect.set_progress(-1.0)
    assert effect._progress == 0.0
    assert not page.grab().isNull()


def test_dwm_ghost_is_inert_off_windows(qapp: QApplication) -> None:
    from wm.ui import dwm_ghost

    if dwm_ghost.supported():
        pytest.skip("仅验证非 Windows 平台的降级")
    g = dwm_ghost.DwmGhost()
    assert not g.play(1, Rect(0, 0, 100, 100), Rect(50, 50, 200, 200))
    assert not g.isVisible()
