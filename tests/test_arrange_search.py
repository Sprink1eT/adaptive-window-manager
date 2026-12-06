"""多窗口切分树求解器（wm.arrange.search）单元与基准测试。"""

from __future__ import annotations

import time
from collections.abc import Sequence

from wm.arrange.geom import rect_contains, rects_overlap
from wm.arrange.search import solve
from wm.types import (
    ArrangeRequest,
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    InteractionMode,
    LayoutCandidate,
    LayoutMode,
    MonitorInfo,
    PrivacyLevel,
    Rect,
    SizeEnvelope,
    SizeTier,
    SlackStrategy,
    WindowInfo,
    WindowRole,
    WindowTraits,
)

WORK_AREA = Rect(0, 0, 2560, 1392)


def _win_input(
    hwnd: int,
    app_id: str,
    role: WindowRole,
    weight: float,
    tiers: Sequence[SizeTier],
    *,
    shape: ContentShape = ContentShape.MULTIPANE,
    height_rule: HeightRule = HeightRule.FREE,
    source: EnvelopeSource = EnvelopeSource.MEASURED,
    min_size: tuple[int, int] = (320, 240),
    saturation_width: int | None = None,
    aspect_ratio: float | None = None,
    current_rect: Rect | None = None,
    pinned: bool = False,
    recently_moved: bool = False,
) -> ArrangeWindowInput:
    """构造测试用待排布窗口输入。"""
    monitor = MonitorInfo(handle=1, work_area=WORK_AREA, dpi=96, resolution=(2560, 1440))
    rect = current_rect or Rect(50, 50, tiers[0].width, tiers[0].min_height)
    win = WindowInfo(
        hwnd=hwnd,
        process_name=f"{app_id}.exe",
        class_name="TestClass",
        title=app_id,
        rect=rect,
        monitor=monitor,
        min_size=min_size,
    )
    traits = WindowTraits(
        role_hint=role,
        shape=shape,
        interaction=InteractionMode.TYPING
        if role is WindowRole.PRIMARY
        else InteractionMode.READING,
        privacy=PrivacyLevel.NORMAL,
        confidence=1.0,
        source="rule",
    )
    env = SizeEnvelope(
        app_id=app_id,
        tiers=tuple(tiers),
        height_rule=height_rule,
        source=source,
        min_size=min_size,
        saturation_width=saturation_width,
        aspect_ratio=aspect_ratio,
        dpi=96,
    )
    return ArrangeWindowInput(
        window=win,
        traits=traits,
        envelope=env,
        role=role,
        weight=weight,
        current_rect=rect,
        pinned=pinned,
        recently_moved=recently_moved,
    )


def _assert_zero_m1_violations(
    request: ArrangeRequest,
    candidate: LayoutCandidate,
    *,
    allow_terminal_30_rows: bool = False,
) -> None:
    """验证 M1 硬约束零违例：不越出工作区、不低于硬最小档、无非法重叠（叠放格除外）。"""
    win_map = {w.hwnd: w for w in request.windows}
    stack_peers: dict[int, set[int]] = {}
    for grp in candidate.stack_groups:
        s = set(grp)
        for h in grp:
            stack_peers[h] = s

    placed = [p for p in candidate.placements if not p.unplaced]
    for p in placed:
        inp = win_map[p.hwnd]
        if inp.pinned:
            assert p.rect == inp.current_rect
            continue
        assert rect_contains(request.work_area, p.rect), f"{p.app_id} 越出工作区: {p.rect}"
        hard_min_w = max(
            inp.envelope.min_size[0],
            inp.envelope.tiers[0].width if inp.envelope.tiers else 1,
        )
        assert p.rect.width >= hard_min_w, (
            f"{p.app_id} 宽度低于硬最小档: {p.rect.width} < {hard_min_w}"
        )

        tier_min_h = inp.envelope.tiers[0].min_height if inp.envelope.tiers else 1
        if allow_terminal_30_rows and inp.traits.shape is ContentShape.TEXT_STREAM:
            hard_min_h = max(inp.envelope.min_size[1], min(tier_min_h, round(30 * 19.5 + 70)))
        else:
            hard_min_h = max(inp.envelope.min_size[1], tier_min_h)
        assert p.rect.height >= hard_min_h, (
            f"{p.app_id} 高度低于最小档: {p.rect.height} < {hard_min_h}"
        )

        for obs in request.obstacles:
            assert not rects_overlap(p.rect, obs), f"{p.app_id} 与障碍物重叠: {p.rect} vs {obs}"

    for i in range(len(placed)):
        pa = placed[i]
        for j in range(i + 1, len(placed)):
            pb = placed[j]
            if win_map[pa.hwnd].pinned and win_map[pb.hwnd].pinned:
                continue
            if pb.hwnd in stack_peers.get(pa.hwnd, set()):
                assert pa.stacked and pb.stacked
                if not candidate.structure_signature.startswith("stacked_center("):
                    assert pa.rect == pb.rect
                continue
            assert not rects_overlap(pa.rect, pb.rect), (
                f"窗口非法重叠: {pa.app_id}({pa.rect}) vs {pb.app_id}({pb.rect})"
            )


