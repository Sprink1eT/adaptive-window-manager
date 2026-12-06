"""能力 B 评估指标（M1–M10）、17 场景语料、SVG 导出与 bench CLI 单元测试。"""

from __future__ import annotations

import math
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest

from wm.arrange.bench import (
    DEFAULT_SCENARIOS_DIR,
    ScenarioSpec,
    format_markdown_table,
    load_scenarios,
    main,
    render_svg,
    run_benchmark,
)
from wm.arrange.metrics import (
    ScenarioMetrics,
    aggregate_reports,
    aspect_deviation,
    edge_alignment_rate,
    evaluate_candidate_metrics,
    evaluate_plan,
    free_space_continuity,
    hard_violations,
    irrelevant_change_displacement,
    preferred_tier_rate,
    primary_area_share,
    space_utilization,
)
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
    SlackStrategy,
    WindowInfo,
    WindowPlacement,
    WindowRole,
    WindowTraits,
)


def _make_window_input(
    hwnd: int,
    app_id: str,
    role: WindowRole,
    *,
    weight: float = 0.5,
    rect: Rect | None = None,
    tiers: tuple[SizeTier, ...] | None = None,
    min_size: tuple[int, int] = (400, 300),
    height_rule: HeightRule = HeightRule.ASPECT,
    aspect_ratio: float | None = 1.6,
    pinned: bool = False,
) -> ArrangeWindowInput:
    """构造测试用 ArrangeWindowInput。"""
    wa = Rect(0, 0, 2560, 1392)
    monitor = MonitorInfo(handle=1, work_area=wa, dpi=120, resolution=(2560, 1440))
    cur = rect or Rect(8, 8, 1280, 800)
    win = WindowInfo(
        hwnd=hwnd,
        process_name=f"{app_id}.exe",
        class_name="TestWnd",
        title=app_id,
        rect=cur,
        monitor=monitor,
        min_size=min_size,
    )
    traits = WindowTraits(
        role_hint=role,
        shape=ContentShape.MULTIPANE,
        interaction=InteractionMode.TYPING,
        privacy=PrivacyLevel.NORMAL,
        confidence=1.0,
        source="rule",
    )
    env = SizeEnvelope(
        app_id=app_id,
        tiers=tiers or (SizeTier(width=800, min_height=500, max_height=1376, label="T0"),),
        height_rule=height_rule,
        source=EnvelopeSource.MEASURED,
        min_size=min_size,
        aspect_ratio=aspect_ratio,
    )
    return ArrangeWindowInput(
        window=win,
        traits=traits,
        envelope=env,
        role=role,
        weight=weight,
        current_rect=cur,
        pinned=pinned,
    )


def _golden_tianzi_request_and_candidate() -> tuple[ArrangeRequest, LayoutCandidate]:
    """构造 §9.6 田字黄金用例的合成完美布局候选。"""
    specs = load_scenarios(names=["01_golden_tianzi"])
    assert len(specs) == 1
    req = specs[0].request

    # 2560x1392，边距与间距 8 px：
    # 左列 x=8, w=1320 (上 Antigravity y=8, h=768; 下 微信 y=784, h=600)
    # 右列 x=1336, w=1216 (上 终端 y=8, h=808; 下 Edge y=824, h=560)
    placements = (
        WindowPlacement(
            hwnd=101,
            app_id="antigravity.exe",
            rect=Rect(8, 8, 1320, 768),
            role=WindowRole.PRIMARY,
            tier_index=0,
        ),
        WindowPlacement(
            hwnd=102,
            app_id="windowsterminal.exe",
            rect=Rect(1336, 8, 1216, 808),
            role=WindowRole.COMPANION,
            tier_index=0,
        ),
        WindowPlacement(
            hwnd=103,
            app_id="msedge.exe:docs",
            rect=Rect(1336, 824, 1216, 560),
            role=WindowRole.REFERENCE,
            tier_index=0,
        ),
        WindowPlacement(
            hwnd=104,
            app_id="wechat.exe",
            rect=Rect(8, 784, 1320, 600),
            role=WindowRole.AMBIENT,
            tier_index=0,
        ),
    )
    cand = LayoutCandidate(
        placements=placements,
        total_cost=0.42,
        cost_breakdown={"shortfall": 0.1, "aspect": 0.07},
        relaxation_level=0,
        structure_signature="H(V(primary,ambient),V(companion,reference))",
        explanation="田字布局：左列主角+微信，右列终端+文档",
    )
    return req, cand


