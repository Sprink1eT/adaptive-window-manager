"""wm.arrange.apply 单元测试：全部使用假后端，Linux 可运行。"""

from __future__ import annotations

from dataclasses import replace

import pytest

from wm.arrange import apply as apply_mod
from wm.arrange.apply import ApplyResult, apply_plan
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    InteractionMode,
    LayoutCandidate,
    MonitorInfo,
    PrivacyLevel,
    Rect,
    SizeEnvelope,
    SizeTier,
    WindowInfo,
    WindowPlacement,
    WindowRole,
    WindowTraits,
)

WORK = Rect(0, 0, 2000, 1000)


@pytest.fixture(autouse=True)
def _no_settle_sleep(monkeypatch: pytest.MonkeyPatch) -> None:
    """测试里不要真的等待窗口稳定。"""
    monkeypatch.setattr(apply_mod, "_SETTLE_INTERVAL_S", 0.0)


class FakeBackend:
    """记录调用顺序的假后端，可配置最小尺寸、拒绝访问与异常注入。"""

    def __init__(self, rects: dict[int, Rect]) -> None:
        self.rects = dict(rects)
        self.calls: list[tuple[str, int]] = []
        self.min_sizes: dict[int, tuple[int, int]] = {}
        self.denied: set[int] = set()
        self.boom_on: int | None = None
        self.maximized: set[int] = set()
        self.undo_pushed: list[list[int]] = []
        self.undo_popped = 0
        self.undo_discarded = 0
        self._snapshot: dict[int, Rect] = {}
        self._max_snapshot: set[int] = set()

    def get_window_rect(self, hwnd: int) -> Rect:
        return self.rects[hwnd]

    def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
        self.calls.append(("set", hwnd))
        if hwnd in self.denied:
            raise PermissionError("access denied")
        if hwnd == self.boom_on:
            raise OSError("boom")
        mw, mh = self.min_sizes.get(hwnd, (0, 0))
        self.rects[hwnd] = Rect(rect.x, rect.y, max(rect.width, mw), max(rect.height, mh))
        return True

    def is_maximized(self, hwnd: int) -> bool:
        return hwnd in self.maximized

    def restore_window(self, hwnd: int) -> None:
        self.calls.append(("restore", hwnd))
        self.maximized.discard(hwnd)

    def raise_window(self, hwnd: int) -> None:
        self.calls.append(("raise", hwnd))

    def push_undo(self, hwnds: list[int]) -> None:
        self.undo_pushed.append(list(hwnds))
        self._snapshot = {h: self.rects[h] for h in hwnds}
        self._max_snapshot = self.maximized.intersection(hwnds)

    def discard_undo(self) -> bool:
        self.undo_discarded += 1
        return True

    def extend_undo(self, hwnds: list[int]) -> None:
        self._snapshot.update({h: self.rects[h] for h in hwnds})
        self._max_snapshot.update(self.maximized.intersection(hwnds))

    def retain_undo(self, hwnds: set[int]) -> None:
        self._snapshot = {h: r for h, r in self._snapshot.items() if h in hwnds}
        self._max_snapshot.intersection_update(hwnds)

    def pop_undo(self) -> bool:
        self.undo_popped += 1
        self.rects.update(self._snapshot)
        self.maximized.difference_update(self._snapshot)
        self.maximized.update(self._max_snapshot)
        return True


def _placement(hwnd: int, rect: Rect, **kw: bool) -> WindowPlacement:
    return WindowPlacement(
        hwnd=hwnd, app_id=f"app{hwnd}", rect=rect, role=WindowRole.PRIMARY, tier_index=0, **kw
    )


def _cand(
    *placements: WindowPlacement, stacks: tuple[tuple[int, ...], ...] = ()
) -> LayoutCandidate:
    return LayoutCandidate(
        placements=placements,
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="sig",
        explanation="",
        stack_groups=stacks,
    )


