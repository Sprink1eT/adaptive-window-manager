"""任务 42：居中叠放模式、可学习遮挡权重、任务类型默认切换与叠放组轮换单元测试。"""

from __future__ import annotations

from dataclasses import replace
from typing import Any

import pytest
from PySide6.QtWidgets import QApplication

from wm import winapi
from wm.app import APP_NAME, MSG_NO_STACK_GROUP, AppController
from wm.arrange.apply import apply_plan, get_shared_stack_cycler
from wm.arrange.bench import ScenarioSpec, load_scenarios, run_benchmark
from wm.arrange.cost import evaluate_candidate, is_simultaneous_view_task
from wm.arrange.geom import intersection_area, rect_center, rects_overlap
from wm.arrange.metrics import hard_violations, irrelevant_change_displacement
from wm.arrange.search import (
    _stack_cascade_rect,
    select_default_layout_mode,
    solve,
    stack_offset_px,
)
from wm.arrange.stack_cycle import StackCycler, find_overlapping_stack_group
from wm.hotkey import HotkeyManager
from wm.learn import Choice, WeightLearner, fit_weights
from wm.store import ProfileStore, make_key
from wm.tray import TrayController
from wm.types import (
    Anchor,
    ArrangeRequest,
    ArrangeWeights,
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    InteractionMode,
    LayoutMode,
    MonitorInfo,
    PrivacyLevel,
    Profile,
    ProfileSource,
    Rect,
    SizeEnvelope,
    SizeTier,
    WindowInfo,
    WindowPlacement,
    WindowRole,
    WindowTraits,
)
from wm.ui import motion
from wm.winapi import UndoStack, WindowAccessDenied

WORK_AREA = Rect(0, 0, 2560, 1392)


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


def _make_win_input(
    hwnd: int,
    app_id: str,
    role: WindowRole,
    weight: float,
    tiers: tuple[SizeTier, ...],
    *,
    shape: ContentShape = ContentShape.MULTIPANE,
    interaction: InteractionMode = InteractionMode.TYPING,
    height_rule: HeightRule = HeightRule.ASPECT,
    aspect_ratio: float | None = 1.6,
    dpi: int = 120,
    current_rect: Rect | None = None,
) -> ArrangeWindowInput:
    monitor = MonitorInfo(handle=1, work_area=WORK_AREA, dpi=dpi, resolution=(2560, 1440))
    rect = current_rect or Rect(80, 80, tiers[0].width, tiers[0].min_height)
    win = WindowInfo(
        hwnd=hwnd,
        process_name=f"{app_id}.exe",
        class_name="TestWnd",
        title=app_id,
        rect=rect,
        monitor=monitor,
        min_size=(tiers[0].width, tiers[0].min_height),
    )
    traits = WindowTraits(
        role_hint=role,
        shape=shape,
        interaction=interaction,
        privacy=PrivacyLevel.NORMAL,
        confidence=1.0,
        source="rule",
    )
    env = SizeEnvelope(
        app_id=app_id,
        tiers=tiers,
        height_rule=height_rule,
        source=EnvelopeSource.MEASURED,
        min_size=(tiers[0].width, tiers[0].min_height),
        saturation_width=tiers[-1].width,
        aspect_ratio=aspect_ratio,
        dpi=dpi,
    )
    return ArrangeWindowInput(
        window=win,
        traits=traits,
        envelope=env,
        role=role,
        weight=weight,
        current_rect=rect,
    )


def _coding_windows(dpi: int = 120) -> tuple[ArrangeWindowInput, ...]:
    ide = _make_win_input(
        101,
        "antigravity",
        WindowRole.PRIMARY,
        1.0,
        (
            SizeTier(1280, 720, 1376, "最小三栏", quality=0.9),
            SizeTier(1600, 860, 1376, "舒适三栏", quality=1.0),
        ),
        shape=ContentShape.MULTIPANE,
        interaction=InteractionMode.TYPING,
        height_rule=HeightRule.ASPECT,
        aspect_ratio=1.6,
        dpi=dpi,
    )
    term = _make_win_input(
        102,
        "terminal",
        WindowRole.COMPANION,
        0.75,
        (SizeTier(1216, 760, 1376, "120列", quality=1.0),),
        shape=ContentShape.TEXT_STREAM,
        interaction=InteractionMode.TYPING,
        height_rule=HeightRule.FREE,
        aspect_ratio=1.5,
        dpi=dpi,
    )
    docs = _make_win_input(
        103,
        "docs",
        WindowRole.REFERENCE,
        0.45,
        (SizeTier(1080, 560, 1376, "阅读列", quality=1.0),),
        shape=ContentShape.DOCUMENT,
        interaction=InteractionMode.READING,
        height_rule=HeightRule.FREE,
        aspect_ratio=None,
        dpi=dpi,
    )
    return (ide, term, docs)