# ---------------------------------------------------------------------------
# M1–M8 指标数值正确性测试
# ---------------------------------------------------------------------------


def test_m1_hard_violations_zero_on_valid_tianzi() -> None:
    """合法田字布局硬约束违例数 M1 应为 0。"""
    req, cand = _golden_tianzi_request_and_candidate()
    assert hard_violations(req, cand) == 0


def test_m1_hard_violations_detects_all_violation_types() -> None:
    """验证 M1 能准确识别越界、低于最小档、障碍物重叠与非法窗口重叠，并放行叠放格与 unplaced。"""
    w1 = _make_window_input(
        1,
        "app1",
        WindowRole.PRIMARY,
        tiers=(SizeTier(width=1000, min_height=700, max_height=1200),),
        min_size=(1000, 500),
    )
    w2 = _make_window_input(
        2,
        "app2",
        WindowRole.COMPANION,
        tiers=(SizeTier(width=800, min_height=600, max_height=1200),),
        min_size=(800, 500),
    )
    w3 = _make_window_input(
        3,
        "app3",
        WindowRole.AMBIENT,
        tiers=(SizeTier(width=800, min_height=600, max_height=1200),),
        min_size=(800, 500),
    )
    req = ArrangeRequest(
        work_area=Rect(0, 0, 2000, 1000),
        windows=(w1, w2, w3),
        obstacles=(Rect(1800, 0, 200, 200),),
    )

    # 1) w1 低于最小宽 (900 < 1000) 且超出右边界 (x=1200,w=900->2100>2000) 且与障碍物重叠 -> 3 违例
    # 2) w2 与 w1 重叠 -> +1 违例
    # 3) w3 unplaced -> 不计违例
    cand_bad = LayoutCandidate(
        placements=(
            WindowPlacement(1, "app1", Rect(1200, 0, 900, 700), WindowRole.PRIMARY, 0),
            WindowPlacement(2, "app2", Rect(500, 0, 800, 600), WindowRole.COMPANION, 0),
            WindowPlacement(3, "app3", Rect(0, 0, 100, 100), WindowRole.AMBIENT, -1, unplaced=True),
        ),
        total_cost=10.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="bad",
        explanation="bad",
    )
    assert hard_violations(req, cand_bad) == 4

    # 松弛 L1 放宽软高度 (600 >= 500 合法)，但叠放格内 (w2, w3) 重叠不计违例
    cand_stacked = LayoutCandidate(
        placements=(
            WindowPlacement(1, "app1", Rect(0, 0, 1000, 550), WindowRole.PRIMARY, 0),
            WindowPlacement(
                2, "app2", Rect(1000, 200, 800, 550), WindowRole.COMPANION, 0, stacked=True
            ),
            WindowPlacement(
                3, "app3", Rect(1000, 200, 800, 550), WindowRole.AMBIENT, 0, stacked=True
            ),
        ),
        total_cost=2.0,
        cost_breakdown={},
        relaxation_level=1,
        structure_signature="stacked",
        explanation="stacked",
        stack_groups=((2, 3),),
    )
    assert hard_violations(req, cand_stacked) == 0


def test_m2_preferred_tier_rate_weighted() -> None:
    """验证 M2 按窗口权重加权计算偏好档满足率。"""
    w1 = _make_window_input(
        1,
        "ide",
        WindowRole.PRIMARY,
        weight=1.0,
        tiers=(
            SizeTier(width=1280, min_height=720, max_height=1376, quality=0.8),
            SizeTier(width=1600, min_height=860, max_height=1376, quality=1.0),
        ),
    )
    w2 = _make_window_input(
        2,
        "term",
        WindowRole.COMPANION,
        weight=0.5,
        tiers=(SizeTier(width=1200, min_height=600, max_height=1376, quality=1.0),),
    )
    w3 = _make_window_input(
        3,
        "wechat",
        WindowRole.AMBIENT,
        weight=0.5,
        tiers=(
            SizeTier(width=900, min_height=600, max_height=680, quality=0.7),
            SizeTier(width=1100, min_height=600, max_height=680, quality=1.0),
        ),
    )
    req = ArrangeRequest(work_area=Rect(0, 0, 2560, 1392), windows=(w1, w2, w3))

    # w1 仅到 T0（未达最高质量 T1），w2 到 T0（达标），w3 为 AMBIENT 到 T0 即达标
    cand = LayoutCandidate(
        placements=(
            WindowPlacement(1, "ide", Rect(0, 0, 1280, 800), WindowRole.PRIMARY, 0),
            WindowPlacement(2, "term", Rect(1280, 0, 1200, 800), WindowRole.COMPANION, 0),
            WindowPlacement(3, "wechat", Rect(0, 800, 900, 600), WindowRole.AMBIENT, 0),
        ),
        total_cost=1.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="test",
        explanation="",
    )
    # 满足权重 = 0.5 + 0.5 = 1.0，总权重 = 2.0 -> 0.5
    assert preferred_tier_rate(req, cand) == pytest.approx(0.5)