def _win_input(hwnd: int, rect: Rect) -> ArrangeWindowInput:
    mon = MonitorInfo(handle=1, work_area=WORK, dpi=96, resolution=(2000, 1000))
    info = WindowInfo(hwnd, "a.exe", "C", "t", rect, mon, None)
    traits = WindowTraits(
        WindowRole.PRIMARY,
        ContentShape.DOCUMENT,
        InteractionMode.READING,
        PrivacyLevel.NORMAL,
        1.0,
        "rule",
    )
    env = SizeEnvelope(
        f"app{hwnd}", (SizeTier(400, 300, 1000),), HeightRule.FREE, EnvelopeSource.PRESET
    )
    return ArrangeWindowInput(info, traits, env, WindowRole.PRIMARY, 1.0, rect)


def _request(rects: dict[int, Rect]) -> ArrangeRequest:
    return ArrangeRequest(work_area=WORK, windows=tuple(_win_input(h, r) for h, r in rects.items()))


def test_noop_apply_discards_undo_record() -> None:
    """窗口已在目标位置时不留撤销记录（否则“撤销”是空操作）。"""
    start = {1: Rect(10, 10, 900, 900), 2: Rect(950, 10, 900, 900)}
    be = FakeBackend(start)
    cand = _cand(_placement(1, start[1]), _placement(2, start[2]))
    res = apply_plan(cand, _request(start), backend=be)
    assert not res.applied_hwnds
    assert res.undo_group_id is None
    assert be.undo_discarded == 1


def test_normal_apply() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = FakeBackend(start)
    t1, t2 = Rect(10, 10, 900, 900), Rect(950, 10, 900, 900)
    res = apply_plan(_cand(_placement(1, t1), _placement(2, t2)), _request(start), backend=be)
    assert isinstance(res, ApplyResult)
    assert res.rounds == 1 and not res.re_solved
    assert set(res.applied_hwnds) == {1, 2}
    assert be.rects[1] == t1 and be.rects[2] == t2
    assert res.final_rects == {1: t1, 2: t2}
    assert res.undo_group_id is not None
    assert be.undo_pushed == [[1, 2]]


@pytest.mark.parametrize("count", [2, 3])
def test_stack_registration_excludes_denied_windows(count: int) -> None:
    start = {h: Rect(h * 600, 0, 400, 400) for h in range(1, count + 1)}
    be = FakeBackend(start)
    be.denied.add(2)
    cand = _cand(
        *(_placement(h, Rect(10 * h, 10 * h, 500, 500)) for h in start),
        stacks=(tuple(start),),
    )
    cycler = apply_mod.get_shared_stack_cycler()
    cycler.clear()

    result = apply_plan(cand, backend=be)

    assert result.failed_hwnds == (2,)
    assert 2 not in result.final_rects
    expected = ((1, 3),) if count == 3 else ()
    assert cycler.groups == expected
    if count == 3:
        windows = [_win_input(h, be.rects[h]).window for h in (1, 3)]
        target = cycler.resolve_next(1, windows)
        assert target is not None and target.hwnd == 3


def test_unplaced_untouched() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = FakeBackend(start)
    cand = _cand(
        _placement(1, Rect(5, 5, 400, 400)), _placement(2, Rect(0, 0, 1, 1), unplaced=True)
    )
    res = apply_plan(cand, _request(start), backend=be)
    assert be.rects[2] == start[2]
    assert res.skipped_hwnds == (2,)
    assert be.undo_pushed == [[1]]
    later = Rect(700, 20, 500, 500)
    be.rects[2] = later
    be.pop_undo()
    assert be.rects[2] == later


def test_min_size_triggers_resolve() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = FakeBackend(start)
    be.min_sizes[1] = (700, 500)
    seen: list[ArrangeRequest] = []

    def resolver(req: ArrangeRequest) -> ArrangePlan:
        seen.append(req)
        w1 = next(w for w in req.windows if w.hwnd == 1)
        assert w1.envelope.min_size == (700, 500)
        assert w1.window.min_size == (700, 500)
        return ArrangePlan(
            (_cand(_placement(1, Rect(0, 0, 700, 500)), _placement(2, Rect(720, 0, 600, 500))),)
        )

    first = _cand(_placement(1, Rect(0, 0, 400, 500)), _placement(2, Rect(420, 0, 600, 500)))
    res = apply_plan(first, _request(start), backend=be, re_solver=resolver)
    assert res.rounds == 2 and res.re_solved
    assert len(seen) == 1
    assert be.rects[1] == Rect(0, 0, 700, 500)
    assert be.rects[2] == Rect(720, 0, 600, 500)
    assert res.final_rects == {1: Rect(0, 0, 700, 500), 2: Rect(720, 0, 600, 500)}
    assert set(res.applied_hwnds) == {1, 2}
    assert res.failed_hwnds == ()


