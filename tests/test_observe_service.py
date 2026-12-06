"""日常观察服务与流水线：假来源、假桌面、真实学习器，端到端验证（Linux 可跑）。"""

from __future__ import annotations

from typing import Any

from wm.arrange.runner import ArrangeRunner
from wm.learn import Learner
from wm.observe import DesktopState, DesktopWindow, Snapshot
from wm.observe.samples import ApplyContext
from wm.observe.service import ObservationPipeline, ObserverService, start_observer
from wm.observe.source import SourceEvent
from wm.settings import Settings
from wm.types import MonitorInfo, Rect, WindowInfo

WORK = Rect(0, 0, 2560, 1392)
MON = MonitorInfo(handle=1, work_area=WORK, dpi=96, resolution=(2560, 1440))
PROCS = {1: "msedge.exe", 2: "code.exe", 3: "wechat.exe"}
BEFORE = {1: Rect(40, 40, 800, 600), 2: Rect(900, 40, 800, 600), 3: Rect(40, 700, 700, 500)}
AFTER = {1: Rect(1200, 40, 1300, 1300), 2: Rect(40, 40, 1100, 800), 3: Rect(40, 880, 1100, 460)}
USER = {1: Rect(40, 40, 1500, 1300), 2: Rect(1600, 40, 900, 700), 3: Rect(1600, 800, 900, 540)}


class Clock:
    def __init__(self) -> None:
        self.t = 0.0

    def __call__(self) -> float:
        return self.t


def desktop(rects: dict[int, Rect]) -> DesktopState:
    wins = tuple(DesktopWindow(h, PROCS[h], r) for h, r in rects.items())
    return DesktopState(wins, WORK, (2560, 1440), 96, "msedge.exe")


def win_infos(rects: dict[int, Rect]) -> list[WindowInfo]:
    return [WindowInfo(h, PROCS[h], "Cls", "title", r, MON, None) for h, r in rects.items()]


def make_runner(learner: Learner, rects: dict[int, Rect]) -> ArrangeRunner:
    return ArrangeRunner(
        settings_getter=Settings,
        list_windows_fn=lambda: win_infos(rects),
        get_foreground_fn=lambda: win_infos(rects)[0],
        is_minimized_fn=lambda _h: False,
        is_maximized_fn=lambda _h: False,
        is_topmost_fn=lambda _h: False,
        is_noactivate_fn=lambda _h: False,
        get_normal_rect_fn=lambda _h: None,
        learner=learner,
    )


class FakeSource:
    def __init__(self) -> None:
        self.started = False
        self.stopped = False
        self.cb: Any = None

    def start(self, on_event: Any) -> None:
        self.started, self.cb = True, on_event

    def stop(self) -> None:
        self.stopped = True


def run_until_snapshot(
    svc: ObserverService, clock: Clock, start: float, end: float
) -> Snapshot | None:
    t = start
    while t <= end:
        clock.t = t
        snap = svc.step()
        if snap is not None:
            return snap
        t += 0.5
    return None


def test_build_request_for_observation_has_no_side_effects() -> None:
    learner = Learner(":memory:")
    runner = make_runner(learner, USER)
    req = runner.build_request_sync(for_observation=True)
    assert req is not None and {w.hwnd for w in req.windows} == {1, 2, 3}
    assert runner._recent_moves._last_rects == {}  # 没动“最近手动移动”追踪
    assert runner.learner is learner


def test_service_end_to_end_records_observation() -> None:
    clock = Clock()
    learner = Learner(":memory:", clock=clock)
    state = {"rects": dict(BEFORE)}
    runner = make_runner(learner, USER)
    pipeline = ObservationPipeline(
        learner=learner,
        build_request=lambda env: runner.build_request_sync(
            envelope_store=env, for_observation=True
        ),
        run_async=lambda fn: fn(),
    )
    svc = ObserverService(
        desktop_provider=lambda: desktop(state["rects"]),
        on_snapshot=pipeline.on_snapshot,
        observing=learner.observing,
        clock=clock,
    )
    clock.t = 0.0
    assert svc.step() is None
    state["rects"] = dict(USER)  # 用户手摆三个窗口
    snap = run_until_snapshot(svc, clock, 10.0, 25.0)
    assert snap is not None and snap.adjusted_count == 3
    assert learner.observations.count() == 1
    obs = learner.recent_observations(1)[0]
    assert obs.kind == "from_scratch" and 0 < obs.gain <= 0.7
    assert learner.weights_learner.history_size == 1
    assert learner.recent_summary()["recent"][0]["app_ids"] == [
        "code.exe",
        "msedge.exe",
        "wechat.exe",
    ]


