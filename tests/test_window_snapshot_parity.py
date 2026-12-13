"""从原 Win32 fake 测试导出交叉验证数据。"""

import json
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
import test_winapi as old

from wm import winapi
from wm.types import Rect, WindowInfo

FIXTURE = (
    Path(__file__).resolve().parents[1]
    / "app/src-tauri/crates/wm-win/tests/fixtures/window_snapshot.json"
)
FRAME_CASES = (
    old.test_set_window_rect_shadow_margin_compensation,
    old.test_set_window_rect_asymmetric_high_dpi_margins,
    old.test_set_window_rect_falls_back_when_dwm_fails,
)
PLACEMENT_CASES = (
    old.test_undo_stack_maximized_window_uses_placement_and_order,
    old.test_undo_stack_minimized_window_restores_normal_then_minimized,
)
CASES = FRAME_CASES + PLACEMENT_CASES


def edges(rect: Rect) -> tuple[int, int, int, int]:
    return (rect.x, rect.y, rect.x + rect.width, rect.y + rect.height)


def old_projection(hwnd: int) -> dict[str, Any]:
    placement = winapi._get_window_placement(hwnd)
    assert placement is not None
    state = [winapi.is_window_minimized(hwnd), winapi.is_window_maximized(hwnd)]
    frame = None
    if not state[0]:
        frame = dict(
            visible=edges(winapi._get_visible_rect(hwnd)),
            margins=winapi._get_invisible_margins(hwnd),
        )
    return dict(
        state=state,
        placement=dict(
            flags=placement.flags,
            show_cmd=placement.show_cmd,
            min_pos=placement.min_pos,
            max_pos=placement.max_pos,
            normal_rect=placement.normal_rect,
        ),
        frame=frame,
    )


def capture_original(test: Callable[[old._FakeWin32Libs], None]) -> dict[str, Any]:
    libs = old._FakeWin32Libs()
    captures = []
    resize = winapi.set_window_rect
    push = winapi.UndoStack.push

    def capture(hwnd: int) -> None:
        window = libs.windows[hwnd]
        captures.append(
            dict(
                name=test.__name__,
                outer=window.outer_rect,
                dwm=window.visible_rect,
                dwm_hresult=window.dwm_frame_hr,
                placement_normal_input=window.normal_placement_rect,
                minimized=window.iconic,
                maximized=window.zoomed,
                expected=old_projection(hwnd),
            )
        )

    def capture_resize(hwnd: int, target: Rect) -> None:
        capture(hwnd)
        resize(hwnd, target)
        # 原断言会核对这个调用的四个外框字段。
        (_, x, y, width, height, _) = next(
            args for name, args in libs.calls if name == "SetWindowPos"
        )
        left, top = target.x - x, target.y - y
        margins = (left, top, width - target.width - left, height - target.height - top)
        assert captures[-1]["expected"]["frame"]["margins"] == margins

    def capture_push(stack: winapi.UndoStack, windows: list[WindowInfo]) -> object | None:
        capture(windows[0].hwnd)
        return push(stack, windows)

    with pytest.MonkeyPatch.context() as patch:
        patch.setattr(winapi, "_LIBS", libs)
        if test in FRAME_CASES:
            patch.setattr(winapi, "set_window_rect", capture_resize)
        else:
            patch.setattr(winapi.UndoStack, "push", capture_push)
        test(libs)
    (case,) = captures
    if test in PLACEMENT_CASES:
        (_, show_cmd, normal_rect) = next(
            args for name, args in libs.calls if name == "SetWindowPlacement"
        )
        assert case["expected"]["placement"]["show_cmd"] == show_cmd
        assert case["expected"]["placement"]["normal_rect"] == normal_rect
    return case


def canonical_json(value: Any) -> str:
    return json.dumps(value, indent=2) + "\n"


def assert_complete(cases: list[dict[str, Any]]) -> None:
    assert sorted(case["name"] for case in cases) == sorted(test.__name__ for test in CASES)


def test_shared_fixture_matches_original_and_replays(monkeypatch: pytest.MonkeyPatch) -> None:
    raw = FIXTURE.read_text(encoding="utf-8")
    cases = json.loads(raw)
    assert_complete(cases)
    assert raw == canonical_json([capture_original(test) for test in CASES])
    for case in cases:
        libs = old._FakeWin32Libs()
        monkeypatch.setattr(winapi, "_LIBS", libs)
        libs.windows[1] = old._FakeWindow(
            hwnd=1,
            outer_rect=tuple(case["outer"]),
            visible_rect=tuple(case["dwm"]) if case["dwm"] is not None else None,
            dwm_frame_hr=case["dwm_hresult"],
            normal_placement_rect=tuple(case["placement_normal_input"]),
            iconic=case["minimized"],
            zoomed=case["maximized"],
        )
        assert json.loads(canonical_json(old_projection(1))) == case["expected"]


@pytest.mark.parametrize("damage", ["empty", "missing", "duplicate"])
def test_shared_fixture_rejects_incomplete_groups(damage: str) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    damaged = {"empty": [], "missing": cases[:-1], "duplicate": [*cases[:-1], cases[0]]}
    with pytest.raises(AssertionError):
        assert_complete(damaged[damage])


def test_legacy_minimized_frame_can_be_a_placeholder(monkeypatch: pytest.MonkeyPatch) -> None:
    libs = old._FakeWin32Libs()
    monkeypatch.setattr(winapi, "_LIBS", libs)
    libs.windows[1] = old._FakeWindow(
        hwnd=1,
        iconic=True,
        outer_rect=(-32000, -32000, -31840, -31972),
        visible_rect=(-32000, -32000, -31840, -31972),
    )
    assert winapi.is_window_minimized(1)
    assert edges(winapi.get_window_info(1).rect) == libs.windows[1].outer_rect


def test_legacy_closed_state_is_indistinguishable_from_normal(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    libs = old._FakeWin32Libs()
    monkeypatch.setattr(winapi, "_LIBS", libs)
    libs.windows[1] = old._FakeWindow(hwnd=1)
    state = (winapi.is_window_minimized(1), winapi.is_window_maximized(1))
    del libs.windows[1]
    assert state == (False, False)
    assert (winapi.is_window_minimized(1), winapi.is_window_maximized(1)) == state


def test_legacy_undo_accepts_same_hwnd_owned_by_new_process(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    libs = old._FakeWin32Libs()
    monkeypatch.setattr(winapi, "_LIBS", libs)
    libs.windows[1] = old._FakeWindow(hwnd=1, pid=10)
    original = winapi.get_window_info(1)
    stack = winapi.UndoStack()
    stack.push([original])
    libs.windows[1] = old._FakeWindow(
        hwnd=1, pid=20, outer_rect=(0, 0, 640, 480), visible_rect=None
    )
    assert stack.pop_and_restore()
    assert libs.windows[1].pid == 20
    assert winapi.get_window_info(1).rect == original.rect


if __name__ == "__main__" and sys.argv[1:] == ["--export"]:
    cases = [capture_original(test) for test in CASES]
    assert_complete(cases)
    FIXTURE.parent.mkdir(parents=True, exist_ok=True)
    FIXTURE.write_text(canonical_json(cases), encoding="utf-8", newline="\n")