def _golden_windows(antigravity_min_w: int = 1280) -> tuple[ArrangeWindowInput, ...]:
    """构造方案 §9.6 的“田字”黄金用例四窗口输入。"""
    antigravity = _win_input(
        1,
        "antigravity",
        WindowRole.PRIMARY,
        1.0,
        (
            SizeTier(antigravity_min_w, 680, 1376, "三栏最小"),
            SizeTier(1600, 720, 1376, "三栏标准"),
            SizeTier(2000, 800, 1376, "饱和"),
        ),
        shape=ContentShape.MULTIPANE,
        height_rule=HeightRule.ASPECT,
        saturation_width=2000,
        aspect_ratio=1.6,
    )
    terminal = _win_input(
        2,
        "terminal",
        WindowRole.COMPANION,
        0.75,
        (SizeTier(1216, 810, 1376, "120列"),),
        shape=ContentShape.TEXT_STREAM,
        height_rule=HeightRule.FREE,
        saturation_width=1216,
    )
    edge = _win_input(
        3,
        "edge",
        WindowRole.REFERENCE,
        0.45,
        (
            SizeTier(1128, 480, 1376, "可读列"),
            SizeTier(1448, 480, 1376, "宽列"),
        ),
        shape=ContentShape.DOCUMENT,
        height_rule=HeightRule.FREE,
        saturation_width=1448,
    )
    wechat = _win_input(
        4,
        "wechat",
        WindowRole.AMBIENT,
        0.2,
        (SizeTier(900, 600, 600, "固定"),),
        shape=ContentShape.FIXED,
        height_rule=HeightRule.FIXED,
        saturation_width=900,
    )
    return (antigravity, terminal, edge, wechat)


def test_golden_quad_layout_section_9_6() -> None:
    """§9.6 黄金用例：平铺模式下 1280 最小档应产生成立的 0 级田字四宫格布局且主角涨到 1320。"""
    req = ArrangeRequest(
        work_area=WORK_AREA, windows=_golden_windows(1280), layout_mode=LayoutMode.TILED
    )
    plan = solve(req)

    assert 1 <= len(plan.candidates) <= 3
    sigs = [c.structure_signature for c in plan.candidates]
    assert len(sigs) == len(set(sigs)), "候选结构签名必须互不相同"

    best = plan.candidates[0]
    assert best.relaxation_level == 0
    assert "田字" in best.explanation
    assert "antigravity" in best.explanation
    assert "松弛 0 级" in best.explanation

    by_app = {p.app_id: p for p in best.placements}
    # 主角吸收 40px 水平余量从 1280 涨到 1320，高度为 1376 - 8 - 600 = 768
    assert by_app["antigravity"].rect.width == 1320
    assert by_app["antigravity"].rect.height == 768
    assert by_app["wechat"].rect.width == 900
    assert by_app["wechat"].rect.height == 600
    assert not any(p.stacked or p.unplaced for p in best.placements)

    for cand in plan.candidates:
        _assert_zero_m1_violations(req, cand)