def test_m3_space_utilization_and_stack_dedup() -> None:
    """验证 M3 空间利用率精确计算，且叠放格重叠窗口不重复计入面积。"""
    req = ArrangeRequest(work_area=Rect(0, 0, 1000, 1000), windows=())
    cand = LayoutCandidate(
        placements=(
            WindowPlacement(1, "a", Rect(0, 0, 500, 1000), WindowRole.PRIMARY, 0),
            WindowPlacement(2, "b", Rect(500, 0, 500, 500), WindowRole.COMPANION, 0, stacked=True),
            WindowPlacement(3, "c", Rect(500, 0, 500, 500), WindowRole.AMBIENT, 0, stacked=True),
        ),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=2,
        structure_signature="s",
        explanation="",
        stack_groups=((2, 3),),
    )
    # 覆盖面积 = 500*1000 + 500*500 = 750,000 / 1,000,000 = 0.75
    assert space_utilization(req, cand) == pytest.approx(0.75)


def test_m4_free_space_continuity() -> None:
    """验证 M4 空白连续度：整块留白为 1.0，左右平分留白为 0.5。"""
    req = ArrangeRequest(work_area=Rect(0, 0, 1000, 1000), windows=())
    cand_left = LayoutCandidate(
        placements=(WindowPlacement(1, "a", Rect(0, 0, 600, 1000), WindowRole.PRIMARY, 0),),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="left",
        explanation="",
    )
    assert free_space_continuity(req, cand_left) == pytest.approx(1.0)

    cand_center = LayoutCandidate(
        placements=(WindowPlacement(1, "a", Rect(200, 0, 600, 1000), WindowRole.PRIMARY, 0),),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="center",
        explanation="",
    )
    assert free_space_continuity(req, cand_center) == pytest.approx(0.5)


def test_m5_primary_area_share() -> None:
    """验证 M5 主角面积占非背景窗口总面积比例，且全背景场景返回 0.0。"""
    req = ArrangeRequest(work_area=Rect(0, 0, 2000, 1000), windows=())
    cand = LayoutCandidate(
        placements=(
            WindowPlacement(1, "a", Rect(0, 0, 1000, 600), WindowRole.PRIMARY, 0),  # 600k
            WindowPlacement(2, "b", Rect(1000, 0, 1000, 400), WindowRole.COMPANION, 0),  # 400k
            WindowPlacement(3, "c", Rect(0, 600, 1000, 400), WindowRole.AMBIENT, 0),  # 忽略
        ),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="p",
        explanation="",
    )
    assert primary_area_share(req, cand) == pytest.approx(0.6)

    cand_ambient_only = LayoutCandidate(
        placements=(WindowPlacement(3, "c", Rect(0, 0, 900, 600), WindowRole.AMBIENT, 0),),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="amb",
        explanation="",
    )
    assert primary_area_share(req, cand_ambient_only) == 0.0


