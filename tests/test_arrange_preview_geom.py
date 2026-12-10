from dataclasses import replace

import pytest

from wm.types import LayoutCandidate, Rect, WindowPlacement, WindowRole
from wm.ui.arrange_preview_geom import Handle, Layout, commit_user_edit, resize_rect, snap_rect


def test_snap_edges_grid_and_alt() -> None:
    screen = Rect(-100, 0, 1000, 800)
    rect = Rect(94, 96, 103, 100)
    assert snap_rect(rect, [Rect(200, 200, 100, 100)], screen, grid=100) == Rect(97, 100, 103, 100)
    assert snap_rect(rect, [], screen, grid=100, disabled=True) is rect
    assert snap_rect(Rect(-94, 77, 100, 100), [], screen, grid=100, threshold=12).x == -100
    assert snap_rect(Rect(37, 37, 10, 10), [], screen, grid=100, threshold=2) == Rect(
        37, 37, 10, 10
    )
    with pytest.raises(ValueError):
        snap_rect(rect, [], screen, grid=0)


@pytest.mark.parametrize(
    ("handle", "expected"),
    [
        ("left", Rect(150, 100, 50, 100)),
        ("right", Rect(100, 100, 50, 100)),
        ("top", Rect(100, 150, 100, 50)),
        ("bottom", Rect(100, 100, 100, 50)),
        ("top-left", Rect(150, 150, 50, 50)),
        ("bottom-right", Rect(100, 100, 50, 50)),
    ],
)
def test_resize_minimum_and_anchor(handle: Handle, expected: Rect) -> None:
    dx = 500 if "left" in handle else -500
    dy = 500 if "top" in handle else -500
    assert resize_rect(Rect(100, 100, 100, 100), handle, (dx, dy), (50, 50)) == expected


def test_resize_bounds_and_validation() -> None:
    assert resize_rect(
        Rect(100, 100, 100, 100), "top-left", (-500, -500), (50, 50), bounds=Rect(0, 0, 300, 300)
    ) == Rect(0, 0, 200, 200)
    assert resize_rect(
        Rect(100, 100, 100, 100), "bottom-right", (500, 500), (50, 50), bounds=Rect(0, 0, 300, 300)
    ) == Rect(100, 100, 200, 200)
    with pytest.raises(ValueError):
        resize_rect(Rect(100, 100, 100, 100), "left", (1, 0), (0, 1))


def test_commit_keeps_original_and_rejects_unknown() -> None:
    p = WindowPlacement(1, "a", Rect(0, 0, 100, 100), WindowRole.PRIMARY, 0)
    candidate = LayoutCandidate((p,), 0, {}, 0, "", "")
    layout = Layout.from_candidate(candidate)
    commit_user_edit(layout, {1: Rect(10, 20, 100, 100)})
    assert layout.original is candidate
    assert layout.candidate == replace(
        candidate, placements=(replace(p, rect=Rect(10, 20, 100, 100)),)
    )
    with pytest.raises(ValueError):
        commit_user_edit(layout, {2: p.rect})


@pytest.mark.parametrize("handle", ["right", "bottom-right"])
def test_resize_infeasible_minimum_preserves_rect(handle: Handle) -> None:
    rect = Rect(-100, 0, 50, 100)
    assert resize_rect(rect, handle, (20, 20), (80, 50), bounds=Rect(-100, 0, 50, 200)) == rect