def test_golden_quad_1360_triggers_level2_stacking() -> None:
    """§9.6 对比用例：最小档升至 1360 且副窗口对无法单列堆叠时，自动退至 2 级叠放格。"""
    base = _golden_windows(1360)
    # Edge 最小高设为 780（600 + 8 + 780 = 1388 > 1376，阻止微信与 Edge 上下硬挤）
    edge_taller = _win_input(
        3,
        "edge",
        WindowRole.REFERENCE,
        0.45,
        (SizeTier(1128, 780, 1376, "可读列"), SizeTier(1448, 780, 1376, "宽列")),
        shape=ContentShape.DOCUMENT,
        height_rule=HeightRule.FREE,
        min_size=(1128, 780),
        saturation_width=1448,
    )
    req_1280 = ArrangeRequest(
        work_area=WORK_AREA,
        layout_mode=LayoutMode.TILED,
        windows=(
            _golden_windows(1280)[0],
            _win_input(
                2,
                "terminal",
                WindowRole.COMPANION,
                0.75,
                (SizeTier(1216, 580, 1376, "120列"),),
                shape=ContentShape.TEXT_STREAM,
                height_rule=HeightRule.FREE,
                saturation_width=1216,
            ),
            edge_taller,
            base[3],
        ),
    )
    assert solve(req_1280).candidates[0].relaxation_level == 0

    req = ArrangeRequest(
        work_area=WORK_AREA,
        layout_mode=LayoutMode.TILED,
        windows=(base[0], req_1280.windows[1], edge_taller, base[3]),
    )
    plan = solve(req)

    assert len(plan.candidates) >= 1
    best = plan.candidates[0]
    assert best.relaxation_level == 2
    assert "松弛 2 级" in best.explanation
    assert len(best.stack_groups) == 1

    by_app = {p.app_id: p for p in best.placements}
    assert not by_app["antigravity"].stacked
    assert by_app["antigravity"].rect.width >= 1360
    # 最低权重的微信与 Edge 并入共享叠放格
    assert by_app["edge"].stacked
    assert by_app["wechat"].stacked
    assert by_app["edge"].rect == by_app["wechat"].rect
    assert set(best.stack_groups[0]) == {by_app["edge"].hwnd, by_app["wechat"].hwnd}

    for cand in plan.candidates:
        _assert_zero_m1_violations(req, cand)


def test_window_counts_1_2_3_5_8_and_overflow() -> None:
    """覆盖 0、1、2、3、5、8 及 >8 窗口规模的正常求解、取整居中与零硬违例。"""
    assert solve(ArrangeRequest(work_area=WORK_AREA, windows=())).candidates == ()

    for count in (1, 2, 3, 5, 8, 10):
        wins = tuple(
            _win_input(
                i + 1,
                f"app_{i + 1}",
                WindowRole.PRIMARY
                if i == 0
                else (
                    WindowRole.COMPANION
                    if i == 1
                    else (
                        WindowRole.AMBIENT
                        if i == count - 1 and count >= 3
                        else WindowRole.REFERENCE
                    )
                ),
                max(0.15, 1.0 - i * 0.08),
                (
                    SizeTier(600, 320, 1376, "min"),
                    SizeTier(760, 360, 1376, "pref"),
                ),
                shape=ContentShape.DOCUMENT,
                height_rule=HeightRule.FREE,
                saturation_width=920,
            )
            for i in range(count)
        )
        req = ArrangeRequest(work_area=WORK_AREA, windows=wins, layout_mode=LayoutMode.TILED)
        plan = solve(req)
        assert len(plan.candidates) >= 1
        sigs = [c.structure_signature for c in plan.candidates]
        assert len(sigs) == len(set(sigs))
        # 验证按总代价升序排列
        costs = [c.total_cost for c in plan.candidates]
        assert costs == sorted(costs)

        if count == 1:
            # 单窗口紧凑居中验证：左右空白相等且宽度 8px 对齐
            p0 = plan.candidates[0].placements[0]
            assert p0.rect.width % 8 == 0
            left_margin = p0.rect.x - 8
            right_margin = (2560 - 8) - (p0.rect.x + p0.rect.width)
            assert abs(left_margin - right_margin) <= 1

        if count == 10:
            # >8 窗口必须自动将超限低权重窗口合入叠放格
            assert plan.candidates[0].relaxation_level >= 2
            assert any(p.stacked for p in plan.candidates[0].placements)

        for cand in plan.candidates:
            _assert_zero_m1_violations(req, cand)


