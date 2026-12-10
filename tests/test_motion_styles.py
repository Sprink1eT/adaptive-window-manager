from dataclasses import fields

import pytest

from wm.types import Rect
from wm.ui.motion_styles import (
    BASE_FRAME_COST_MS,
    GRID_STAGGER_CAP_MS,
    LINE_COST_MS,
    WINDOW_COST_MS,
    Move,
    Moves,
    Timeline,
    build_timeline,
    frame_state,
    grid_lines,
    snap_edges,
)


@pytest.fixture
def moves() -> Moves:
    return Moves(Rect(0, 0, 2560, 1440), (Move(Rect(80, 40, 800, 600), Rect(0, 0, 850, 1440)),))


def test_no_animation_final_and_pure(moves: Moves) -> None:
    for style, rich in (("off", True), ("grid", False)):
        timeline = build_timeline(moves, style, "normal", rich_motion=rich)
        assert timeline.duration_ms == 0
        assert frame_state(timeline, 0).ghosts[0].rect == (0, 0, 850, 1440)
        assert frame_state(timeline, 0).elements == ()
        assert timeline == build_timeline(moves, style, "normal", rich_motion=rich)
    assert not any("placement" in field.name for field in fields(Timeline))


def test_grid_steps_speed_and_stagger(moves: Moves) -> None:
    fast, normal, lavish = (
        build_timeline(moves, "grid", s, rich_motion=True) for s in ("fast", "normal", "lavish")
    )
    assert fast.duration_ms == pytest.approx(normal.duration_ms * 0.6)
    assert lavish.duration_ms == pytest.approx(normal.duration_ms * 1.6)
    assert fast.lines == normal.lines == lavish.lines
    assert fast.snaps == normal.snaps == lavish.snaps
    assert [s.name for s in normal.steps] == ["enter", "hold", "exit"]
    assert normal.steps[1].end_ms - normal.steps[1].start_ms == 150
    early = frame_state(normal, 100)
    assert early.elements[0].progress > early.elements[-1].progress
    assert early.ghosts[0].rect == (80, 40, 800, 600)
    assert frame_state(normal, normal.duration_ms).ghosts[0].rect == (0, 0, 850, 1440)
    assert frame_state(normal, 100) == frame_state(normal, 100)


def test_drafting_fast_omits_decorative_steps(moves: Moves) -> None:
    fast = build_timeline(moves, "drafting", "fast", rich_motion=True)
    normal = build_timeline(moves, "drafting", "normal", rich_motion=True)
    assert [s.name for s in fast.steps] == ["draw", "settle"]
    assert [s.name for s in normal.steps] == ["mat", "ruler", "draw", "settle", "exit"]
    assert frame_state(normal, normal.duration_ms).ghosts[0].rect == (0, 0, 850, 1440)


def test_grid_screen_scaling_and_snaps(moves: Moves) -> None:
    lines = grid_lines(moves)
    assert [line.position for line in lines if line.axis == "x" and not line.fine] == list(
        range(0, 2561, 320)
    )
    assert [line.position for line in lines if line.axis == "y" and not line.fine] == [
        0,
        320,
        640,
        960,
        1280,
    ]
    snaps = snap_edges(Rect(350, 400, 250, 180), tuple(line for line in lines if not line.fine))
    assert snaps[0].line == 320 and snaps[0].offset == -30
    other = grid_lines(Moves(Rect(100, 50, 1920, 1080), ()))
    assert other[1].position - other[0].position == 240
    more = grid_lines(Moves(moves.screen, moves.windows * 2))
    assert len(more) > len(lines)


def test_budget_degrades_until_animation_is_off(moves: Moves) -> None:
    many = Moves(moves.screen, moves.windows * 30)
    timeline = build_timeline(many, "grid", "fast", rich_motion=True)
    assert timeline.degraded and timeline.speed == "off" and timeline.duration_ms == 0
    assert frame_state(timeline, 0).ghosts[0].rect == (0, 0, 850, 1440)
    assert not build_timeline(moves, "grid", "fast", rich_motion=True).degraded
    assert not build_timeline(many, "off", "normal", rich_motion=True).degraded


def test_budget_reestimates_after_each_level(moves: Moves, monkeypatch: pytest.MonkeyPatch) -> None:
    from wm.ui import motion_styles

    seen = []

    def estimate(_moves: Moves, _lines: object, speed: str) -> float:
        seen.append(speed)
        return {"lavish": 20, "normal": 16, "fast": 10}[speed]

    monkeypatch.setattr(motion_styles, "_estimate_frame_ms", estimate)
    timeline = build_timeline(moves, "grid", "lavish", rich_motion=True)
    assert seen == ["lavish", "normal", "fast"]
    assert timeline.degraded and timeline.speed == "fast" and timeline.duration_ms > 0


def test_grid_dedup_and_snap_use_coarse_lines() -> None:
    screen = Rect(-2560, -1440, 2560, 1440)
    target = Rect(-2210, -1040, 250, 180)
    moves = Moves(screen, (Move(target, target),))
    timeline = build_timeline(moves, "grid", "normal", rich_motion=True)
    keys = [(line.axis, line.position) for line in timeline.lines]
    assert len(keys) == len(set(keys))
    assert all(
        not line.fine
        for line in timeline.lines
        if (line.axis, line.position) in {("x", -2560), ("y", -1440)}
    )
    assert any(snap.offset != 0 for snap in timeline.snaps[0])
    assert timeline.estimated_frame_ms == pytest.approx(
        BASE_FRAME_COST_MS + len(keys) * LINE_COST_MS + WINDOW_COST_MS
    )


def test_grid_stagger_cap(moves: Moves) -> None:
    timeline = build_timeline(moves, "grid", "normal", rich_motion=True)
    assert len(timeline.lines) > 11
    at_cap = frame_state(timeline, GRID_STAGGER_CAP_MS)
    after_cap = frame_state(timeline, GRID_STAGGER_CAP_MS + 1)
    assert at_cap.elements[-1].progress == 0
    assert after_cap.elements[-1].progress > 0