def test_access_denied_becomes_obstacle() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = FakeBackend(start)
    be.denied.add(2)
    captured: list[ArrangeRequest] = []

    def resolver(req: ArrangeRequest) -> ArrangePlan:
        captured.append(req)
        return ArrangePlan((_cand(_placement(1, Rect(0, 0, 580, 500))),))

    first = _cand(_placement(1, Rect(0, 0, 800, 500)), _placement(2, Rect(820, 0, 600, 500)))
    res = apply_plan(first, _request(start), backend=be, re_solver=resolver)
    assert res.failed_hwnds == (2,)
    assert 2 in res.errors
    assert res.re_solved and res.rounds == 2
    assert captured[0].obstacles == (start[2],)
    assert [w.hwnd for w in captured[0].windows] == [1]
    assert res.applied_hwnds == (1,)
    assert be.rects[1] == Rect(0, 0, 580, 500)
    assert res.final_rects == {1: Rect(0, 0, 580, 500)}
    assert be.rects[2] == start[2]


def test_shrink_before_grow_and_restore_first() -> None:
    start = {
        1: Rect(0, 0, 400, 400),  # 要放大
        2: Rect(0, 0, 1800, 900),  # 要缩小
        3: Rect(0, 0, 1900, 950),  # 最大化
    }
    be = FakeBackend(start)
    be.maximized.add(3)
    cand = _cand(
        _placement(1, Rect(0, 0, 1000, 800)),
        _placement(2, Rect(0, 0, 600, 600)),
        _placement(3, Rect(0, 0, 500, 500)),
    )
    apply_plan(cand, _request(start), backend=be)
    order = [c for c in be.calls if c[0] in ("set", "restore")]
    assert order[0] == ("restore", 3)
    sets = [h for kind, h in order if kind == "set"]
    assert sets.index(2) < sets.index(1)
    assert sets.index(3) < sets.index(1)


def test_exception_rolls_back_group() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = FakeBackend(start)
    be.boom_on = 2
    cand = _cand(_placement(1, Rect(10, 10, 300, 300)), _placement(2, Rect(400, 10, 300, 300)))
    res = apply_plan(cand, _request(start), backend=be)
    assert res.undo_group_id is None
    assert res.applied_hwnds == ()
    assert res.final_rects == {}
    assert be.undo_popped == 1
    assert be.rects == start


def test_exception_rollback_without_undo_support() -> None:
    """后端没有 push_undo/pop_undo 时按记录的原始矩形手工还原。"""

    class Plain:
        def __init__(self) -> None:
            self.rects = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}

        def get_window_rect(self, hwnd: int) -> Rect:
            return self.rects[hwnd]

        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            if hwnd == 2 and rect.width == 300:
                raise OSError("boom")
            self.rects[hwnd] = rect
            return True

    be = Plain()
    orig = dict(be.rects)
    cand = _cand(_placement(1, Rect(10, 10, 300, 300)), _placement(2, Rect(400, 10, 300, 300)))
    res = apply_plan(cand, backend=be)
    assert res.undo_group_id is None
    assert be.rects == orig


def test_stack_group_raised_recent_on_top() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = FakeBackend(start)
    r = Rect(10, 10, 700, 700)
    cand = _cand(_placement(1, r, stacked=True), _placement(2, r, stacked=True), stacks=((1, 2),))
    apply_plan(cand, _request(start), backend=be)
    raised = [h for kind, h in be.calls if kind == "raise"]
    assert raised == [2, 1]  # 最近使用的 1 最后抬起，位于最上


def test_max_rounds_limits_resolves() -> None:
    start = {1: Rect(0, 0, 500, 500)}
    be = FakeBackend(start)
    be.min_sizes[1] = (900, 900)
    calls = 0

    def resolver(req: ArrangeRequest) -> ArrangePlan:
        nonlocal calls
        calls += 1
        return ArrangePlan((_cand(_placement(1, Rect(0, 0, 100, 100))),))

    res = apply_plan(
        _cand(_placement(1, Rect(0, 0, 100, 100))),
        _request(start),
        backend=be,
        re_solver=resolver,
        max_rounds=2,
    )
    assert res.rounds == 2 and calls == 1
    assert 1 in res.errors  # 最终仍有偏差，被记录