def test_slack_fill_vs_compact_center_and_height_snapping() -> None:
    """验证 FILL 策略铺满工作区，且高度在 ±3% 误差内优先吸附到 1/2、2/3、1/3。"""
    # 宽度 1392 在 aspect_ratio=2.0 下理想高度为 696 = 1392 * 1/2（吸附点）
    w1 = _win_input(
        1,
        "player",
        WindowRole.PRIMARY,
        1.0,
        (SizeTier(1200, 500, 1376), SizeTier(1400, 500, 1376)),
        height_rule=HeightRule.ASPECT,
        saturation_width=1400,
        aspect_ratio=1400.0 / 690.0,  # 理想高 690，距 1392*1/2=696 差 0.86% <= 3%
    )
    req_compact = ArrangeRequest(
        work_area=WORK_AREA, windows=(w1,), slack_strategy=SlackStrategy.COMPACT_CENTER
    )
    req_fill = ArrangeRequest(work_area=WORK_AREA, windows=(w1,), slack_strategy=SlackStrategy.FILL)

    c_compact = solve(req_compact).candidates[0]
    c_fill = solve(req_fill).candidates[0]

    assert c_compact.placements[0].rect.width == 1400
    assert c_compact.placements[0].rect.height == 696  # 精确吸附到工作区高度 1392 的 1/2
    assert c_fill.placements[0].rect.width == 2544
    assert c_fill.placements[0].rect.height == 1376


def test_relaxation_level_1_browser_compact_and_terminal_rows() -> None:
    """验证松弛 1 级：解锁浏览器 compact 档与终端 40->30 行，同时保持多栏硬最小档不塌缩。"""
    # 1600 + 8 + 1100 = 2708 > 2544（0 级无解），compact 920 时 2528 <= 2544 可解
    ide = _win_input(
        1,
        "ide",
        WindowRole.PRIMARY,
        1.0,
        (SizeTier(1600, 800, 1376, "三栏硬门槛"),),
        shape=ContentShape.MULTIPANE,
        height_rule=HeightRule.ASPECT,
        aspect_ratio=1.6,
    )
    browser = _win_input(
        2,
        "edge",
        WindowRole.REFERENCE,
        0.5,
        (
            SizeTier(920, 600, 1376, "compact", quality=0.75),
            SizeTier(1100, 700, 1376, "viewport", quality=1.0),
        ),
        shape=ContentShape.DOCUMENT,
        height_rule=HeightRule.FREE,
        source=EnvelopeSource.PRESET,
    )
    req_browser = ArrangeRequest(
        work_area=WORK_AREA, windows=(ide, browser), layout_mode=LayoutMode.TILED
    )
    plan_b = solve(req_browser)
    assert plan_b.candidates[0].relaxation_level == 1
    by_app_b = {p.app_id: p for p in plan_b.candidates[0].placements}
    assert by_app_b["ide"].rect.width >= 1600
    assert by_app_b["edge"].rect.width >= 920
    _assert_zero_m1_violations(req_browser, plan_b.candidates[0])

    # 两个宽终端：宽度 1400+8+1400 > 2544 只能上下叠；0 级 850+8+850 = 1708 > 1376 无解，
    # 1 级退至 30 行（655px）：655+8+655 = 1318 <= 1376 可解
    t1 = _win_input(
        10,
        "claude_code",
        WindowRole.PRIMARY,
        1.0,
        (SizeTier(1400, 850, 1376, "120列"),),
        shape=ContentShape.TEXT_STREAM,
        height_rule=HeightRule.FREE,
        source=EnvelopeSource.PRESET,
    )
    t2 = _win_input(
        11,
        "codex",
        WindowRole.COMPANION,
        0.7,
        (SizeTier(1400, 850, 1376, "120列"),),
        shape=ContentShape.TEXT_STREAM,
        height_rule=HeightRule.FREE,
        source=EnvelopeSource.PRESET,
    )
    req_term = ArrangeRequest(work_area=WORK_AREA, windows=(t1, t2), layout_mode=LayoutMode.TILED)
    plan_t = solve(req_term)
    assert plan_t.candidates[0].relaxation_level == 1
    for p in plan_t.candidates[0].placements:
        assert p.rect.width >= 1400
    _assert_zero_m1_violations(req_term, plan_t.candidates[0], allow_terminal_30_rows=True)


