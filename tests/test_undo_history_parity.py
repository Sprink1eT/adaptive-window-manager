"""从旧版断言验证的输入导出撤销顺序，供新旧逻辑共享。"""

import json
import sys
from pathlib import Path

import pytest
import test_winapi as old

from wm import winapi
from wm.types import Rect

FIXTURE = (
    Path(__file__).resolve().parents[1]
    / "app/src-tauri/crates/wm-core/tests/fixtures/undo_history.json"
)
CASES = {
    "empty": old.test_undo_stack_empty_returns_false,
    "first": old.test_undo_atomic_token_and_first_snapshot,
    "lifo": old.test_undo_stack_normal_window_lifo_restore,
    "capacity": old.test_undo_stack_maxlen_20,
}


def export() -> None:
    output = []
    base = winapi.UndoStack
    for name, test in CASES.items():
        libs = old._FakeWin32Libs()
        inputs, appended, expected = [], [], []

        class CapturingStack(base):
            def push(self, windows):
                inputs.extend(win.rect.x for win in windows)  # noqa: B023
                return super().push(windows)

            def append_to_group(self, window, token):
                appended.append(window.rect.x)  # noqa: B023
                return super().append_to_group(window, token)

            def pop_and_restore(self):
                hwnd = self._stack[-1][0].hwnd if self._stack else None
                result = super().pop_and_restore()
                if result:
                    expected.append(winapi.get_window_info(hwnd).rect.x)  # noqa: B023
                return result

        with pytest.MonkeyPatch.context() as patch:
            patch.setattr(winapi, "_LIBS", libs)
            patch.setattr(winapi, "UndoStack", CapturingStack)
            test(libs)
        output.append({"name": name, "inputs": inputs, "appended": appended, "expected": expected})
    FIXTURE.write_text(json.dumps(output, indent=2) + "\n", encoding="utf-8")


def test_old_against_fixture(monkeypatch: pytest.MonkeyPatch) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    assert sorted(c["name"] for c in cases) == sorted(CASES)
    for case in cases:
        libs = old._FakeWin32Libs()
        monkeypatch.setattr(winapi, "_LIBS", libs)
        libs.windows[0x501] = old._FakeWindow(hwnd=0x501)
        stack = winapi.UndoStack()
        xs = case["inputs"]
        for x in xs:
            token = stack.push([old._make_window_info(0x501, Rect(x, 100, 600, 400))])
            for added in case["appended"]:
                stack.append_to_group(
                    old._make_window_info(0x501, Rect(added, 100, 600, 400)), token
                )
        actual = []
        while stack.pop_and_restore():
            actual.append(winapi.get_window_info(0x501).rect.x)
        assert actual == case["expected"]


if __name__ == "__main__" and sys.argv[1:] == ["--export"]:
    export()


def test_old_counterexamples(monkeypatch: pytest.MonkeyPatch) -> None:
    libs = old._FakeWin32Libs()
    monkeypatch.setattr(winapi, "_LIBS", libs)
    for hwnd in (101, 102):
        libs.windows[hwnd] = old._FakeWindow(hwnd=hwnd)

    def info(x: int, hwnd: int = 101):
        return old._make_window_info(hwnd, Rect(x, 100, 600, 400))

    stack = winapi.UndoStack()
    for x in range(100, 120):
        stack.push([info(x)])
    stack.push([info(120)])
    stack.discard_top()
    restored = []
    while stack.pop_and_restore():
        restored.append(winapi.get_window_info(101).rect.x)
    assert restored == list(range(119, 100, -1))
    stack.push([info(200)])
    stack.push([info(300)])
    stack.discard_top()
    assert stack.pop_and_restore()
    assert winapi.get_window_info(101).rect.x == 200
    stack.push([info(400), info(450, 102)])
    libs.windows[101].access_denied_on_set = True
    with pytest.raises(ExceptionGroup):
        stack.pop_and_restore()
    assert winapi.get_window_info(102).rect.x == 450
    libs.windows[101].access_denied_on_set = False
    assert not stack.pop_and_restore()