def test_empty_candidate_needs_no_backend() -> None:
    res = apply_plan(_cand())
    assert res == ApplyResult()


def test_signature_preserved() -> None:
    import inspect

    sig = inspect.signature(apply_plan)
    assert list(sig.parameters) == [
        "candidate",
        "request",
        "backend",
        "re_solver",
        "max_rounds",
        "edited",
    ]
    assert replace(ApplyResult(), rounds=1).rounds == 1


def test_maximized_no_geometry_change_keeps_undo() -> None:
    start = {1: Rect(10, 10, 500, 500)}
    be = FakeBackend(start)
    be.maximized.add(1)
    result = apply_plan(_cand(_placement(1, start[1])), backend=be)
    assert result.undo_group_id is not None
    assert be.undo_discarded == 0
    assert be.pop_undo()
    assert 1 in be.maximized


def test_resolve_new_window_is_in_undo_group() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = FakeBackend(start)
    be.min_sizes[1] = (700, 500)
    first = _cand(_placement(1, Rect(0, 0, 400, 500)), _placement(2, start[2], unplaced=True))
    second = _cand(_placement(1, Rect(0, 0, 700, 500)), _placement(2, Rect(800, 0, 400, 500)))
    result = apply_plan(
        first, _request(start), backend=be, re_solver=lambda _: ArrangePlan((second,))
    )
    assert result.re_solved
    be.pop_undo()
    assert be.rects == start


def test_resolve_new_window_rolls_back_after_move_exception() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}

    class FailingBackend(FakeBackend):
        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            result = super().set_window_rect(hwnd, rect)
            if hwnd == 2:
                raise OSError("failure after move")
            return result

    be = FailingBackend(start)
    be.min_sizes[1] = (700, 500)
    first = _cand(_placement(1, Rect(0, 0, 400, 500)), _placement(2, start[2], unplaced=True))
    second = _cand(_placement(1, Rect(0, 0, 700, 500)), _placement(2, Rect(800, 0, 400, 500)))
    result = apply_plan(
        first, _request(start), backend=be, re_solver=lambda _: ArrangePlan((second,))
    )
    assert result.undo_group_id is None
    assert be.undo_popped == 1
    assert be.rects == start


@pytest.mark.parametrize("mode", ["false", "exception"])
def test_failed_pop_reports_and_falls_back(mode: str, caplog: pytest.LogCaptureFixture) -> None:
    class BrokenUndo(FakeBackend):
        def pop_undo(self) -> bool:
            if mode == "exception":
                raise RuntimeError("pop failed")
            return False

        def restore_undo_snapshot(self) -> None:
            self.rects.update(self._snapshot)
            self.maximized.update(self._max_snapshot)

    start = {1: Rect(0, 0, 500, 500)}
    be = BrokenUndo(start)
    be.maximized.add(1)
    be.boom_on = 1
    result = apply_plan(_cand(_placement(1, Rect(20, 20, 300, 300))), backend=be)
    assert be.rects == start and 1 in be.maximized
    assert "boom" in str(result.errors) and "撤销" in str(result.errors)
    assert "撤销" in caplog.text


def test_finalization_exception_rolls_back(monkeypatch: pytest.MonkeyPatch) -> None:
    start = {1: Rect(0, 0, 500, 500)}
    be = FakeBackend(start)
    monkeypatch.setattr(apply_mod._SHARED_STACK_CYCLER, "clear", lambda: 1 / 0)
    result = apply_plan(_cand(_placement(1, Rect(20, 20, 300, 300))), backend=be)
    assert "ZeroDivisionError" in str(result.errors)
    assert be.rects == start


def test_clamped_to_original_discards_undo() -> None:
    start = {1: Rect(0, 0, 700, 500)}
    be = FakeBackend(start)
    be.min_sizes[1] = (700, 500)
    result = apply_plan(_cand(_placement(1, Rect(0, 0, 400, 500))), backend=be)
    assert result.undo_group_id is None
    assert be.undo_discarded == 1