def test_relaxation_level_3_unplaced_window() -> None:
    """验证松弛 3 级：当低权重窗口超出可用空闲区连叠放格都放不下时，标记 unplaced=True。"""
    orig_ambient = Rect(200, 100, 1680, 960)
    obstacle = Rect(1440, 0, 1120, 1392)
    pri = _win_input(
        1,
        "ide",
        WindowRole.PRIMARY,
        1.0,
        (SizeTier(1280, 720, 1376),),
        shape=ContentShape.MULTIPANE,
        height_rule=HeightRule.ASPECT,
        aspect_ratio=1.5,
    )
    big_secondary = _win_input(
        2,
        "big_tool",
        WindowRole.AMBIENT,
        0.2,
        (SizeTier(1680, 900, 1376),),
        shape=ContentShape.FIXED,
        height_rule=HeightRule.FIXED,
        min_size=(1680, 900),
        current_rect=orig_ambient,
    )
    req = ArrangeRequest(work_area=WORK_AREA, windows=(pri, big_secondary), obstacles=(obstacle,))
    plan = solve(req)

    best = plan.candidates[0]
    assert best.relaxation_level == 3
    assert "松弛 3 级" in best.explanation

    by_app = {p.app_id: p for p in best.placements}
    assert not by_app["ide"].unplaced
    assert by_app["big_tool"].unplaced
    assert by_app["big_tool"].tier_index == -1
    assert by_app["big_tool"].rect == orig_ambient
    _assert_zero_m1_violations(req, best)


def test_obstacles_and_pinned_windows_avoided() -> None:
    """验证障碍物与 pinned=True 锁定窗口被严格避让且锁定窗口保持原位。"""
    pinned_rect = Rect(0, 0, 700, 1392)
    obstacle_rect = Rect(2200, 0, 360, 1392)

    w_pinned = _win_input(
        1,
        "pinned_chat",
        WindowRole.AMBIENT,
        0.3,
        (SizeTier(700, 600, 1392),),
        current_rect=pinned_rect,
        pinned=True,
    )
    w_pri = _win_input(
        2,
        "ide",
        WindowRole.PRIMARY,
        1.0,
        (SizeTier(1200, 700, 1376),),
        saturation_width=1400,
    )
    req = ArrangeRequest(
        work_area=WORK_AREA,
        windows=(w_pinned, w_pri),
        obstacles=(obstacle_rect,),
    )
    plan = solve(req)
    best = plan.candidates[0]
    by_app = {p.app_id: p for p in best.placements}

    assert by_app["pinned_chat"].rect == pinned_rect
    ide_rect = by_app["ide"].rect
    assert not rects_overlap(ide_rect, pinned_rect)
    assert not rects_overlap(ide_rect, obstacle_rect)
    assert ide_rect.x >= 700 and ide_rect.x + ide_rect.width <= 2200
    _assert_zero_m1_violations(req, best)


def test_m9_determinism_100_runs() -> None:
    """验证 M9 确定性指标：相同输入重复求解 100 次，输出 100% 完全一致。"""
    req = ArrangeRequest(work_area=WORK_AREA, windows=_golden_windows(1280))
    baseline = solve(req)
    assert len(baseline.candidates) >= 1

    for _ in range(99):
        assert solve(req) == baseline