def _watch_chat_windows() -> tuple[ArrangeWindowInput, ...]:
    video = _make_win_input(
        201,
        "bilibili",
        WindowRole.PRIMARY,
        1.0,
        (
            SizeTier(1120, 680, 780, "紧凑播放", quality=0.85),
            SizeTier(1440, 840, 960, "标准播放", quality=1.0),
        ),
        shape=ContentShape.MEDIA,
        interaction=InteractionMode.READING,
        height_rule=HeightRule.BOUND,
        aspect_ratio=1.6,
    )
    chat = _make_win_input(
        202,
        "wechat",
        WindowRole.AMBIENT,
        0.25,
        (SizeTier(900, 600, 680, "标准双栏", quality=1.0),),
        shape=ContentShape.FIXED,
        interaction=InteractionMode.GLANCING,
        height_rule=HeightRule.FIXED,
        aspect_ratio=1.5,
    )
    return (video, chat)


# ---------------------------------------------------------------------------
# 1. 可学习的 overlap 遮挡惩罚与 wm.learn 联动
# ---------------------------------------------------------------------------


def test_overlap_cost_zero_for_tiled_and_positive_for_stacked() -> None:
    wins = _coding_windows()
    req = ArrangeRequest(work_area=WORK_AREA, windows=wins)
    tiled = (
        WindowPlacement(101, "antigravity", Rect(8, 8, 1320, 825), WindowRole.PRIMARY, 0),
        WindowPlacement(102, "terminal", Rect(1336, 8, 1216, 760), WindowRole.COMPANION, 0),
        WindowPlacement(103, "docs", Rect(1336, 776, 1080, 600), WindowRole.REFERENCE, 0),
    )
    stacked = (
        WindowPlacement(
            101, "antigravity", Rect(480, 196, 1600, 1000), WindowRole.PRIMARY, 1, stacked=True
        ),
        WindowPlacement(
            102, "terminal", Rect(440, 156, 1216, 811), WindowRole.COMPANION, 0, stacked=True
        ),
        WindowPlacement(
            103, "docs", Rect(400, 116, 1080, 720), WindowRole.REFERENCE, 0, stacked=True
        ),
    )
    _, b_tiled = evaluate_candidate(tiled, req)
    _, b_stacked = evaluate_candidate(stacked, req)
    assert b_tiled["overlap"] == 0.0
    assert 0.0 < b_stacked["overlap"] <= 1.0

    # 并行观看场景（视频+聊天）的遮挡惩罚显著高于专注编码场景的错开叠放
    watch_req = ArrangeRequest(work_area=WORK_AREA, windows=_watch_chat_windows())
    watch_stacked = (
        WindowPlacement(
            201, "bilibili", Rect(560, 246, 1440, 900), WindowRole.PRIMARY, 1, stacked=True
        ),
        WindowPlacement(
            202, "wechat", Rect(520, 206, 900, 600), WindowRole.AMBIENT, 0, stacked=True
        ),
    )
    _, b_watch = evaluate_candidate(watch_stacked, watch_req)
    assert b_watch["overlap"] > b_stacked["overlap"] * 2.0


