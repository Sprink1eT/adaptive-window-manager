"""StabilityDetector 与位置事件来源的单元测试（纯逻辑，时间由参数传入）。"""

from __future__ import annotations

from dataclasses import replace

from wm.observe import (
    DesktopState,
    DesktopWindow,
    EventKind,
    Snapshot,
    StabilityDetector,
    WindowEvent,
)
from wm.observe.source import SourceEvent, WinEventLocationSource
from wm.types import Rect

WORK = Rect(0, 0, 2560, 1400)
A0 = Rect(0, 0, 1000, 700)
B0 = Rect(1000, 0, 1000, 700)


def win(hwnd: int, rect: Rect, app: str | None = None, **flags: bool) -> DesktopWindow:
    return DesktopWindow(hwnd, app or f"app{hwnd}.exe", rect, **flags)


def desk(
    *wins: DesktopWindow,
    work: Rect = WORK,
    res: tuple[int, int] = (2560, 1440),
    dpi: int = 96,
    fg: str | None = None,
) -> DesktopState:
    return DesktopState(tuple(wins), work, res, dpi, fg)


A1 = Rect(100, 100, 1000, 700)
B1 = Rect(1300, 200, 1000, 700)


def moved(a: Rect = A1, b: Rect = B1) -> DesktopState:
    return desk(win(1, a), win(2, b))


def start(det: StabilityDetector, state: DesktopState | None = None, t: float = 0.0) -> None:
    """首次 tick：把已有窗口登记为“早已存在”。"""
    assert det.tick(t, state or desk(win(1, A0), win(2, B0))) is None


def drive(det: StabilityDetector, state: DesktopState, t0: float, t1: float) -> Snapshot | None:
    """每 0.5 s 一次 tick 直到 t1，返回首个非空快照。"""
    t = t0
    while t <= t1:
        snap = det.tick(t, state)
        if snap is not None:
            return snap
        t += 0.5
    return None


def test_snapshot_after_quiet_period() -> None:
    det = StabilityDetector()
    start(det)
    state = moved()
    assert det.tick(10.0, state) is None  # 刚动，尚未稳定
    assert drive(det, state, 10.5, 17.5) is None  # 安静不足 8 s
    snap = drive(det, state, 18.0, 19.0)
    assert snap is not None
    assert snap.adjusted_count == 2
    assert snap.first_change_t == 10.0 and snap.last_change_t == 10.0
    assert [w.app_id for w in snap.windows] == ["app1.exe", "app2.exe"]
    assert snap.windows[0].norm_rect == (100 / 2560, 100 / 1400, 1000 / 2560, 700 / 1400)
    assert [w.z_order for w in snap.windows] == [0, 1]
    assert snap.resolution == (2560, 1440) and snap.dpi == 96
    # 取样不含标题等字段
    assert not hasattr(snap.windows[0], "title")


def test_single_window_marked_adjusted_after_settle() -> None:
    det = StabilityDetector()
    start(det)
    state = moved(b=B0)  # 只动窗口 1
    det.tick(10.0, state)
    snap = drive(det, state, 10.5, 20.0)
    assert snap is not None
    adjusted = {w.hwnd: w.adjusted for w in snap.windows}
    assert adjusted == {1: True, 2: False}


def test_movesizeend_event_counts_as_change() -> None:
    det = StabilityDetector()
    start(det)
    state = moved()
    det.feed(WindowEvent(10.0, 1, "app1.exe", state.windows[0].rect, EventKind.MOVESIZEEND))
    det.feed(WindowEvent(10.1, 2, "app2.exe", state.windows[1].rect, EventKind.LOCATION))
    snap = drive(det, state, 10.5, 20.0)
    assert snap is not None and snap.adjusted_count == 2
    assert snap.first_change_t == 10.0 and snap.last_change_t == 10.1


def test_continuous_dragging_delays_snapshot() -> None:
    det = StabilityDetector()
    start(det)
    t = 10.0
    for i in range(30):  # 15 秒内每 0.5 s 都在动
        state = moved(a=Rect(100 + 10 * i, 100, 1000, 700))
        assert det.tick(t, state) is None
        t += 0.5
    assert drive(det, state, t, t + 7.0) is None
    assert drive(det, state, t + 7.5, t + 9.0) is not None