def test_m10_latency_budget_n5_and_n8() -> None:
    """验证 M10 求解延迟指标：n=5 的 p95 < 100 ms，n=8 的 p95 < 300 ms。"""
    wins_5 = (
        *_golden_windows(1280),
        _win_input(
            5,
            "notes",
            WindowRole.REFERENCE,
            0.35,
            (SizeTier(640, 420, 1376), SizeTier(840, 480, 1376)),
            shape=ContentShape.DOCUMENT,
            saturation_width=960,
        ),
    )
    req_5 = ArrangeRequest(work_area=WORK_AREA, windows=wins_5)
    # 预热一次消除模块首次缓存抖动，再采样 20 次计算 p95
    solve(req_5)
    samples_5: list[float] = []
    for _ in range(20):
        t0 = time.perf_counter()
        plan5 = solve(req_5)
        samples_5.append((time.perf_counter() - t0) * 1000.0)
        assert plan5.candidates
    samples_5.sort()
    p95_n5 = samples_5[int(len(samples_5) * 0.95) - 1]
    assert p95_n5 < 100.0, f"n=5 求解 p95 超出 100ms 预算: {p95_n5:.2f} ms"

    wins_8 = tuple(
        _win_input(
            i + 1,
            f"win_{i + 1}",
            WindowRole.PRIMARY if i == 0 else WindowRole.REFERENCE,
            1.0 - i * 0.08,
            (SizeTier(560, 320, 1376),),
            shape=ContentShape.DOCUMENT,
            saturation_width=800,
        )
        for i in range(8)
    )
    req_8 = ArrangeRequest(work_area=WORK_AREA, windows=wins_8)
    solve(req_8)
    samples_8: list[float] = []
    for _ in range(10):
        t0 = time.perf_counter()
        plan8 = solve(req_8)
        samples_8.append((time.perf_counter() - t0) * 1000.0)
        assert plan8.candidates
    samples_8.sort()
    p95_n8 = samples_8[int(len(samples_8) * 0.95) - 1]
    assert p95_n8 < 300.0, f"n=8 求解 p95 超出 300ms 预算: {p95_n8:.2f} ms"


def _stability_requests() -> tuple[ArrangeRequest, ArrangeRequest]:
    """读取 11（三窗口）与 12（加入背景微信）两个基准场景的请求。"""
    from pathlib import Path

    from wm.arrange.bench import load_scenario

    base_dir = Path(__file__).resolve().parents[1] / "src" / "wm" / "arrange" / "scenarios"
    base = load_scenario(base_dir / "11_stability_base.json").request
    added = load_scenario(base_dir / "12_stability_add_ambient.json").request
    return base, added


def test_same_input_with_previous_rects_is_deterministic() -> None:
    """带 previous_rects 的增量候选路径同样必须对相同输入输出逐位一致。"""
    base, added = _stability_requests()
    for req in (base, added):
        baseline = solve(req)
        for _ in range(20):
            assert solve(req) == baseline


def test_adding_ambient_window_moves_only_newcomer() -> None:
    """集合只多出一个背景窗口时，已有窗口保持上次位置，新窗口落在空闲区。"""
    base, added = _stability_requests()
    prev_best = solve(base).candidates[0]
    prev = {p.hwnd: p.rect for p in prev_best.placements}

    req = ArrangeRequest(
        work_area=added.work_area,
        windows=added.windows,
        margin=added.margin,
        gap=added.gap,
        previous_rects=prev,
        associations=added.associations,
    )
    best = solve(req).candidates[0]
    after = {p.hwnd: p.rect for p in best.placements}
    for hwnd, rect in prev.items():
        assert after[hwnd] == rect, f"窗口 {hwnd} 不应移动"
    newcomer = after[1104]
    assert not any(rects_overlap(newcomer, r) for r in prev.values())
    _assert_zero_m1_violations(req, best)


def test_removing_ambient_window_moves_nobody() -> None:
    """去掉背景窗口后，其余窗口保持原位，只是空出一块空闲区。"""
    base, added = _stability_requests()
    first = solve(added).candidates[0]
    prev = {p.hwnd: p.rect for p in first.placements}
    req = ArrangeRequest(
        work_area=base.work_area,
        windows=base.windows,
        margin=base.margin,
        gap=base.gap,
        previous_rects={h: r for h, r in prev.items() if h != 1104},
        associations=base.associations,
    )
    best = solve(req).candidates[0]
    for p in best.placements:
        assert p.rect == prev[p.hwnd], f"窗口 {p.hwnd} 不应移动"