def test_resolve_unplaced_original_not_undone() -> None:
    start = {1: Rect(0, 0, 700, 500), 2: Rect(800, 0, 500, 500)}
    be = FakeBackend(start)
    be.min_sizes[1] = (700, 500)
    first = _cand(_placement(1, Rect(0, 0, 400, 500)), _placement(2, Rect(900, 0, 500, 500)))
    second = _cand(_placement(1, start[1], unplaced=True), _placement(2, Rect(900, 0, 500, 500)))
    result = apply_plan(
        first, _request(start), backend=be, re_solver=lambda _: ArrangePlan((second,))
    )
    assert result.re_solved
    later = Rect(50, 50, 700, 500)
    be.rects[1] = later
    assert be.pop_undo()
    assert be.rects[1] == later


def test_r1_partial_snapshot_failure_does_not_downgrade_other_showcmd() -> None:
    class Partial(FakeBackend):
        def pop_undo(self) -> bool:
            raise RuntimeError("pop failed")

        def restore_undo_snapshot(self) -> None:
            self.maximized.add(2)
            raise RuntimeError("window 1 denied")

        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            if hwnd == 2 and 2 in self.maximized:
                self.maximized.remove(2)
            return super().set_window_rect(hwnd, rect)

    be = Partial({1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)})
    be.maximized.add(2)
    be.boom_on = 1
    result = apply_plan(
        _cand(_placement(1, Rect(1, 1, 300, 300)), _placement(2, be.rects[2])), backend=be
    )
    assert 2 in be.maximized
    assert "window 1 denied" in str(result.errors)


def test_r3_moved_then_unplaced_is_restored_before_return() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = FakeBackend(start)
    be.min_sizes[2] = (700, 500)
    first = _cand(_placement(1, Rect(50, 50, 400, 400)), _placement(2, Rect(600, 0, 400, 500)))
    second = _cand(_placement(1, start[1], unplaced=True), _placement(2, Rect(600, 0, 700, 500)))
    result = apply_plan(
        first, _request(start), backend=be, re_solver=lambda _: ArrangePlan((second,))
    )
    assert result.re_solved and be.rects[1] == start[1]
    assert 1 not in be._snapshot


def test_r4_minimized_and_maximized_are_distinct() -> None:
    class Modes(FakeBackend):
        mode = 3

        def get_show_cmd(self, hwnd: int) -> int:
            return self.mode

        def raise_window(self, hwnd: int) -> None:
            self.mode = 2

    start = {1: Rect(0, 0, 500, 500)}
    be = Modes(start)
    candidate = _cand(_placement(1, start[1], stacked=True), stacks=((1,),))
    result = apply_plan(candidate, backend=be)
    assert result.undo_group_id is not None


def test_r5_legacy_push_pop_backend_accepts_mixed_changes() -> None:
    class Legacy(FakeBackend):
        retain_undo = None

    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = Legacy(start)
    result = apply_plan(
        _cand(_placement(1, Rect(20, 20, 400, 400)), _placement(2, start[2])), backend=be
    )
    assert result.undo_group_id is not None and be.rects[1] != start[1]


def test_r3_legacy_backend_restores_unplaced_showcmd() -> None:
    class Legacy(FakeBackend):
        retain_undo = None

    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = Legacy(start)
    be.maximized.add(1)
    be.min_sizes[2] = (700, 500)
    first = _cand(_placement(1, Rect(50, 50, 400, 400)), _placement(2, Rect(600, 0, 400, 500)))
    second = _cand(_placement(1, start[1], unplaced=True), _placement(2, Rect(600, 0, 700, 500)))
    result = apply_plan(
        first, _request(start), backend=be, re_solver=lambda _: ArrangePlan((second,))
    )
    assert result.re_solved and be.rects[1] == start[1] and 1 in be.maximized


def test_r6_no_undo_backend_zero_change_has_no_undo_id() -> None:
    class Plain:
        def get_window_rect(self, hwnd: int) -> Rect:
            return Rect(0, 0, 500, 500)

        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            return True

    result = apply_plan(_cand(_placement(1, Rect(0, 0, 500, 500))), backend=Plain())
    assert result.undo_group_id is None


