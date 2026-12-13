"""从旧版断言验证的输入导出撤销顺序，供新旧逻辑共享。"""

import json
import sys
from dataclasses import asdict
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
    "append": old.test_undo_stack_append_requires_same_live_group,
    "lifo": old.test_undo_stack_normal_window_lifo_restore,
    "capacity": old.test_undo_stack_maxlen_20,
}


def collect_original_cases() -> list[dict]:
    """执行旧测试及原断言，采集完整测试序列。"""
    output = []
    base = winapi.UndoStack
    for name, test in CASES.items():
        libs = old._FakeWin32Libs()
        groups, expected, token_groups, events, stacks = [], [], {}, [], []

        def snapshot(window):
            return {"hwnd": window.hwnd, "rect": asdict(window.rect)}

        class CapturingStack(base):
            def __init__(self):
                super().__init__()
                stacks.append(self)  # noqa: B023

            def push(self, windows):
                token = super().push(windows)
                if token is not None:
                    group = {"initial": [snapshot(w) for w in windows], "appended": []}
                    groups.append(group)  # noqa: B023
                    events.append({"push": len(groups) - 1})  # noqa: B023
                    token_groups[id(token)] = group  # noqa: B023
                return token

            def append_to_group(self, window, token):
                super().append_to_group(window, token)
                token_groups[id(token)]["appended"].append(snapshot(window))  # noqa: B023

            def pop_and_restore(self):
                hwnds = [snap.hwnd for snap in self._stack[-1]] if self._stack else []
                result = super().pop_and_restore()
                if result:
                    expected.append([snapshot(winapi.get_window_info(h)) for h in hwnds])  # noqa: B023
                    events.append({"pop": len(expected) - 1})  # noqa: B023
                return result

        with pytest.MonkeyPatch.context() as patch:
            patch.setattr(winapi, "_LIBS", libs)
            patch.setattr(winapi, "UndoStack", CapturingStack)
            test(libs)
        output.append(
            {
                "name": name,
                "groups": groups,
                "expected": expected,
                "steps": len(expected),
                "events": events,
                "remaining": len(stacks[-1]),
            }
        )
    return output


def export() -> None:
    FIXTURE.write_text(json.dumps(collect_original_cases(), indent=2) + "\n", encoding="utf-8")


def assert_original_cases(cases: list[dict]) -> None:
    assert cases == collect_original_cases()


def test_old_against_fixture(monkeypatch: pytest.MonkeyPatch) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    assert_original_cases(cases)
    assert sorted(c["name"] for c in cases) == sorted(CASES)
    for case in cases:
        assert len(case["expected"]) == case["steps"]
        assert sorted(e["push"] for e in case["events"] if "push" in e) == list(
            range(len(case["groups"]))
        )
        assert sorted(e["pop"] for e in case["events"] if "pop" in e) == list(range(case["steps"]))
        assert case["name"] == "empty" or case["groups"] and case["expected"]
        libs = old._FakeWin32Libs()
        monkeypatch.setattr(winapi, "_LIBS", libs)
        stack = winapi.UndoStack()
        for event in case["events"]:
            if "push" in event:
                group = case["groups"][event["push"]]
                assert group["initial"]
                for item in group["initial"] + group["appended"]:
                    libs.windows.setdefault(item["hwnd"], old._FakeWindow(hwnd=item["hwnd"]))

                def info(item):
                    return old._make_window_info(item["hwnd"], Rect(**item["rect"]))

                token = stack.push([info(item) for item in group["initial"]])
                for item in group["appended"]:
                    stack.append_to_group(info(item), token)
            else:
                expected = case["expected"][event["pop"]]
                assert stack.pop_and_restore()
                actual = [
                    {
                        "hwnd": item["hwnd"],
                        "rect": asdict(winapi.get_window_info(item["hwnd"]).rect),
                    }
                    for item in expected
                ]
                assert actual == expected
        assert len(stack) == case["remaining"]
        while stack.pop_and_restore():
            pass
        assert not stack.pop_and_restore()


if __name__ == "__main__" and sys.argv[1:] == ["--export"]:
    export()


def old_counterexamples(monkeypatch: pytest.MonkeyPatch) -> None:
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


def test_truncated_capacity_fixture_is_rejected(tmp_path: Path) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    capacity = next(case for case in cases if case["name"] == "capacity")
    capacity["expected"] = capacity["expected"][:1]
    capacity["events"] = [
        event for event in capacity["events"] if "pop" not in event or event["pop"] == 0
    ]
    capacity["steps"] = 1
    capacity["remaining"] = 19
    fixture = tmp_path / "truncated.json"
    fixture.write_text(json.dumps(cases), encoding="utf-8")
    with pytest.raises(AssertionError):
        assert_original_cases(json.loads(fixture.read_text(encoding="utf-8")))


if __name__ == "__main__" and sys.argv[1:] == ["--diagnose"]:
    with pytest.MonkeyPatch.context() as patch:
        old_counterexamples(patch)
