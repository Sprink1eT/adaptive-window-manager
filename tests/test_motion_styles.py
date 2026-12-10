from dataclasses import fields

import pytest

from wm.types import Rect
from wm.ui.motion_styles import (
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


def test_budget_degrades_one_level(moves: Moves) -> None:
    many = Moves(moves.screen, moves.windows * 40)
    timeline = build_timeline(many, "drafting", "lavish", rich_motion=True)
    assert timeline.degraded and timeline.speed == "normal"
    assert build_timeline(many, "drafting", "normal", rich_motion=True).speed == "fast"
    assert not build_timeline(many, "off", "normal", rich_motion=True).degraded
