"""快照 → 学习样本（gain 规则、重复/离群修正、Top-3 构造）的单元测试。"""

from __future__ import annotations

import dataclasses

from wm.arrange.bench import load_scenarios
from wm.arrange.geom import normalize_rect
from wm.arrange.search import solve
from wm.observe import Snapshot, SnapshotWindow
from wm.observe.samples import (
    GAIN_CAP,
    ApplyContext,
    GainKind,
    build_observation,
    classify_snapshot,
    outlier_factor,
    repeat_count,
)
from wm.observe.store import Observation
from wm.types import ArrangeRequest, ArrangeWeights, Rect

_SPEC = next(s for s in load_scenarios() if s.name.startswith("04_"))
REQ: ArrangeRequest = _SPEC.request
WORK = REQ.work_area
HWNDS = [w.hwnd for w in REQ.windows]
APPS = {w.hwnd: w.envelope.app_id for w in REQ.windows}


def hand_layout(shift: int = 0) -> dict[int, Rect]:
    """一种与求解器结果明显不同的手摆布局：三窗口横向并排。"""
    third = WORK.width // 3
    return {
        h: Rect(i * third + shift, 40, third - 20, WORK.height - 80) for i, h in enumerate(HWNDS)
    }


def make_snap(
    rects: dict[int, Rect],
    *,
    first: float = 100.0,
    adjusted: tuple[int, ...] | None = None,
) -> Snapshot:
    adj = set(rects) if adjusted is None else set(adjusted)
    wins = tuple(
        SnapshotWindow(h, APPS[h], normalize_rect(r, WORK), z, h in adj)
        for z, (h, r) in enumerate(rects.items())
    )
    return Snapshot(first + 20, first, first + 1, wins, WORK, (2560, 1440), 96)


def ctx_for(after: dict[int, Rect], before: dict[int, Rect], at: float = 90.0) -> ApplyContext:
    return ApplyContext(at, before, after)


def test_from_scratch_sample_has_cost_vectors_and_top3() -> None:
    obs = build_observation(make_snap(hand_layout()), REQ)
    assert obs is not None
    assert obs.kind == "from_scratch"
    assert obs.gain <= 0.7 + 1e-9 and obs.gain > 0
    assert set(obs.chosen) == set(ArrangeWeights().to_dict())
    assert 1 <= len(obs.skipped) <= 3
    assert all(set(s) == set(obs.chosen) for s in obs.skipped)
    # 只含数字与应用集合信息，没有标题字段
    assert len(obs.app_hash) == 16
    assert obs.app_ids == tuple(sorted(APPS.values()))
    assert len(obs.rects) == 3


def test_candidate_identical_to_user_layout_is_dropped() -> None:
    best = solve(REQ).candidates[0]
    mine = {p.hwnd: p.rect for p in best.placements}
    obs = build_observation(make_snap(mine), REQ)
    top3 = solve(REQ).candidates[:3]
    if obs is not None:  # 其余候选仍与用户布局不同
        assert len(obs.skipped) < len(top3)


def test_needs_two_adjusted_windows_from_scratch() -> None:
    snap = make_snap(hand_layout(), adjusted=(HWNDS[0],))
    assert classify_snapshot(snap, None) == (GainKind.NONE, 0.0)
    assert build_observation(snap, REQ) is None


def test_auto_arrange_then_manual_adjust_gain_one() -> None:
    before = hand_layout()
    after = {h: dataclasses.replace(r, x=r.x + 200) for h, r in before.items()}
    snap_rects = dict(after)
    snap_rects[HWNDS[0]] = Rect(300, 100, 900, 800)  # 手改了一个
    snap = make_snap(snap_rects, first=100.0, adjusted=(HWNDS[0],))
    kind, gain = classify_snapshot(snap, ctx_for(after, before, at=90.0))
    assert (kind, gain) == (GainKind.AUTO_ADJUST, 1.0)
    obs = build_observation(snap, REQ, ctx=ctx_for(after, before, at=90.0))
    assert obs is not None and obs.kind == "auto_adjust"