def test_foreground_switch_resets_quiet() -> None:
    det = StabilityDetector()
    start(det, t=0.0)
    det.tick(1.0, desk(win(1, A0), win(2, B0), fg="app1.exe"))
    state = moved()
    det.tick(10.0, replace(state, foreground_app="app1.exe"))
    # 第 15 s 前台切到别的应用：计时重新开始
    assert drive(det, replace(state, foreground_app="app1.exe"), 10.5, 14.5) is None
    det.feed(WindowEvent(15.0, 3, "other.exe", None, EventKind.FOCUS))
    assert drive(det, state, 15.5, 22.5) is None
    assert drive(det, state, 23.0, 24.0) is not None


# ---- 去噪过滤：每条一个测试 ----


def _settle_and_get(det: StabilityDetector, state: DesktopState) -> Snapshot | None:
    det.tick(10.0, state)
    return drive(det, state, 10.5, 20.0)


def test_filter_too_few_windows() -> None:
    det = StabilityDetector()
    start(det, desk(win(1, A0)))
    assert _settle_and_get(det, desk(win(1, Rect(500, 500, 1000, 700)))) is None
    assert det.last_reject == "too_few_windows"


def test_filter_maximized_fullscreen() -> None:
    for flag in ("maximized", "fullscreen"):
        det = StabilityDetector()
        start(det)
        state = desk(
            win(1, Rect(100, 100, 1000, 700), **{flag: True}), win(2, Rect(1300, 200, 1000, 700))
        )
        assert _settle_and_get(det, state) is None, flag
        assert det.last_reject == "maximized_or_fullscreen"


def test_minimized_windows_are_ignored() -> None:
    """桌面上常驻的最小化窗口既不触发拒绝，也不被当作窗口计数/位移。"""
    det = StabilityDetector()
    mini = Rect(-31993, -32000, 146, 28)
    start(det, desk(win(1, A0), win(2, B0), win(3, mini, minimized=True)))
    state = desk(win(1, A1), win(2, B1), win(3, mini, minimized=True))
    snap = _settle_and_get(det, state)
    assert snap is not None, det.last_reject
    assert {w.hwnd for w in snap.windows} == {1, 2}


def test_filter_resolution_dpi_workarea_change() -> None:
    cases = [
        {"res": (1920, 1080)},
        {"dpi": 144},
        {"work": Rect(0, 0, 2560, 1300)},
    ]
    for kwargs in cases:
        det = StabilityDetector()
        start(det)
        det.tick(10.0, moved())  # 用户摆放开始
        changed = (
            replace(moved(), **{"resolution": kwargs.get("res", (2560, 1440))})
            if "res" in kwargs
            else moved()
        )
        if "dpi" in kwargs:
            changed = replace(changed, dpi=144)
        if "work" in kwargs:
            changed = replace(changed, work_area=kwargs["work"])
        assert det.tick(11.0, changed) is None
        assert det.last_reject == "env_changed"
        assert drive(det, changed, 11.5, 30.0) is None, kwargs  # 旧周期作废


def test_filter_self_moving() -> None:
    det = StabilityDetector()
    start(det)
    det.set_self_moving(True, 9.0)
    state = moved()
    det.feed(WindowEvent(10.0, 1, "app1.exe", state.windows[0].rect, EventKind.LOCATION))
    assert det.tick(10.0, state) is None
    det.set_self_moving(False, 11.0)
    assert drive(det, state, 11.5, 40.0) is None  # 自己搬的不产出快照


def test_self_moving_tail_ignores_late_events() -> None:
    det = StabilityDetector()
    start(det)
    det.set_self_moving(True, 9.0)
    det.set_self_moving(False, 10.0)
    state = moved()
    det.tick(10.5, state)  # 结束后 1 s 内才到达的位移也是自己造成的
    assert drive(det, state, 11.0, 40.0) is None


def test_filter_recent_create_ignores_move() -> None:
    det = StabilityDetector()
    start(det)
    # 窗口 3 在 t=10 出现，系统随后 1 s 内又把它挪了位置
    det.tick(10.0, desk(win(1, A0), win(2, B0), win(3, Rect(0, 700, 500, 500))))
    state = desk(win(1, A0), win(2, B0), win(3, Rect(300, 800, 500, 500)))
    det.tick(11.0, state)
    assert drive(det, state, 11.5, 40.0) is None
    # 过了 3 s 宽限期后用户再挪它，才算数
    state2 = desk(win(1, A0), win(2, B0), win(3, Rect(900, 800, 500, 500)))
    det.tick(50.0, state2)
    assert drive(det, state2, 50.5, 62.0) is not None