def test_r6_legacy_zero_change_preserves_previous_undo_group() -> None:
    class Legacy:
        def __init__(self) -> None:
            self.stack = ["previous"]

        def get_window_rect(self, hwnd: int) -> Rect:
            return Rect(0, 0, 500, 500)

        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            return True

        def push_undo(self, hwnds: list[int]) -> None:
            self.stack.append("current")

        def pop_undo(self) -> bool:
            self.stack.pop()
            return True

    backend = Legacy()
    result = apply_plan(_cand(_placement(1, Rect(0, 0, 500, 500))), backend=backend)
    assert result.undo_group_id is None
    assert backend.stack == ["previous"]


def _assert_no_overlaps(rects: dict[int, Rect]) -> None:
    from itertools import combinations

    from wm.arrange.geom import rects_overlap

    assert all(not rects_overlap(a, b) for a, b in combinations(rects.values(), 2))


@pytest.mark.parametrize("edited", [frozenset(), frozenset({2})])
def test_real_solver_releases_space_for_minimum(
    edited: frozenset[int], caplog: pytest.LogCaptureFixture
) -> None:
    import logging

    targets = {1: Rect(0, 0, 400, 1000), 2: Rect(400, 0, 900, 1000), 3: Rect(1300, 0, 600, 1000)}
    start = {h: replace(r, y=20) for h, r in targets.items()}
    backend = FakeBackend(start)
    backend.min_sizes[1] = (900, 300)
    request = replace(_request(start), margin=0, gap=0)
    with caplog.at_level(logging.INFO, logger=apply_mod.__name__):
        result = apply_plan(
            _cand(*(_placement(h, r) for h, r in targets.items())),
            request,
            backend=backend,
            edited=edited,
        )
    assert result.re_solved and set(result.final_rects) == set(targets)
    assert result.final_rects[1].width >= 900
    assert result.final_rects[2] != targets[2]
    _assert_no_overlaps(result.final_rects)
    assert ("放开编辑位置" in caplog.text) == bool(edited)
    assert backend.pop_undo() and backend.rects == start


def test_real_solver_keeps_other_edit_when_edited_window_is_too_small() -> None:
    targets = {1: Rect(0, 0, 400, 1000), 2: Rect(1300, 0, 600, 1000)}
    start = {h: replace(r, y=20) for h, r in targets.items()}
    backend = FakeBackend(start)
    backend.min_sizes[1] = (900, 300)
    result = apply_plan(
        _cand(*(_placement(h, r) for h, r in targets.items())),
        replace(_request(start), margin=0, gap=0),
        backend=backend,
        edited=frozenset({1, 2}),
    )
    assert result.re_solved and set(result.final_rects) == set(targets)
    assert result.final_rects[1].width >= 900
    assert result.final_rects[2] == targets[2]
    _assert_no_overlaps(result.final_rects)


def test_real_solver_no_solution_does_not_release_edits(caplog: pytest.LogCaptureFixture) -> None:
    import logging

    targets = {1: Rect(0, 0, 400, 1000), 2: Rect(1000, 0, 1000, 1000)}
    start = {h: replace(r, y=20) for h, r in targets.items()}
    backend = FakeBackend(start)
    backend.min_sizes[1] = (2200, 300)
    with caplog.at_level(logging.INFO, logger=apply_mod.__name__):
        result = apply_plan(
            _cand(*(_placement(h, r) for h, r in targets.items())),
            replace(_request(start), margin=0, gap=0),
            backend=backend,
            edited=frozenset({2}),
        )
    assert result.re_solved and result.final_rects[2] == targets[2]
    assert "放开编辑位置" not in caplog.text
    _assert_no_overlaps(result.final_rects)


def test_resolve_preserves_unchanged_stack_cycle() -> None:
    start = {1: Rect(0, 0, 400, 400), 2: Rect(20, 20, 400, 400), 3: Rect(1500, 0, 400, 400)}
    targets = {1: Rect(50, 50, 500, 500), 2: Rect(70, 70, 500, 500), 3: Rect(1400, 0, 400, 400)}
    backend = FakeBackend(start)
    backend.denied.add(3)
    candidate = _cand(
        *(_placement(h, r, stacked=h in (1, 2)) for h, r in targets.items()), stacks=((1, 2),)
    )
    cycler = apply_mod.get_shared_stack_cycler()
    cycler.clear()
    result = apply_plan(candidate, _request(start), backend=backend, edited=frozenset({1, 2}))
    assert (
        result.re_solved
        and result.final_rects[1] == targets[1]
        and result.final_rects[2] == targets[2]
    )
    assert cycler.groups == ((1, 2),)
    windows = [_win_input(h, backend.rects[h]).window for h in (1, 2)]
    target = cycler.resolve_next(1, windows)
    assert target is not None and target.hwnd == 2