def test_weight_learner_updates_overlap_weight_and_shifts_preference() -> None:
    """用户反复偏好平铺或偏好叠放时，WeightLearner 与 fit_weights 可学习 overlap 权重。"""
    req = ArrangeRequest(work_area=WORK_AREA, windows=_coding_windows())
    plan = solve(req)
    stacked_cand = next(c for c in plan.candidates if c.structure_signature.startswith("stacked_"))
    tiled_cand = next(
        c for c in plan.candidates if not c.structure_signature.startswith("stacked_")
    )

    # 1) 用户反复在预览中手选平铺方案（拒绝叠放）-> overlap 权重上升
    learner_tile = WeightLearner(eta=0.35)
    for idx in range(15):
        learner_tile.update(tiled_cand, [stacked_cand], gain=2.0, now=float(idx))
    assert learner_tile.weights.overlap > ArrangeWeights().overlap

    # 2) 用户反复手选居中叠放方案（容忍遮挡）-> 当初始把叠放排后时 overlap 权重下降
    high_overlap_req = replace(req, weights=replace(ArrangeWeights(), overlap=8.0))
    high_plan = solve(high_overlap_req)
    s_cand = next(c for c in high_plan.candidates if c.structure_signature.startswith("stacked_"))
    t_cand = next(
        c for c in high_plan.candidates if not c.structure_signature.startswith("stacked_")
    )
    fitted = fit_weights(
        [Choice(dict(s_cand.cost_breakdown), [dict(t_cand.cost_breakdown)], gain=2.0)] * 12
    )
    assert fitted.overlap < ArrangeWeights().overlap


# ---------------------------------------------------------------------------
# 2. 居中叠放几何：主角居中、24–48 px 错开、露出边缘可点击、M1 零违例
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("dpi", [96, 120, 144])
def test_centered_stacked_geometry_and_exposed_clickable_edges(dpi: int) -> None:
    step = stack_offset_px(dpi)
    assert 24 <= step <= 48

    wins = _coding_windows(dpi=dpi)
    req = ArrangeRequest(work_area=WORK_AREA, windows=wins, layout_mode=LayoutMode.STACKED)
    plan = solve(req)
    assert plan.candidates
    best = plan.candidates[0]

    assert best.structure_signature == "stacked_center(primary,companion,reference)"
    assert "居中叠放" in best.explanation
    assert best.stack_groups == ((101, 102, 103),)
    assert hard_violations(req, best) == 0

    by_hwnd = {p.hwnd: p for p in best.placements}
    pri_rect = by_hwnd[101].rect
    term_rect = by_hwnd[102].rect
    docs_rect = by_hwnd[103].rect

    # 主角按最佳尺寸（1600x1000）在工作区水平+垂直居中（误差 <= 1 px）
    assert (pri_rect.width, pri_rect.height) == (1600, 1000)
    pri_cx, pri_cy = rect_center(pri_rect)
    wa_cx, wa_cy = rect_center(WORK_AREA)
    assert abs(pri_cx - wa_cx) <= 1.0
    assert abs(pri_cy - wa_cy) <= 1.0

    # 后景窗口逐级错开 24–48 px，且即便尺寸小于主角，左上仍露出可点击边缘（未被前序窗口完全吞没）
    assert abs(pri_rect.x - term_rect.x) == step
    assert abs(pri_rect.y - term_rect.y) == step
    assert abs(term_rect.x - docs_rect.x) == step
    assert abs(term_rect.y - docs_rect.y) == step
    assert rects_overlap(pri_rect, term_rect)
    assert intersection_area(pri_rect, term_rect) < term_rect.width * term_rect.height
    assert intersection_area(term_rect, docs_rect) < docs_rect.width * docs_rect.height


def test_centered_stack_keeps_five_varied_windows_on_the_same_staircase() -> None:
    work = Rect(100, 50, 1000, 800)
    windows = tuple(
        _make_win_input(
            hwnd,
            f"app{hwnd}",
            WindowRole.COMPANION,
            1.0,
            (SizeTier(320, 240, 760, "最小"), SizeTier(width, 240, 760, "偏好", quality=1.0)),
            aspect_ratio=width / height,
            dpi=96,
        )
        for hwnd, (width, height) in enumerate(
            [(640, 480), (980, 750), (720, 520), (560, 360), (480, 320)], start=1
        )
    )
    request = ArrangeRequest(work_area=work, windows=windows, layout_mode=LayoutMode.STACKED)

    def placements(req: ArrangeRequest) -> dict[int, Rect]:
        candidate = solve(req).candidates[0]
        assert candidate.stack_groups == (tuple(w.hwnd for w in req.windows),)
        assert hard_violations(req, candidate) == 0
        return {p.hwnd: p.rect for p in candidate.placements}

    full = placements(request)
    lead = full[1]
    step = stack_offset_px(96)
    for index, rect in enumerate(full.values()):
        assert (rect.x, rect.y) == (lead.x - index * step, lead.y - index * step)
    assert len({(r.width, r.height) for r in full.values()}) == len(windows)

    short = placements(replace(request, windows=windows[:-1], previous_rects=full))
    assert short == {hwnd: full[hwnd] for hwnd in short}
    assert placements(replace(request, previous_rects=short)) == full


