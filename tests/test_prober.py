"""wm.prober 单元测试：搜索策略纯函数 + 用模拟窗口跑完整探测流程。

模拟窗口的规则：宽度小于某个阈值时“出现横向滚动条”，这样不需要真实 Windows 窗口
就能验证搜索能收敛到阈值附近、取消会还原、预算上限生效等行为。
"""

from __future__ import annotations

import threading
from collections.abc import Callable
from typing import Any

import pytest

from wm.prober import (
    NEG_INF,
    HeightSearch,
    ProbeConfig,
    Prober,
    WidthSearch,
    area_reduction_pct,
    place_rect,
    size_bounds,
)
from wm.scorer import ScoreInput
from wm.types import MonitorInfo, ProfileSource, Rect, WindowInfo
from wm.uia import UiaSignals

WORK = Rect(0, 0, 2560, 1392)
DEFAULT_RECT = Rect(100, 50, 1800, 1000)


def make_win(
    rect: Rect = DEFAULT_RECT,
    *,
    dpi: int = 96,
    min_size: tuple[int, int] | None = None,
    process: str = "notepad.exe",
    cls: str = "Notepad",
) -> WindowInfo:
    return WindowInfo(
        hwnd=0x1234,
        process_name=process,
        class_name=cls,
        title="t",
        rect=rect,
        monitor=MonitorInfo(handle=1, work_area=WORK, dpi=dpi, resolution=(2560, 1440)),
        min_size=min_size,
    )


def run_width_search(search: WidthSearch, feasible: Callable[[int], bool]) -> int:
    steps = 0
    while (w := search.next_width()) is not None:
        search.tell(w, feasible(w))
        steps += 1
        assert steps < 100
    return steps


# ---------------------------------------------------------------------------
# 纯函数
# ---------------------------------------------------------------------------


def test_place_rect_keeps_origin_and_clamps_into_work_area() -> None:
    origin = Rect(2000, 1000, 400, 300)
    r = place_rect(origin, 1000, 800, WORK)
    assert (r.width, r.height) == (1000, 800)
    assert r.x + r.width <= WORK.width and r.y + r.height <= WORK.height
    # 原位放得下时保持左上角
    assert place_rect(Rect(10, 20, 100, 100), 300, 200, WORK) == Rect(10, 20, 300, 200)
    # 比工作区还大时收缩到工作区
    big = place_rect(Rect(0, 0, 1, 1), 5000, 5000, WORK)
    assert (big.width, big.height) == (WORK.width, WORK.height)
    # 工作区无效时原样返回
    assert place_rect(Rect(5, 5, 1, 1), 50, 60, Rect(0, 0, 0, 0)) == Rect(5, 5, 50, 60)


def test_size_bounds_scales_with_dpi_and_respects_min_size() -> None:
    cfg = ProbeConfig()
    min_w, max_w, min_h, max_h = size_bounds(make_win(dpi=144), cfg)
    assert (min_w, min_h) == (720, 540)
    assert max_w == WORK.width
    assert max_h == round(WORK.height * 0.9)
    min_w, _, min_h, _ = size_bounds(make_win(min_size=(900, 100)), cfg)
    assert (min_w, min_h) == (900, 360)


def test_area_reduction_pct() -> None:
    assert area_reduction_pct(Rect(0, 0, 100, 100), Rect(0, 0, 50, 100)) == pytest.approx(50.0)
    assert area_reduction_pct(Rect(0, 0, 0, 0), Rect(0, 0, 50, 100)) == 0.0


def test_probe_config_validation() -> None:
    with pytest.raises(ValueError):
        ProbeConfig(coarse_step=1.5)
    with pytest.raises(ValueError):
        ProbeConfig(max_steps=0)