def test_resolve_preserves_stack_with_one_pixel_readback_difference() -> None:
    class OffsetBackend(FakeBackend):
        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            if hwnd in (1, 2):
                rect = replace(rect, x=rect.x + 1)
            return super().set_window_rect(hwnd, rect)

    start = {1: Rect(0, 0, 400, 400), 2: Rect(20, 20, 400, 400), 3: Rect(1500, 0, 400, 400)}
    targets = {1: Rect(50, 50, 500, 500), 2: Rect(70, 70, 500, 500), 3: Rect(1400, 0, 400, 400)}
    backend = OffsetBackend(start)
    backend.denied.add(3)
    candidate = _cand(
        *(_placement(h, r, stacked=h in (1, 2)) for h, r in targets.items()), stacks=((1, 2),)
    )
    cycler = apply_mod.get_shared_stack_cycler()
    cycler.clear()
    result = apply_plan(candidate, _request(start), backend=backend, edited=frozenset({1, 2}))
    assert result.re_solved
    assert result.final_rects[1] == replace(targets[1], x=targets[1].x + 1)
    assert result.final_rects[2] == replace(targets[2], x=targets[2].x + 1)
    assert cycler.groups == ((1, 2),)


class _NoExtendLegacy(FakeBackend):
    """只有 push/pop 的旧后端：不能把重解新纳入的窗口追加进撤销组。"""

    extend_undo = None


def test_p1_legacy_new_window_never_moved_in_later_rounds() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = _NoExtendLegacy(start)
    be.min_sizes[1] = (700, 500)
    first = _cand(_placement(1, Rect(0, 0, 400, 500)), _placement(2, start[2], unplaced=True))
    second = _cand(_placement(1, Rect(0, 0, 400, 500)), _placement(2, Rect(800, 0, 400, 500)))
    result = apply_plan(
        first,
        _request(start),
        backend=be,
        re_solver=lambda _: ArrangePlan((second,)),
        max_rounds=3,
    )
    assert result.rounds == 3
    assert ("set", 2) not in be.calls and be.rects[2] == start[2]
    assert 2 in result.failed_hwnds and 2 not in result.applied_hwnds


def test_p1_legacy_new_window_not_raised_in_stack() -> None:
    start = {1: Rect(0, 0, 500, 500), 2: Rect(600, 0, 500, 500)}
    be = _NoExtendLegacy(start)
    be.min_sizes[1] = (700, 500)
    first = _cand(_placement(1, Rect(0, 0, 400, 500)), _placement(2, start[2], unplaced=True))
    second = _cand(
        _placement(1, Rect(0, 0, 700, 500)),
        _placement(2, Rect(800, 0, 400, 500), stacked=True),
        stacks=((2,),),
    )
    apply_plan(first, _request(start), backend=be, re_solver=lambda _: ArrangePlan((second,)))
    assert ("raise", 2) not in be.calls
    assert ("set", 2) not in be.calls


def test_apply_plan_logs_per_window_summary(caplog) -> None:  # type: ignore[no-untyped-def]
    """应用结束时有一行汇总日志，列出每个窗口的结果，方便真机定位。"""
    import logging

    backend = FakeBackend({1: Rect(0, 0, 100, 100), 2: Rect(200, 0, 100, 100)})
    cand = _cand(
        _placement(1, Rect(10, 10, 100, 100)), _placement(2, Rect(0, 0, 1, 1), unplaced=True)
    )
    with caplog.at_level(logging.INFO, logger="wm.arrange.apply"):
        apply_plan(cand, backend=backend)
    text = " ".join(r.getMessage() for r in caplog.records if "排布应用结果" in r.getMessage())
    assert "0x1(?)=moved" in text
    assert "0x2(?)=unplaced" in text