@pytest.mark.parametrize("lead", [Rect(20, 140, 300, 220), Rect(160, 20, 300, 220)])
def test_stack_cascade_falls_back_to_bottom_right_when_either_edge_is_close(
    lead: Rect,
) -> None:
    usable = Rect(10, 10, 900, 700)
    step = stack_offset_px(96)
    rect = _stack_cascade_rect(lead, 1, 280, 200, step, usable, (200, 160))
    assert rect.x + rect.width == lead.x + lead.width + step
    assert rect.y + rect.height == lead.y + lead.height + step


# ---------------------------------------------------------------------------
# 3. 任务类型自动模式选择 & M8 = 0 稳定性红线
# ---------------------------------------------------------------------------


def test_task_type_selects_stacked_for_coding_and_tiled_for_watch_chat() -> None:
    coding = _coding_windows()
    watch_chat = _watch_chat_windows()

    assert not is_simultaneous_view_task(coding)
    assert select_default_layout_mode(coding) is LayoutMode.STACKED

    assert is_simultaneous_view_task(watch_chat)
    assert select_default_layout_mode(watch_chat) is LayoutMode.TILED

    # AUTO 模式下：编码专注默认第 1 候选为居中叠放，同时保留平铺备选
    coding_plan = solve(ArrangeRequest(work_area=WORK_AREA, windows=coding))
    assert coding_plan.candidates[0].structure_signature.startswith("stacked_center(")
    assert any(not c.structure_signature.startswith("stacked_") for c in coding_plan.candidates[1:])

    # AUTO 模式下：视频+聊天默认第 1 候选为零重叠平铺，同时保留叠放备选
    watch_plan = solve(ArrangeRequest(work_area=WORK_AREA, windows=watch_chat))
    top_watch = watch_plan.candidates[0]
    assert not top_watch.structure_signature.startswith("stacked_center(")
    assert not rects_overlap(top_watch.placements[0].rect, top_watch.placements[1].rect)
    assert any(c.structure_signature.startswith("stacked_center(") for c in watch_plan.candidates)


def _without_solve_latency_expectation(spec: ScenarioSpec) -> ScenarioSpec:
    """剥离场景的 M10 耗时期望，让本测试只取决于算法输出。

    部分场景（17/18）带有 ``max_p95_solve_ms`` 期望，机器负载高时 p95 会越线，
    但求解器本身没有时间预算、不会因慢而改变输出；延迟已由 test_m10 单独验证。
    """
    if spec.expectations.max_p95_solve_ms is None:
        return spec
    return replace(spec, expectations=replace(spec.expectations, max_p95_solve_ms=None))


def test_all_benchmark_scenarios_pass_with_zero_m8_shift() -> None:
    """运行全部内置场景（含新增 18–21 叠放与对比场景），确认全部 PASS 且 M8 = 0.0 px。"""
    scenarios = load_scenarios()
    names = {s.name for s in scenarios}
    assert {
        "18_stacked_coding_focus",
        "19_stacked_stability_base",
        "20_stacked_stability_add_ambient",
        "21_auto_watch_chat_tiled",
    }.issubset(names)

    report = run_benchmark(
        [_without_solve_latency_expectation(s) for s in scenarios], determinism_runs=2
    )
    failed = [s for s in report.scenarios if not s.passed_expectations]
    assert not failed, f"存在未通过的基准场景: {[(s.name, s.expectation_notes) for s in failed]}"
    assert report.total_hard_violations == 0
    assert report.determinism_rate == pytest.approx(1.0)
    assert report.stability_shift_px == pytest.approx(0.0)

    # 额外验证在居中叠放态下删除背景窗口同样保持 0.0 px 位移
    by_name = {s.name: s for s in scenarios}
    added_plan = solve(by_name["20_stacked_stability_add_ambient"].request)
    prev = {p.hwnd: p.rect for p in added_plan.candidates[0].placements if p.hwnd != 1904}
    removed_req = replace(by_name["19_stacked_stability_base"].request, previous_rects=prev)
    removed_plan = solve(removed_req)
    shift = irrelevant_change_displacement(
        added_plan.candidates[0].placements,
        removed_plan.candidates[0].placements,
        ignored_hwnds=(1904,),
    )
    assert shift == pytest.approx(0.0)