# ---------------------------------------------------------------------------
# 宽度搜索
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("threshold", [700, 1013, 1500, 1790])
def test_width_search_converges_to_threshold(threshold: int) -> None:
    search = WidthSearch(1800, 480, 2560)
    steps = run_width_search(search, lambda w: w >= threshold)
    assert search.result is not None
    assert threshold <= search.result < threshold + 16
    assert steps <= 20


def test_width_search_hits_lower_bound_when_always_feasible() -> None:
    search = WidthSearch(1800, 480, 2560)
    run_width_search(search, lambda w: True)
    assert search.result == 480


def test_width_search_grows_when_start_is_infeasible() -> None:
    search = WidthSearch(800, 480, 2560)
    run_width_search(search, lambda w: w >= 1200)
    assert search.result is not None
    assert 1200 <= search.result < 1216


def test_width_search_none_when_never_feasible() -> None:
    search = WidthSearch(800, 480, 2560)
    run_width_search(search, lambda w: False)
    assert search.result is None
    assert search.done


def test_width_search_stops_when_app_refuses_to_shrink() -> None:
    """应用最小宽度 1000：请求更窄时读回仍是 1000，搜索应立即结束而不是反复尝试。"""
    search = WidthSearch(1800, 480, 2560)
    steps = 0
    while (w := search.next_width()) is not None:
        search.tell(max(w, 1000), True)
        steps += 1
    assert search.result == 1000
    assert steps <= 8


def test_width_search_rejects_bad_bounds() -> None:
    with pytest.raises(ValueError):
        WidthSearch(100, 500, 400)


# ---------------------------------------------------------------------------
# 高度搜索
# ---------------------------------------------------------------------------


def run_height_search(search: HeightSearch, f: Callable[[int], float]) -> int:
    steps = 0
    while (h := search.next_height()) is not None:
        search.tell(h, f(h))
        steps += 1
        assert steps < 100
    return steps


def test_height_search_climbs_to_upper_bound_for_increasing_score() -> None:
    search = HeightSearch(800, 360, 1250)
    run_height_search(search, lambda h: h / 1000)
    assert search.best is not None
    assert search.best[0] == 1250


def test_height_search_descends_for_decreasing_score() -> None:
    search = HeightSearch(800, 360, 1250)
    run_height_search(search, lambda h: -h / 1000)
    assert search.best is not None
    assert search.best[0] == 360


def test_height_search_finds_interior_peak() -> None:
    peak = 950
    search = HeightSearch(800, 360, 1250, start_score=-abs(800 - peak) / 1000)
    run_height_search(search, lambda h: -abs(h - peak) / 1000)
    assert search.best is not None
    assert abs(search.best[0] - peak) < 16


def test_height_search_treats_neg_inf_as_worst() -> None:
    search = HeightSearch(800, 360, 1250)
    run_height_search(search, lambda h: NEG_INF if h > 900 else h / 1000)
    assert search.best is not None
    assert 880 <= search.best[0] <= 900


# ---------------------------------------------------------------------------
# 完整探测流程（模拟窗口）
# ---------------------------------------------------------------------------