def test_m6_aspect_deviation() -> None:
    """验证 M6 对数长宽比偏差均值，且无目标长宽比的 FREE 窗口跳过不计。"""
    w1 = _make_window_input(1, "ide", WindowRole.PRIMARY, aspect_ratio=2.0)
    w2 = _make_window_input(
        2, "doc", WindowRole.REFERENCE, height_rule=HeightRule.FREE, aspect_ratio=None
    )
    req = ArrangeRequest(work_area=Rect(0, 0, 2560, 1392), windows=(w1, w2))

    # w1 实际长宽比 = 1000 / 1000 = 1.0，目标 2.0 -> |ln(1.0 / 2.0)| = ln(2)
    cand = LayoutCandidate(
        placements=(
            WindowPlacement(1, "ide", Rect(0, 0, 1000, 1000), WindowRole.PRIMARY, 0),
            WindowPlacement(2, "doc", Rect(1000, 0, 800, 1000), WindowRole.REFERENCE, 0),
        ),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="ar",
        explanation="",
    )
    assert aspect_deviation(req, cand) == pytest.approx(math.log(2.0))


def test_m7_edge_alignment_rate() -> None:
    """验证 M7 边缘对齐率：严格齐平四宫格为 1.0，交错田字为 0.8，错位布局为 0.0。"""
    req, cand = _golden_tianzi_request_and_candidate()
    # 左下微信与右上终端存在 32px 垂直交错形成第 5 对未对齐共边 -> 4/5 = 0.8
    assert edge_alignment_rate(req, cand) == pytest.approx(0.8)

    aligned_grid = LayoutCandidate(
        placements=(
            WindowPlacement(1, "a", Rect(8, 8, 1268, 684), WindowRole.PRIMARY, 0),
            WindowPlacement(2, "b", Rect(1284, 8, 1268, 684), WindowRole.COMPANION, 0),
            WindowPlacement(3, "c", Rect(8, 700, 1268, 684), WindowRole.AMBIENT, 0),
            WindowPlacement(4, "d", Rect(1284, 700, 1268, 684), WindowRole.REFERENCE, 0),
        ),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="grid",
        explanation="",
    )
    assert edge_alignment_rate(req, aligned_grid) == pytest.approx(1.0)

    misaligned = LayoutCandidate(
        placements=(
            WindowPlacement(1, "a", Rect(8, 8, 1000, 600), WindowRole.PRIMARY, 0),
            WindowPlacement(2, "b", Rect(1016, 40, 1000, 500), WindowRole.COMPANION, 0),
        ),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="mis",
        explanation="",
    )
    assert edge_alignment_rate(req, misaligned) == pytest.approx(0.0)


def test_m8_irrelevant_change_displacement() -> None:
    """验证 M8 增删背景窗口前后的平均中心位移计算。"""
    before = (
        WindowPlacement(101, "ide", Rect(8, 8, 1200, 800), WindowRole.PRIMARY, 0),
        WindowPlacement(102, "term", Rect(1216, 8, 1200, 800), WindowRole.COMPANION, 0),
    )
    # 101 中心偏移 (3, 4) -> 距离 5.0；102 不动 -> 距离 0.0；104 为新增背景窗口
    after = (
        WindowPlacement(101, "ide", Rect(11, 12, 1200, 800), WindowRole.PRIMARY, 0),
        WindowPlacement(102, "term", Rect(1216, 8, 1200, 800), WindowRole.COMPANION, 0),
        WindowPlacement(104, "wechat", Rect(8, 816, 900, 560), WindowRole.AMBIENT, 0),
    )
    assert irrelevant_change_displacement(before, after, ignored_hwnds=(104,)) == pytest.approx(2.5)


def test_evaluate_plan_and_candidate_metrics() -> None:
    """验证 evaluate_plan 对空候选与有效候选的行为。"""
    req, cand = _golden_tianzi_request_and_candidate()

    empty_metrics = evaluate_plan(req, ArrangePlan(candidates=()), solve_ms=3.2)
    assert empty_metrics == ScenarioMetrics(solve_ms=3.2)

    full_metrics = evaluate_plan(req, ArrangePlan(candidates=(cand,)), solve_ms=9.5)
    direct = evaluate_candidate_metrics(req, cand, solve_ms=9.5)
    assert full_metrics == direct
    assert full_metrics.hard_violations == 0
    assert full_metrics.space_utilization > 0.9
    assert full_metrics.edge_alignment_rate == pytest.approx(0.8)
    assert full_metrics.solve_ms == pytest.approx(9.5)


# ---------------------------------------------------------------------------
# 16+ JSON 场景语料完整性与合法性测试
# ---------------------------------------------------------------------------


