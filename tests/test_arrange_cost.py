"""多窗口排布 11 项归一化代价函数（wm.arrange.cost）单元测试。"""

from __future__ import annotations

import pytest

from wm.arrange.cost import evaluate_candidate
from wm.types import (
    ArrangeRequest,
    ArrangeWeights,
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    InteractionMode,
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

WORK_AREA = Rect(0, 0, 2560, 1392)
EXPECTED_KEYS = {
    "shortfall",
    "growth",
    "role_order",
    "aspect",
    "eccentricity",
    "adjacency",
    "free_space",
    "edge_dock",
    "alignment",
    "stability",
    "preference",
    "overlap",
}


def _make_input(
    hwnd: int,
    app_id: str,
    role: WindowRole,
    *,
    weight: float = 0.8,
    tiers: tuple[SizeTier, ...] | None = None,
    height_rule: HeightRule = HeightRule.ASPECT,
    source: EnvelopeSource = EnvelopeSource.MEASURED,
    saturation_width: int | None = None,
    aspect_ratio: float | None = 1.6,
    current_rect: Rect | None = None,
    pinned: bool = False,
    recently_moved: bool = False,
) -> ArrangeWindowInput:
    """构造测试用 ArrangeWindowInput。"""
    monitor = MonitorInfo(handle=1, work_area=WORK_AREA, dpi=96, resolution=(2560, 1440))
    rect = current_rect or Rect(100, 100, 1280, 800)
    win = WindowInfo(
        hwnd=hwnd,
        process_name=f"{app_id}.exe",
        class_name="TestWinClass",
        title=app_id,
        rect=rect,
        monitor=monitor,
        min_size=(320, 240),
    )
    traits = WindowTraits(
        role_hint=role,
        shape=ContentShape.MULTIPANE if role is WindowRole.PRIMARY else ContentShape.DOCUMENT,
        interaction=InteractionMode.TYPING
        if role is WindowRole.PRIMARY
        else InteractionMode.READING,
        privacy=PrivacyLevel.NORMAL,
        confidence=1.0,
        source="rule",
    )
    use_tiers = tiers or (
        SizeTier(width=1280, min_height=700, max_height=1376, label="min"),
        SizeTier(width=1600, min_height=700, max_height=1376, label="pref"),
        SizeTier(width=2000, min_height=700, max_height=1376, label="sat"),
    )
    env = SizeEnvelope(
        app_id=app_id,
        tiers=use_tiers,
        height_rule=height_rule,
        source=source,
        min_size=(320, 240),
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


def test_empty_placements_returns_zero() -> None:
    """空放置列表应返回 (0.0, {})。"""
    req = ArrangeRequest(work_area=WORK_AREA, windows=())
    total, breakdown = evaluate_candidate((), req)
    assert total == 0.0
    assert breakdown == {}


def test_all_11_terms_present_normalized_and_weighted_sum() -> None:
    """验证全部 11 项均存在、范围合法，且 total_cost 精确等于加权点积。"""
    w1 = _make_input(1, "antigravity", WindowRole.PRIMARY, weight=1.0)
    w2 = _make_input(
        2,
        "wechat",
        WindowRole.AMBIENT,
        weight=0.2,
        tiers=(SizeTier(900, 600, 600),),
        height_rule=HeightRule.FIXED,
        aspect_ratio=1.5,
    )
    weights = ArrangeWeights(shortfall=4.0, growth=1.5, preference=2.5)
    req = ArrangeRequest(
        work_area=WORK_AREA,
        windows=(w1, w2),
        weights=weights,
        associations={("antigravity", "wechat"): 0.5},
        previous_rects={1: Rect(50, 50, 1280, 800)},
        preferred_sides={"antigravity": "left"},
    )
    placements = (
        WindowPlacement(1, "antigravity", Rect(8, 8, 1500, 960), WindowRole.PRIMARY, 0),
        WindowPlacement(2, "wechat", Rect(1516, 784, 900, 600), WindowRole.AMBIENT, 0),
    )

    total, breakdown = evaluate_candidate(placements, req)
    assert set(breakdown.keys()) == EXPECTED_KEYS

    for key, val in breakdown.items():
        if key == "preference":
            assert -1.0 <= val <= 0.0, f"preference 越界: {val}"
        else:
            assert 0.0 <= val <= 1.0, f"{key} 未归一化到 [0, 1]: {val}"

    w_dict = weights.to_dict()
    expected_total = sum(w_dict[k] * breakdown[k] for k in EXPECTED_KEYS)
    assert total == pytest.approx(expected_total)

    # 显式传入与自动推导一致的 effective_area 结果完全相同
    total2, breakdown2 = evaluate_candidate(placements, req, effective_area=Rect(8, 8, 2544, 1376))
    assert total2 == pytest.approx(total)
    assert breakdown2 == breakdown


def test_shortfall_and_growth_direction() -> None:
    """面积低于偏好档产生 shortfall，向饱和面积增长降低 growth。"""
    w1 = _make_input(1, "ide", WindowRole.PRIMARY, weight=1.0, saturation_width=2000)
    req = ArrangeRequest(work_area=WORK_AREA, windows=(w1,))

    small = (WindowPlacement(1, "ide", Rect(480, 200, 1280, 720), WindowRole.PRIMARY, 0),)
    pref = (WindowPlacement(1, "ide", Rect(480, 196, 1600, 1000), WindowRole.PRIMARY, 1),)
    sat = (WindowPlacement(1, "ide", Rect(280, 71, 2000, 1250), WindowRole.PRIMARY, 2),)
    unplaced = (
        WindowPlacement(1, "ide", Rect(100, 100, 1280, 720), WindowRole.PRIMARY, -1, unplaced=True),
    )

    _, b_small = evaluate_candidate(small, req)
    _, b_pref = evaluate_candidate(pref, req)
    _, b_sat = evaluate_candidate(sat, req)
    _, b_unplaced = evaluate_candidate(unplaced, req)

    assert b_pref["shortfall"] == 0.0
    assert 0.0 < b_small["shortfall"] < b_unplaced["shortfall"] == 1.0
    assert b_sat["growth"] < b_pref["growth"] < b_small["growth"]


def test_role_order_penalizes_smaller_primary() -> None:
    """主角面积小于非背景窗口时触发 role_order 惩罚，但小于背景窗口不误判。"""
    w_pri = _make_input(1, "ide", WindowRole.PRIMARY, weight=1.0)
    w_comp = _make_input(2, "term", WindowRole.COMPANION, weight=0.7)
    req = ArrangeRequest(work_area=WORK_AREA, windows=(w_pri, w_comp))

    ok_p = (
        WindowPlacement(1, "ide", Rect(8, 8, 1400, 900), WindowRole.PRIMARY, 0),
        WindowPlacement(2, "term", Rect(1416, 8, 1100, 900), WindowRole.COMPANION, 0),
    )
    bad_p = (
        WindowPlacement(1, "ide", Rect(8, 8, 1100, 800), WindowRole.PRIMARY, 0),
        WindowPlacement(2, "term", Rect(1116, 8, 1400, 900), WindowRole.COMPANION, 0),
    )

    _, b_ok = evaluate_candidate(ok_p, req)
    _, b_bad = evaluate_candidate(bad_p, req)
    assert b_ok["role_order"] == 0.0
    assert b_bad["role_order"] > 0.25


def test_aspect_and_eccentricity_and_edge_dock() -> None:
    """验证长宽比偏差、主角偏心距与背景窗口贴边惩罚。"""
    w_pri = _make_input(1, "ide", WindowRole.PRIMARY, aspect_ratio=1.6)
    w_amb = _make_input(
        2,
        "wechat",
        WindowRole.AMBIENT,
        tiers=(SizeTier(600, 500, 500),),
        height_rule=HeightRule.FIXED,
        aspect_ratio=1.2,
    )
    req = ArrangeRequest(work_area=WORK_AREA, windows=(w_pri, w_amb))

    # 主角居中且 1600x1000 精确命中 1.6；微信贴右下角
    ideal = (
        WindowPlacement(1, "ide", Rect(480, 196, 1600, 1000), WindowRole.PRIMARY, 1),
        WindowPlacement(2, "wechat", Rect(1952, 884, 600, 500), WindowRole.AMBIENT, 0),
    )
    # 主角偏左且拉成细长条；微信悬空在中央
    skewed = (
        WindowPlacement(1, "ide", Rect(8, 8, 800, 1300), WindowRole.PRIMARY, 0),
        WindowPlacement(2, "wechat", Rect(980, 440, 600, 500), WindowRole.AMBIENT, 0),
    )

    _, b_ideal = evaluate_candidate(ideal, req)
    _, b_skewed = evaluate_candidate(skewed, req)

    assert b_ideal["aspect"] == pytest.approx(0.0, abs=1e-6)
    assert b_skewed["aspect"] == pytest.approx(0.5)
    assert b_ideal["eccentricity"] == pytest.approx(0.0, abs=1e-6)
    assert b_skewed["eccentricity"] > 0.5
    assert b_ideal["edge_dock"] == 0.0
    assert b_skewed["edge_dock"] > 0.5


def test_adjacency_free_space_and_alignment() -> None:
    """验证关联窗口距离、空白连续度与共边对齐惩罚。"""
    w1 = _make_input(1, "ide", WindowRole.PRIMARY)
    w2 = _make_input(2, "term", WindowRole.COMPANION)
    w3 = _make_input(3, "doc", WindowRole.REFERENCE)
    req = ArrangeRequest(
        work_area=WORK_AREA,
        windows=(w1, w2, w3),
        associations={("term", "ide"): 1.0},  # 测试反向键名同样生效
    )

    # ide 与 term 紧邻且顶底对齐，右侧留一整块连续空白
    close_aligned = (
        WindowPlacement(1, "ide", Rect(8, 8, 900, 900), WindowRole.PRIMARY, 0),
        WindowPlacement(2, "term", Rect(916, 8, 700, 900), WindowRole.COMPANION, 0),
        WindowPlacement(3, "doc", Rect(1624, 8, 500, 900), WindowRole.REFERENCE, 0),
    )
    # ide 与 term 被隔在屏幕两端，且相邻顶底全部错位
    far_misaligned = (
        WindowPlacement(1, "ide", Rect(8, 8, 800, 850), WindowRole.PRIMARY, 0),
        WindowPlacement(3, "doc", Rect(816, 60, 800, 850), WindowRole.REFERENCE, 0),
        WindowPlacement(2, "term", Rect(1624, 120, 800, 850), WindowRole.COMPANION, 0),
    )

    _, b_good = evaluate_candidate(close_aligned, req)
    _, b_bad = evaluate_candidate(far_misaligned, req)

    assert b_good["adjacency"] < b_bad["adjacency"]
    assert b_good["alignment"] == 0.0
    assert b_bad["alignment"] == 1.0
    assert b_good["free_space"] < b_bad["free_space"]


def test_stability_recently_moved_10x_multiplier() -> None:
    """用户近 30s 手动移动过的窗口（recently_moved=True）位移代价应精确放大 10 倍。"""
    prev_rect = Rect(100, 100, 1280, 800)
    moved_rect = Rect(110, 105, 1280, 800)  # 位移取小，保证 ×10 后仍未触及 1.0 的截断

    w_normal = _make_input(
        1, "ide", WindowRole.PRIMARY, current_rect=prev_rect, recently_moved=False
    )
    w_recent = _make_input(
        1, "ide", WindowRole.PRIMARY, current_rect=prev_rect, recently_moved=True
    )

    req_normal = ArrangeRequest(
        work_area=WORK_AREA, windows=(w_normal,), previous_rects={1: prev_rect}
    )
    req_recent = ArrangeRequest(
        work_area=WORK_AREA, windows=(w_recent,), previous_rects={1: prev_rect}
    )
    req_recent_no_prev = ArrangeRequest(work_area=WORK_AREA, windows=(w_recent,))

    placements = (WindowPlacement(1, "ide", moved_rect, WindowRole.PRIMARY, 0),)

    _, b_norm = evaluate_candidate(placements, req_normal)
    _, b_rec = evaluate_candidate(placements, req_recent)
    _, b_rec_noprev = evaluate_candidate(placements, req_recent_no_prev)

    assert b_norm["stability"] > 0.0
    assert b_rec["stability"] == pytest.approx(10.0 * b_norm["stability"])
    assert b_rec_noprev["stability"] == pytest.approx(10.0 * b_norm["stability"])


def test_preference_bonus_reduces_total_cost() -> None:
    """命中 preferred_sides 或 scene_rects 时 preference 为负值并降低总代价。"""
    w1 = _make_input(1, "ide", WindowRole.PRIMARY)
    w2 = _make_input(2, "doc", WindowRole.REFERENCE)
    left_rect = Rect(8, 8, 1268, 1376)
    right_rect = Rect(1284, 8, 1268, 1376)

    req = ArrangeRequest(
        work_area=WORK_AREA,
        windows=(w1, w2),
        preferred_sides={"ide": "left", "doc": "right"},
        scene_rects={"ide": left_rect, "doc": right_rect},
    )

    matched = (
        WindowPlacement(1, "ide", left_rect, WindowRole.PRIMARY, 0),
        WindowPlacement(2, "doc", right_rect, WindowRole.REFERENCE, 0),
    )
    swapped = (
        WindowPlacement(1, "ide", right_rect, WindowRole.PRIMARY, 0),
        WindowPlacement(2, "doc", left_rect, WindowRole.REFERENCE, 0),
    )

    cost_match, b_match = evaluate_candidate(matched, req)
    cost_swap, b_swap = evaluate_candidate(swapped, req)

    assert b_match["preference"] == pytest.approx(-1.0)
    assert b_swap["preference"] == pytest.approx(0.0, abs=0.05)
    assert cost_match < cost_swap