class FakeBackend:
    """模拟窗口：宽度 < threshold 时出现横向滚动条；可模拟最小尺寸与异常。"""

    def __init__(
        self,
        threshold: int = 1200,
        *,
        min_w: int = 0,
        content_h: int = 5000,
        fail_on_step: int | None = None,
        on_set: Callable[[int], None] | None = None,
    ) -> None:
        self.threshold = threshold
        self.min_w = min_w
        self.content_h = content_h
        self.fail_on_step = fail_on_step
        self.on_set = on_set
        self.rect: Rect | None = None
        self.saved: Rect | None = None
        self.restored = 0
        self.sets: list[Rect] = []
        self.minimized = False
        self.restore_error: Exception | None = None
        self.snap_h: int | None = None
        self.grab_args: list[tuple[int, int]] = []

    def save_state(self, win: WindowInfo) -> None:
        self.saved = win.rect
        self.rect = win.rect

    def restore_state(self) -> None:
        self.restored += 1
        if self.restore_error is not None:
            raise self.restore_error
        self.rect = self.saved

    def set_rect(self, hwnd: int, rect: Rect) -> Rect:
        if self.fail_on_step is not None and len(self.sets) + 1 == self.fail_on_step:
            raise OSError("模拟 SetWindowPos 失败")
        h = rect.height
        if self.snap_h:
            h = (h // self.snap_h) * self.snap_h  # 模拟终端按行吸附高度
        actual = Rect(rect.x, rect.y, max(rect.width, self.min_w), h)
        self.sets.append(actual)
        self.rect = actual
        if self.on_set is not None:
            self.on_set(len(self.sets))
        return actual

    def is_minimized(self, hwnd: int) -> bool:
        return self.minimized

    def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
        self.grab_args.append((max_ms, min_wait_ms))
        return None

    def read_uia(self, hwnd: int, timeout_s: float) -> UiaSignals:
        assert self.rect is not None
        w, h = self.rect.width, self.rect.height
        # 内容总长度在“装得下”时不变；比阈值还窄时网页重排，内容变长
        content_h = self.content_h * (1.0 if w >= self.threshold else 1.3)
        return UiaSignals(
            has_h_scrollbar=w < self.threshold,
            h_view_pct=100.0 if w >= self.threshold else 100.0 * w / self.threshold,
            v_view_pct=min(100.0, 100.0 * h / content_h),
            truncated_text_count=0,
            element_count=50,
        )


def test_probe_converges_and_returns_auto_profile() -> None:
    backend = FakeBackend(threshold=1200)
    progress: list[tuple[int, int]] = []
    prober = Prober(backend=backend, on_progress=lambda i, n, r: progress.append((i, n)))
    result = prober.run(make_win(), threading.Event())
    assert result.status == "ok"
    assert result.profile is not None
    assert result.profile.source is ProfileSource.AUTO
    assert 1200 <= result.profile.width < 1216
    # 内容很长（纵向溢出）→ 越高越好，直到工作区 90%
    assert result.profile.height == round(WORK.height * 0.9)
    assert result.best_rect is not None
    assert backend.rect == result.best_rect
    assert backend.restored == 0
    assert len(result.candidates) <= 24
    assert progress[0] == (1, 24)
    assert [i for i, _ in progress] == list(range(1, len(progress) + 1))


def test_probe_cancel_restores_original() -> None:
    cancel = threading.Event()
    backend = FakeBackend(on_set=lambda n: cancel.set() if n == 3 else None)
    win = make_win()
    result = Prober(backend=backend).run(win, cancel)
    assert result.status == "cancelled"
    assert result.profile is None
    assert backend.restored == 1
    assert backend.rect == win.rect


def test_probe_cancel_before_start_makes_no_changes() -> None:
    cancel = threading.Event()
    cancel.set()
    backend = FakeBackend()
    assert Prober(backend=backend).probe(make_win(), cancel) is None
    assert backend.sets == []
    assert backend.restored == 1


def test_probe_exception_restores_and_reraises() -> None:
    backend = FakeBackend(fail_on_step=4)
    win = make_win()
    with pytest.raises(OSError):
        Prober(backend=backend).run(win, threading.Event())
    assert backend.restored == 1
    assert backend.rect == win.rect


def test_probe_no_feasible_restores() -> None:
    backend = FakeBackend(threshold=99999)
    result = Prober(backend=backend).run(make_win(), threading.Event())
    assert result.status == "no_feasible"
    assert result.profile is None
    assert backend.restored == 1


def test_probe_respects_step_budget() -> None:
    backend = FakeBackend()
    result = Prober(backend=backend, config=ProbeConfig(max_steps=5)).run(
        make_win(), threading.Event()
    )
    assert len(result.candidates) == 5
    assert result.budget_hit
    assert result.status == "ok"
    assert result.profile is not None


def test_probe_respects_time_budget() -> None:
    now = [0.0]

    def clock() -> float:
        now[0] += 0.4  # 每次读时钟都过去 0.4 s
        return now[0]

    backend = FakeBackend()
    result = Prober(backend=backend, clock=clock).run(make_win(), threading.Event())
    assert result.budget_hit
    assert len(result.candidates) < 24


def test_probe_stops_at_app_min_width() -> None:
    backend = FakeBackend(threshold=500, min_w=1300)
    result = Prober(backend=backend).run(make_win(), threading.Event())
    assert result.profile is not None
    assert result.profile.width == 1300


def test_probe_minimized_window_is_skipped() -> None:
    backend = FakeBackend()
    result = Prober(backend=backend).run(make_win(Rect(0, 0, 0, 0)), threading.Event())
    assert result.status == "minimized"
    assert backend.sets == []


def test_probe_terminal_column_rule_with_real_scorer() -> None:
    """终端：没有横向滚动条信号，靠 120 列规则收敛到约 120 × 10 + 40 px。"""
    backend = FakeBackend(threshold=0)
    win = make_win(process="WindowsTerminal.exe", cls="CASCADIA_HOSTING_WINDOW_CLASS")
    result = Prober(backend=backend).run(win, threading.Event())
    assert result.profile is not None
    assert 1240 <= result.profile.width < 1240 + 16


def test_probe_uses_injected_score_fn_and_passes_context() -> None:
    seen: list[ScoreInput] = []

    def fake_score(inp: ScoreInput) -> tuple[float, dict[str, float]]:
        seen.append(inp)
        return (NEG_INF if inp.rect.width < 1000 else -inp.rect.width / 1000), {}

    win = make_win(process="msedge.exe", cls="Chrome_WidgetWin_1", dpi=120)
    result = Prober(backend=FakeBackend(), score_fn=fake_score).run(win, threading.Event())
    assert result.profile is not None
    assert seen[0].work_area == WORK
    assert seen[0].process_name == "msedge.exe"
    assert seen[0].dpi == 120
    # 第一步没有参照图；高度阶段不做突变比较
    assert seen[0].prev_uia is None
    assert all(
        c.prev_uia is None
        for c, cand in zip(seen, result.candidates, strict=True)
        if cand.phase == "height"
    )


def test_width_phase_leaves_budget_for_height() -> None:
    """宽度阶段最多用 60% 的步数，剩下的留给高度搜索。"""
    backend = FakeBackend(threshold=700)
    result = Prober(backend=backend, config=ProbeConfig(max_steps=12)).run(
        make_win(), threading.Event()
    )
    phases = [c.phase for c in result.candidates]
    assert phases.count("width") <= 7
    assert "height" in phases
    assert result.profile is not None
    assert result.profile.height > DEFAULT_RECT.height


def test_maximized_origin_width_phase_uses_capped_height() -> None:
    """最大化窗口原始高度超过 90% 上限：宽度阶段也应在上限内测，最终高度不超过上限。"""
    backend = FakeBackend(threshold=1200)
    result = Prober(backend=backend).run(make_win(Rect(0, 0, 2560, 1392)), threading.Event())
    cap = round(WORK.height * 0.9)
    assert result.profile is not None
    assert result.profile.height <= cap
    assert all(c.actual.height <= cap for c in result.candidates)


def test_height_search_with_snapping_terminates() -> None:
    search = HeightSearch(800, 360, 1250)
    steps = 0
    while (h := search.next_height()) is not None:
        search.tell((h // 50) * 50, -abs((h // 50) * 50 - 975) / 1000)
        steps += 1
        assert steps < 40
    assert search.best is not None


def test_probe_cancel_during_height_phase_restores() -> None:
    cancel = threading.Event()
    backend = FakeBackend(threshold=1700)
    prober = Prober(
        backend=backend,
        on_progress=lambda i, n, r: cancel.set() if r.height != DEFAULT_RECT.height else None,
    )
    result = prober.run(make_win(), cancel)
    assert result.status == "cancelled"
    assert any(c.phase == "height" for c in result.candidates) or backend.restored == 1
    assert backend.restored == 1


def test_restore_failure_keeps_original_exception() -> None:
    backend = FakeBackend(fail_on_step=2)
    backend.restore_error = RuntimeError("还原失败")
    with pytest.raises(OSError):
        Prober(backend=backend).run(make_win(), threading.Event())


def test_restore_failure_is_reported() -> None:
    backend = FakeBackend(threshold=99999)
    backend.restore_error = RuntimeError("还原失败")
    result = Prober(backend=backend).run(make_win(), threading.Event())
    assert result.status == "no_feasible"
    assert result.restore_failed


def test_probe_minimized_via_backend() -> None:
    backend = FakeBackend()
    backend.minimized = True
    result = Prober(backend=backend).run(make_win(), threading.Event())
    assert result.status == "minimized"
    assert backend.sets == []


def test_slow_apps_get_min_wait() -> None:
    backend = FakeBackend()
    Prober(backend=backend, config=ProbeConfig(max_steps=2)).run(
        make_win(process="msedge.exe"), threading.Event()
    )
    assert all(mw == 120 for _, mw in backend.grab_args)
    backend = FakeBackend()
    Prober(backend=backend, config=ProbeConfig(max_steps=2)).run(make_win(), threading.Event())
    assert all(mw == 0 for _, mw in backend.grab_args)


def test_time_budget_not_exceeded_with_slow_steps() -> None:
    """每步耗时 0.75 s（慢应用的真实量级）：总时长不能超过 5 s 上限。"""
    now = [0.0]

    class SlowBackend(FakeBackend):
        def set_rect(self, hwnd: int, rect: Rect) -> Rect:
            now[0] += 0.05
            return super().set_rect(hwnd, rect)

        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            now[0] += min(0.7, max_ms / 1000)
            return super().grab(hwnd, max_ms, min_wait_ms)

    result = Prober(backend=SlowBackend(), clock=lambda: now[0]).run(make_win(), threading.Event())
    assert now[0] <= 5.0
    assert result.profile is not None


def test_cancel_after_last_step_restores() -> None:
    cancel = threading.Event()

    def score(inp: ScoreInput) -> tuple[float, dict[str, float]]:
        cancel.set()  # 在最后一步打分时用户按了 Esc
        return 1.0, {}

    backend = FakeBackend()
    result = Prober(backend=backend, score_fn=score, config=ProbeConfig(max_steps=1)).run(
        make_win(), cancel
    )
    assert result.status == "cancelled"
    assert backend.restored == 1


class ImageBackend(FakeBackend):
    """返回截图、UIA 不报告纵向溢出（模拟 Claude 桌面版 / Antigravity / 微信）。"""

    def __init__(self, content_cols: float, **kw: Any) -> None:
        super().__init__(**kw)
        self.content_cols = content_cols

    def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
        return "img"

    def read_uia(self, hwnd: int, timeout_s: float) -> UiaSignals | None:
        return None


def _image_score_fn(cols: float) -> Callable[[ScoreInput], tuple[float, dict[str, float]]]:
    """面积越小分越高（模拟评分的倾向），并报告有内容的列占比 ``cols``。"""

    def fn(inp: ScoreInput) -> tuple[float, dict[str, float]]:
        return -inp.rect.width * inp.rect.height / 1e6, {"h_content_frac": cols}

    return fn


@pytest.mark.parametrize("cols, expect_min", [(1.0, 1800 - 16), (0.5, 900)])
def test_no_overflow_signal_only_removes_blank_columns(cols: float, expect_min: int) -> None:
    """三栏布局占满宽度（cols=1）→ 宽度几乎不缩；一半空白 → 最多缩到约一半 + 余量。"""
    backend = ImageBackend(cols, threshold=0)
    prober = Prober(backend=backend, score_fn=_image_score_fn(cols), sleep=lambda s: None)
    result = prober.run(make_win(), threading.Event())
    assert result.profile is not None
    assert result.profile.width >= expect_min
    assert result.profile.width <= round(1800 * cols) + 24 + 16
    # 比下限窄的宽度不会真的去试
    floor = min(1800, round(1800 * cols) + 24)
    assert all(c.actual.width >= floor - 16 for c in result.candidates)


def test_narrow_start_without_overflow_does_not_shrink_further() -> None:
    """已经被缩窄的窗口（实测 Claude 602 px）再探测时不会继续变窄。"""
    backend = ImageBackend(1.0, threshold=0)
    narrow = Rect(DEFAULT_RECT.x, DEFAULT_RECT.y, 602, DEFAULT_RECT.height)
    prober = Prober(backend=backend, score_fn=_image_score_fn(1.0), sleep=lambda s: None)
    result = prober.run(make_win(rect=narrow), threading.Event())
    assert result.profile is not None
    assert result.profile.width == 602


def test_no_image_no_overflow_keeps_width() -> None:
    backend = FakeBackend(threshold=0, content_h=10)  # v_view 恒为 100：没有溢出信号
    result = Prober(backend=backend).run(make_win(), threading.Event())
    assert result.profile is not None
    assert result.profile.width == DEFAULT_RECT.width


def test_reflow_stops_width_for_overflowing_content() -> None:
    """有溢出信号：比阈值窄时内容变长 30% → 重排否决，收敛到阈值附近。"""
    backend = FakeBackend(threshold=1200)
    result = Prober(backend=backend).run(make_win(), threading.Event())
    assert result.profile is not None
    assert 1200 <= result.profile.width < 1216


def test_first_step_reads_uia_twice_when_no_overflow() -> None:
    calls: list[int] = []

    class Cold(FakeBackend):
        def read_uia(self, hwnd: int, timeout_s: float) -> UiaSignals:
            calls.append(1)
            sig = super().read_uia(hwnd, timeout_s)
            if len(calls) == 1:
                sig.v_view_pct = 100.0  # 第一次读取树还没唤醒
            return sig

    sleeps: list[float] = []
    result = Prober(
        backend=Cold(threshold=1200), config=ProbeConfig(max_steps=1), sleep=sleeps.append
    ).run(make_win(), threading.Event())
    assert len(calls) == 2
    assert sleeps == [ProbeConfig().uia_reread_delay_s]  # 重读前先等一下
    assert result.candidates[0].breakdown["v_view_pct"] < 100


@pytest.mark.parametrize(
    "bad",
    [
        None,
        UiaSignals(False, 100.0, 100.0, 0, 50),  # 选错控件 / 读不到滚动
        UiaSignals(False, 100.0, 40.0, 0, 50, timed_out=True),
    ],
)
def test_unreliable_read_after_base_vetoes_narrower_width(bad: UiaSignals | None) -> None:
    """有了重排基准后，更窄宽度读不到可靠的溢出信号 → 按不可行处理，不会继续缩。"""
    sleeps: list[float] = []

    class Flaky(FakeBackend):
        def read_uia(self, hwnd: int, timeout_s: float) -> UiaSignals | None:
            assert self.rect is not None
            if self.rect.width < 1800:
                return bad
            return super().read_uia(hwnd, timeout_s)

    backend = Flaky(threshold=0)
    result = Prober(backend=backend, sleep=sleeps.append).run(make_win(), threading.Event())
    assert result.profile is not None
    assert result.profile.width == DEFAULT_RECT.width
    narrower = [c for c in result.candidates if c.actual.width < DEFAULT_RECT.width]
    assert narrower and all(c.breakdown.get("veto_reflow_unknown") == 1.0 for c in narrower)
    # 每个更窄的候选都先等一下再重读
    assert len(sleeps) >= len(narrower)