def test_all_json_scenarios_loadable_and_valid() -> None:
    """验证内置 JSON 场景语料不少于 16 个、全部合法且覆盖 §12 全部必含类型。"""
    scenarios = load_scenarios(DEFAULT_SCENARIOS_DIR)
    assert len(scenarios) >= 16

    names = {s.name for s in scenarios}
    # 确认 §12 必含场景均存在
    assert "01_golden_tianzi" in names
    assert "02_single_window" in names
    assert "03_two_windows_watch_chat" in names
    assert "04_three_windows_research" in names
    assert "05_five_windows_coding" in names
    assert "06_relaxation_level1" in names
    assert "07_relaxation_level2" in names
    assert "08_relaxation_level3" in names
    assert "09_with_obstacles" in names
    assert "10_pinned_window" in names
    assert "11_stability_base" in names
    assert "12_stability_add_ambient" in names
    assert "13_all_ambient" in names
    assert "14_estimated_envelope" in names
    assert "15_video_primary" in names
    assert "16_compact_vs_fill_fill" in names
    assert "17_stress_8_windows" in names

    has_obstacle = False
    has_pinned = False
    has_all_ambient = False
    has_estimated = False
    has_video_primary = False
    has_fill = False
    has_compact = False
    has_8_windows = False

    for spec in scenarios:
        req = spec.request
        assert req.work_area.width > 0 and req.work_area.height > 0
        assert len(req.windows) >= 1

        if req.obstacles:
            has_obstacle = True
        if any(w.pinned for w in req.windows):
            has_pinned = True
        if all(w.role is WindowRole.AMBIENT for w in req.windows):
            has_all_ambient = True
        if any(w.envelope.source is EnvelopeSource.ESTIMATED for w in req.windows):
            has_estimated = True
        if any(
            w.role is WindowRole.PRIMARY and w.envelope.height_rule is HeightRule.BOUND
            for w in req.windows
        ):
            has_video_primary = True
        if req.slack_strategy is SlackStrategy.FILL:
            has_fill = True
        if req.slack_strategy is SlackStrategy.COMPACT_CENTER:
            has_compact = True
        if len(req.windows) == 8:
            has_8_windows = True

        # 每个窗口的档位必须非空且按宽度升序排列
        seen_hwnds: set[int] = set()
        for w in req.windows:
            assert w.hwnd not in seen_hwnds, f"{spec.name} 存在重复 hwnd={w.hwnd}"
            seen_hwnds.add(w.hwnd)
            assert w.envelope.tiers, f"{spec.name}/{w.app_id} 缺少 tiers"
            widths = [t.width for t in w.envelope.tiers]
            assert widths == sorted(widths), f"{spec.name}/{w.app_id} tiers 未按宽度升序"
            for t in w.envelope.tiers:
                assert t.width > 0 and 0 < t.min_height <= t.max_height

    assert all(
        [
            has_obstacle,
            has_pinned,
            has_all_ambient,
            has_estimated,
            has_video_primary,
            has_fill,
            has_compact,
            has_8_windows,
        ]
    )


def test_load_scenarios_filtering() -> None:
    """验证 load_scenarios 按名称过滤功能。"""
    filtered = load_scenarios(names=["golden", "stress_8"])
    assert [s.name for s in filtered] == ["01_golden_tianzi", "17_stress_8_windows"]


# ---------------------------------------------------------------------------
# SVG 导出器与 bench CLI 端到端测试
# ---------------------------------------------------------------------------


def test_render_svg_contains_valid_xml_rects_and_labels() -> None:
    """验证 SVG 导出合法 XML、包含 <svg>/<rect>、应用标签、障碍物与状态标识。"""
    req, cand = _golden_tianzi_request_and_candidate()
    req_with_obs = ArrangeRequest(
        work_area=req.work_area,
        windows=req.windows,
        obstacles=(Rect(2100, 1000, 400, 350),),
    )
    metrics = evaluate_candidate_metrics(req_with_obs, cand)
    svg = render_svg(req_with_obs, cand, title="Golden Tianzi", metrics=metrics)

    root = ET.fromstring(svg)
    assert root.tag.endswith("svg")
    rects = [el for el in root.iter() if el.tag.endswith("rect")]
    assert len(rects) >= len(cand.placements) + 3
    assert "antigravity.exe" in svg
    assert "windowsterminal.exe" in svg
    assert "msedge.exe:docs" in svg
    assert "wechat.exe" in svg
    assert "OBSTACLE #1" in svg
    assert "Relax=L0" in svg

    # 空候选也能输出合法 SVG
    empty_svg = render_svg(req, None, title="Empty Plan")
    empty_root = ET.fromstring(empty_svg)
    assert empty_root.tag.endswith("svg")
    assert "No candidate produced" in empty_svg