def test_filter_small_displacement() -> None:
    det = StabilityDetector()
    start(det)
    state = moved(a=Rect(10, 10, 1000, 700), b=Rect(1010, 10, 1000, 700))  # 都只挪 10 px
    assert _settle_and_get(det, state) is None
    assert det.last_reject == "small_displacement"


def test_small_displacement_accumulates_against_baseline() -> None:
    det = StabilityDetector()
    start(det)
    s1 = moved(a=Rect(15, 0, 1000, 700), b=B0)
    assert _settle_and_get(det, s1) is None
    s2 = moved(a=Rect(30, 0, 1000, 700), b=B0)  # 累计 30 px，超过阈值
    det.tick(30.0, s2)
    assert drive(det, s2, 30.5, 45.0) is not None


def test_filter_duplicate_with_previous_snapshot() -> None:
    det = StabilityDetector()
    start(det)
    first = moved()
    assert _settle_and_get(det, first) is not None
    # 位移刚好 24 px（不触发小位移过滤），但与上一条快照 IoU 仍 >0.95
    jump = moved(a=Rect(124, 100, 1000, 700), b=Rect(1324, 200, 1000, 700))
    det.tick(30.0, jump)
    snap = drive(det, jump, 30.5, 45.0)
    assert snap is None
    assert det.last_reject == "duplicate"


def test_undo_after_self_arrange_is_not_duplicate() -> None:
    """排布前的摆法已被记过；排布后用户撤销回到同样的摆法，仍应产出快照（作为“撤销”样本）。"""
    det = StabilityDetector()
    start(det)
    assert _settle_and_get(det, moved()) is not None
    det.set_self_moving(True, 20.0)
    arranged = desk(win(1, A0), win(2, B0))
    det.tick(20.5, arranged)
    det.set_self_moving(False, 21.0)
    det.tick(30.0, arranged)
    det.tick(32.0, moved())  # 用户撤销，回到上一条快照的摆法
    snap = drive(det, moved(), 32.5, 50.0)
    assert snap is not None, det.last_reject


def test_filter_excluded_apps() -> None:
    det = StabilityDetector()
    base = desk(win(1, A0, "taskmgr.exe"), win(2, B0))
    start(det, base)
    moved_state = desk(
        win(1, Rect(100, 100, 1000, 700), "taskmgr.exe"), win(2, Rect(1300, 200, 1000, 700))
    )
    # 任务管理器被排除后只剩 1 个窗口
    assert _settle_and_get(det, moved_state) is None
    assert det.last_reject == "too_few_windows"
    # 排除名单里的窗口不会出现在快照里
    det2 = StabilityDetector()
    three = desk(win(1, A0, "taskmgr.exe"), win(2, B0), win(3, Rect(0, 700, 800, 600)))
    start(det2, three)
    moved3 = desk(
        win(1, A0, "taskmgr.exe"),
        win(2, Rect(1300, 200, 1000, 700)),
        win(3, Rect(300, 800, 800, 600)),
    )
    snap = _settle_and_get(det2, moved3)
    assert snap is not None
    assert {w.app_id for w in snap.windows} == {"app2.exe", "app3.exe"}


def test_one_snapshot_per_quiet_period() -> None:
    det = StabilityDetector()
    start(det)
    state = moved()
    assert _settle_and_get(det, state) is not None
    assert drive(det, state, 21.0, 60.0) is None  # 没有新操作不会重复产出


def test_reset_discards_progress() -> None:
    det = StabilityDetector()
    start(det)
    det.tick(10.0, moved())
    det.reset()
    assert drive(det, moved(), 10.5, 40.0) is None


# ---- 事件来源 ----


def test_location_source_safe_off_windows() -> None:
    src = WinEventLocationSource()
    got: list[tuple[int, SourceEvent]] = []
    src.start(lambda h, k: got.append((h, k)))
    src.stop()
    assert src.using_hook is False