# ---------------------------------------------------------------------------
# 4. 叠放组轮换逻辑与 AppController 热键动作
# ---------------------------------------------------------------------------


def _win_info(hwnd: int, name: str, rect: Rect) -> WindowInfo:
    monitor = MonitorInfo(handle=1, work_area=WORK_AREA, dpi=120, resolution=(2560, 1440))
    return WindowInfo(
        hwnd=hwnd,
        process_name=f"{name}.exe",
        class_name="TestWnd",
        title=name,
        rect=rect,
        monitor=monitor,
        min_size=None,
    )


def test_stack_cycler_round_robin_and_ad_hoc_overlap_detection() -> None:
    """验证登记叠放组与动态重叠检测均按稳定环序轮换，不受实时 Z 序翻转影响。"""
    w1 = _win_info(301, "ide", Rect(480, 196, 1600, 1000))
    w2 = _win_info(302, "term", Rect(440, 156, 800, 500))  # 当前被临时缩小的窗口
    w3 = _win_info(303, "docs", Rect(400, 116, 1128, 752))
    isolated = _win_info(399, "calc", Rect(2150, 950, 320, 400))

    assert find_overlapping_stack_group(301, [w1, w2, w3, isolated]) == (301, 302, 303)
    assert find_overlapping_stack_group(399, [w1, w2, w3, isolated]) == ()

    cycler = StackCycler()
    # 即使每次枚举的实时 Z 序把刚激活的窗口排到最前，仍稳定沿 301 -> 302 -> 303 -> 301 轮换
    t1 = cycler.resolve_next(
        301,
        [w1, w2, w3, isolated],
        optimal_size_lookup=lambda w: (1216, 810) if w.hwnd == 302 else None,
    )
    assert t1 is not None and t1.hwnd == 302
    assert t1.rect == Rect(440, 156, 1216, 810)  # 自动恢复最佳尺寸

    t2 = cycler.resolve_next(302, [w2, w1, w3, isolated])
    assert t2 is not None and t2.hwnd == 303

    t3 = cycler.resolve_next(303, [w3, w2, w1, isolated])
    assert t3 is not None and t3.hwnd == 301

    # 即使临时失焦（foreground_hwnd=None，如托盘触发），仍能沿上次激活位置继续轮换而不卡在首位
    req = ArrangeRequest(
        work_area=WORK_AREA, windows=_coding_windows(), layout_mode=LayoutMode.STACKED
    )
    cycler.register_candidate(solve(req).candidates[0])
    w101 = _win_info(101, "vscode", Rect(480, 196, 1600, 1000))
    w102 = _win_info(102, "wt", Rect(448, 164, 1216, 811))
    w103 = _win_info(103, "docs", Rect(416, 132, 1080, 720))
    n1 = cycler.resolve_next(None, [w101, w102, w103])
    n2 = cycler.resolve_next(None, [w101, w102, w103])
    n3 = cycler.resolve_next(None, [w101, w102, w103])
    assert [n1.hwnd if n1 else 0, n2.hwnd if n2 else 0, n3.hwnd if n3 else 0] == [102, 103, 101]