def _synthetic_solver(request: ArrangeRequest) -> ArrangePlan:
    """端到端测试用合成确定性求解器：为每个窗口生成放置结果（支持 stability 序列）。"""
    placements = tuple(
        WindowPlacement(
            hwnd=w.hwnd,
            app_id=w.app_id,
            rect=w.current_rect,
            role=w.role,
            tier_index=0,
        )
        for w in request.windows
    )
    cand = LayoutCandidate(
        placements=placements,
        total_cost=0.5,
        cost_breakdown={"shortfall": 0.0},
        relaxation_level=0,
        structure_signature=f"synth({len(request.windows)})",
        explanation="synthetic solver for bench test",
    )
    return ArrangePlan(candidates=(cand,), request_summary=f"n={len(request.windows)}")


def test_run_benchmark_and_cli_end_to_end(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    """验证注入自定义 solver 时 bench CLI 能端到端跑通、输出表格并生成 SVG 与 report.md。"""
    out_dir = tmp_path / "bench_out"
    code = main(
        [
            "--out-dir",
            str(out_dir),
            "--scenario",
            "01_golden_tianzi,11_stability_base,12_stability_add_ambient",
            "--determinism-runs",
            "3",
        ],
        solver=_synthetic_solver,
    )
    assert code == 0

    stdout = capsys.readouterr().out
    assert "| Scenario |" in stdout
    assert "01_golden_tianzi" in stdout
    assert "12_stability_add_ambient" in stdout
    assert "**SUMMARY (3/3)**" in stdout

    # 验证生成了 SVG 与 report.md
    for name in ("01_golden_tianzi", "11_stability_base", "12_stability_add_ambient"):
        svg_file = out_dir / f"{name}.svg"
        assert svg_file.exists()
        parsed = ET.fromstring(svg_file.read_text(encoding="utf-8"))
        assert parsed.tag.endswith("svg")

    report_md = out_dir / "report.md"
    assert report_md.exists()
    assert "SUMMARY (3/3)" in report_md.read_text(encoding="utf-8")


def test_run_benchmark_detects_nondeterminism_and_computes_m8() -> None:
    """验证 run_benchmark 能检测非确定性 solver（M9）并自动计算稳定性序列 M8。"""
    scenarios: list[ScenarioSpec] = load_scenarios(
        names=["11_stability_base", "12_stability_add_ambient"]
    )
    assert len(scenarios) == 2

    # 1) 确定性 solver 下，11 与 12 共同窗口坐标相同，M8 应为 0.0，M9 为 1.0
    det_report = run_benchmark(scenarios, solver=_synthetic_solver, determinism_runs=3)
    assert det_report.determinism_rate == pytest.approx(1.0)
    assert det_report.stability_shift_px == pytest.approx(0.0)

    # 2) 非确定性 solver（每次调用改变 total_cost）应被 M9 检出
    counter = {"n": 0}

    def flaky_solver(request: ArrangeRequest) -> ArrangePlan:
        counter["n"] += 1
        base = _synthetic_solver(request)
        cand = base.candidates[0]
        changed = LayoutCandidate(
            placements=cand.placements,
            total_cost=float(counter["n"]),
            cost_breakdown=cand.cost_breakdown,
            relaxation_level=cand.relaxation_level,
            structure_signature=cand.structure_signature,
            explanation=cand.explanation,
        )
        return ArrangePlan(candidates=(changed,), request_summary=base.request_summary)

    flaky_report = run_benchmark(scenarios[:1], solver=flaky_solver, determinism_runs=3)
    assert flaky_report.determinism_rate == pytest.approx(0.0)
    assert not flaky_report.scenarios[0].deterministic

    # 验证 aggregate_reports 与 format_markdown_table 空列表安全
    empty_agg = aggregate_reports([])
    assert empty_agg.total_scenarios == 0
    assert "SUMMARY (0/0)" in format_markdown_table(empty_agg)