def test_pause_blocks_collection_and_resumes() -> None:
    clock = Clock()
    learner = Learner(":memory:", clock=clock)
    learner.pause(100.0, now=0.0)
    state = {"rects": dict(BEFORE)}
    svc = ObserverService(
        desktop_provider=lambda: desktop(state["rects"]),
        on_snapshot=lambda _s: None,
        observing=learner.observing,
        clock=clock,
    )
    clock.t = 0.0
    svc.step()
    state["rects"] = dict(USER)
    assert run_until_snapshot(svc, clock, 10.0, 60.0) is None  # 暂停期间不产出


def test_set_self_moving_suppresses_snapshot() -> None:
    clock = Clock()
    state = {"rects": dict(BEFORE)}
    got: list[Snapshot] = []
    svc = ObserverService(
        desktop_provider=lambda: desktop(state["rects"]), on_snapshot=got.append, clock=clock
    )
    clock.t = 0.0
    svc.step()
    clock.t = 5.0
    svc.set_self_moving(True)
    state["rects"] = dict(AFTER)
    clock.t = 5.5
    svc.step()
    svc.set_self_moving(False)
    assert run_until_snapshot(svc, clock, 6.0, 40.0) is None
    assert got == []


def test_pipeline_uses_apply_context_for_gain() -> None:
    clock = Clock()
    learner = Learner(":memory:", clock=clock)
    runner = make_runner(learner, USER)
    ctx = ApplyContext(applied_at=90.0, before_rects=BEFORE, after_rects=AFTER)
    pipeline = ObservationPipeline(
        learner=learner,
        build_request=lambda env: runner.build_request_sync(
            envelope_store=env, for_observation=True
        ),
        get_context=lambda: ctx,
        run_async=lambda fn: fn(),
    )
    from wm.arrange.geom import normalize_rect
    from wm.observe import SnapshotWindow

    wins = tuple(
        SnapshotWindow(h, PROCS[h], normalize_rect(r, WORK), z, h == 1)
        for z, (h, r) in enumerate(USER.items())
    )
    snap = Snapshot(120.0, 100.0, 101.0, wins, WORK, (2560, 1440), 96)
    pipeline.on_snapshot(snap)
    obs = learner.recent_observations(1)[0]
    assert obs.kind == "auto_adjust" and obs.gain <= 1.0 + 1e-9


def test_pipeline_swallows_errors() -> None:
    learner = Learner(":memory:")

    def boom(_env: Any) -> Any:
        raise RuntimeError("采集失败")

    pipeline = ObservationPipeline(learner=learner, build_request=boom, run_async=lambda fn: fn())
    snap = Snapshot(1.0, 0.0, 0.5, (), WORK, (2560, 1440), 96)
    pipeline.on_snapshot(snap)  # 不抛异常
    assert learner.observations.count() == 0


def test_source_event_wakes_and_feeds_movesizeend() -> None:
    clock = Clock()
    src = FakeSource()
    svc = ObserverService(
        desktop_provider=lambda: desktop(BEFORE),
        on_snapshot=lambda _s: None,
        source=src,
        clock=clock,
    )
    svc.on_source_event(1, SourceEvent.MOVESIZEEND)
    svc.on_source_event(1, SourceEvent.LOCATION)
    assert svc._hints[1] is SourceEvent.MOVESIZEEND  # 不被后到的 LOCATION 覆盖
    svc.step()
    assert svc._hints == {}


def test_start_stop_thread_and_source() -> None:
    src = FakeSource()
    svc = ObserverService(
        desktop_provider=lambda: None, on_snapshot=lambda _s: None, source=src, interval_s=0.05
    )
    svc.start()
    assert src.started
    svc.stop()
    assert src.stopped


def test_start_observer_wires_runner_and_fails_soft() -> None:
    learner = Learner(":memory:")
    runner = make_runner(learner, USER)
    src = FakeSource()
    svc = start_observer(
        runner, dispatch_to_main=lambda fn: fn(), desktop_provider=lambda: None, source=src
    )
    assert svc is not None and src.started
    # 排布应用期间，runner 会通知观察器“正在自己搬窗口”
    runner._notify_apply_state(True)
    assert svc.detector._self_moving is True
    runner._notify_apply_state(False)
    assert svc.detector._self_moving is False
    svc.stop()
    # 没有学习器能力（NullLearner）或运行器不合格：返回 None，不抛异常
    assert start_observer(object(), dispatch_to_main=lambda fn: fn()) is None