def test_apply_plan_registers_stack_groups_and_controller_cycles(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """验证 apply_plan 自动登记叠放组，且 cycle_stack 压撤销栈、恢复最佳尺寸并置前。"""
    req = ArrangeRequest(
        work_area=WORK_AREA, windows=_coding_windows(), layout_mode=LayoutMode.STACKED
    )
    cand = solve(req).candidates[0]

    class _FakeBackend:
        def __init__(self) -> None:
            self.rects = {p.hwnd: p.rect for p in cand.placements}

        def get_window_rect(self, hwnd: int) -> Rect:
            return self.rects[hwnd]

        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            self.rects[hwnd] = rect
            return True

    get_shared_stack_cycler().clear()
    res = apply_plan(cand, req, backend=_FakeBackend())
    assert res.undo_group_id is None
    assert get_shared_stack_cycler().groups == ((101, 102, 103),)

    store = ProfileStore(":memory:")
    undo_stack = UndoStack()
    tray = TrayController(target_window_finder=lambda: 101)
    messages: list[tuple[str, str]] = []
    monkeypatch.setattr(
        tray,
        "show_message",
        lambda title, message, duration_ms=3000, **_kw: messages.append((title, message)),
    )
    hotkeys = HotkeyManager(
        qapp,
        register_fn=lambda _h, _i, _m, _v: True,
        unregister_fn=lambda _h, _i: True,
    )

    class _NoopProbe:
        busy = False
        has_pending = False

        def finalize_pending(self) -> None:
            return None

        def shutdown(self) -> None:
            return None

    controller = AppController(
        store=store,
        undo_stack=undo_stack,
        tray=tray,
        hotkeys=hotkeys,
        quit_callback=lambda: None,
        probe_flow=_NoopProbe(),  # type: ignore[arg-type]
        stack_cycler=get_shared_stack_cycler(),
    )

    w1 = _win_info(101, "antigravity", Rect(480, 196, 1600, 1000))
    # 模拟 102 当前被缩小成了 800x500，而缓存记住的最佳尺寸为 1280x820
    w2 = _win_info(102, "terminal", Rect(440, 156, 800, 500))
    w3 = _win_info(103, "docs", Rect(400, 116, 1080, 720))
    store.put(
        Profile(
            key=make_key(w2),
            width=1280,
            height=820,
            anchor=Anchor.KEEP,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=1_700_000_000.0,
        )
    )

    events: list[tuple[str, Any]] = []
    monkeypatch.setattr(motion, "animations_enabled", lambda: False)
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: w1)
    monkeypatch.setattr(winapi, "list_visible_windows", lambda: [w1, w2, w3])
    monkeypatch.setattr(winapi, "is_window_minimized", lambda _h: False)
    monkeypatch.setattr(winapi, "is_window_topmost", lambda _h: False)
    monkeypatch.setattr(winapi, "is_window_noactivate", lambda _h: False)
    monkeypatch.setattr(winapi, "is_window_maximized", lambda _h: False)
    monkeypatch.setattr(
        undo_stack, "push", lambda wins: events.append(("push", [w.hwnd for w in wins]))
    )

    def _fake_activate(hwnd: int) -> bool:
        events.append(("activate", hwnd))
        return True

    monkeypatch.setattr(winapi, "set_window_rect", lambda h, r: events.append(("set_rect", (h, r))))
    monkeypatch.setattr(winapi, "activate_window", _fake_activate)

    assert controller.cycle_stack() is True
    assert events == [
        ("push", [102]),
        ("set_rect", (102, Rect(440, 156, 1280, 820))),
        ("activate", 102),
    ]

    # 提权窗口拒绝调整尺寸时应丢弃刚压入的撤销记录并弹气泡，不崩溃
    events.clear()

    def _fake_discard() -> bool:
        events.append(("discard", None))
        return True

    monkeypatch.setattr(undo_stack, "discard_top", _fake_discard)

    def _deny(hwnd: int, _r: Rect) -> None:
        raise WindowAccessDenied(hwnd)

    monkeypatch.setattr(winapi, "set_window_rect", _deny)
    assert controller.cycle_stack() is False
    assert ("discard", None) in events
    assert any("管理员权限" in m for _, m in messages)

    # 无叠放组时友好提示
    messages.clear()
    get_shared_stack_cycler().clear()
    monkeypatch.setattr(winapi, "list_visible_windows", lambda: [w1])
    assert controller.cycle_stack() is False
    assert messages == [(APP_NAME, MSG_NO_STACK_GROUP)]
    controller.shutdown()