def test_adjust_after_more_than_60s_counts_as_from_scratch() -> None:
    before = hand_layout()
    after = {h: dataclasses.replace(r, x=r.x + 200) for h, r in before.items()}
    snap = make_snap(hand_layout(shift=500), first=200.0)
    kind, gain = classify_snapshot(snap, ctx_for(after, before, at=90.0))
    assert (kind, gain) == (GainKind.FROM_SCRATCH, 0.7)


def test_no_change_after_arrange_gain_zero() -> None:
    before = hand_layout()
    after = {h: dataclasses.replace(r, x=r.x + 200) for h, r in before.items()}
    snap = make_snap(dict(after), first=100.0)
    assert classify_snapshot(snap, ctx_for(after, before))[1] == 0.0
    assert build_observation(snap, REQ, ctx=ctx_for(after, before)) is None


def test_immediate_undo_gain_point_three_and_chosen_is_restored_layout() -> None:
    before = hand_layout()
    after = {h: dataclasses.replace(r, x=r.x + 200) for h, r in before.items()}
    snap = make_snap(dict(before), first=100.0)
    ctx = ctx_for(after, before)
    assert classify_snapshot(snap, ctx) == (GainKind.UNDO, 0.3)
    obs = build_observation(snap, REQ, ctx=ctx)
    assert obs is not None and obs.kind == "undo"
    assert obs.gain <= 0.3 + 1e-9
    # chosen 是“还原前布局”的代价向量
    plain = build_observation(snap, REQ)
    assert plain is not None and plain.chosen == obs.chosen


def test_repeat_raises_gain_up_to_cap() -> None:
    first = build_observation(make_snap(hand_layout()), REQ)
    assert first is not None
    past = [dataclasses.replace(first, ts=float(i)) for i in range(20)]
    assert repeat_count(first.app_hash, first.rects, past) == 20
    again = build_observation(make_snap(hand_layout(shift=5)), REQ, past=past[:3])
    assert again is not None and again.gain > first.gain
    capped = build_observation(make_snap(hand_layout()), REQ, past=past)
    assert capped is not None and capped.gain <= GAIN_CAP + 1e-9
    assert capped.gain > 1.0


def test_repeat_ignores_different_apps_or_layouts() -> None:
    first = build_observation(make_snap(hand_layout()), REQ)
    assert first is not None
    other_apps = dataclasses.replace(first, app_hash="x" * 16)
    far = Observation(
        1.0, first.app_hash, "x", 1.0, {}, [], tuple((0.9, 0.9, 0.1, 0.1) for _ in first.rects)
    )
    assert repeat_count(first.app_hash, first.rects, [other_apps, far]) == 0


def test_outlier_lowers_gain_but_never_drops() -> None:
    assert outlier_factor(0.5) == 1.0
    assert outlier_factor(2.0) == 1.0
    assert 0.2 <= outlier_factor(6.0) < 1.0
    assert outlier_factor(1e6) == 0.2
    # 极端糟糕的手摆：全部叠在左上角的小块
    tiny = {h: Rect(10 + i, 10 + i, 300, 200) for i, h in enumerate(HWNDS)}
    ordinary = build_observation(make_snap(hand_layout()), REQ)
    bad = build_observation(make_snap(tiny), REQ)
    assert ordinary is not None and bad is not None
    assert 0 < bad.gain < ordinary.gain


def test_mismatched_work_area_or_windows_returns_none() -> None:
    snap = make_snap(hand_layout())
    assert (
        build_observation(dataclasses.replace(snap, work_area=Rect(0, 0, 1000, 800)), REQ) is None
    )
    only_one = dataclasses.replace(snap, windows=snap.windows[:1])
    assert build_observation(only_one, REQ) is None
