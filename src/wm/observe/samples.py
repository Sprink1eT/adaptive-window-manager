"""快照 → 学习样本：用户摆法 vs 求解器 Top-3，并按场景给出 gain（纯逻辑）。

思路与问卷分析一致：把用户的排布当成一个候选，用 ``evaluate_candidate`` 得到它的
分项代价向量（chosen），再在同一场景上调 ``solve`` 取 Top-3 作为“没被选中”的候选（skipped），
交给 ``learn.fit_weights`` 去拟合：哪些代价项用户其实不在乎，哪些更在乎。
"""

from __future__ import annotations

import dataclasses
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from enum import Enum

from wm.arrange.cost import evaluate_candidate
from wm.arrange.geom import denormalize_rect, normalize_rect
from wm.observe.geometry import NRect, nrect_iou
from wm.observe.stability import MIN_MOVE_PX, Snapshot, max_edge_shift
from wm.observe.store import Observation, app_set_hash
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWindowInput,
    LayoutCandidate,
    Rect,
    SizeEnvelope,
    WindowPlacement,
)

AUTO_ADJUST_WINDOW_S = 60.0  # 自动排布后多久内的手改算“对排布结果的纠正”
GAIN_AUTO_ADJUST = 1.0
GAIN_FROM_SCRATCH = 0.7
GAIN_UNDO = 0.3
GAIN_CAP = 1.5
REPEAT_STEP = 0.1  # 每出现一次相近摆法，gain 加这么多
REPEAT_TOLERANCE = 0.06  # 相近：每个窗口的归一化矩形各分量差都不超过它
FROM_SCRATCH_MIN_ADJUSTED = 2
OUTLIER_FREE_MARGIN = 2.0  # 用户摆法比最优候选差多少以内不算离群（加权代价单位）
OUTLIER_FLOOR = 0.2
DUPLICATE_CANDIDATE_IOU = 0.97  # 与用户摆法几乎一样的候选没有信息量，剔除
TOP_K = 3


class GainKind(Enum):
    """样本类别。"""

    AUTO_ADJUST = "auto_adjust"
    FROM_SCRATCH = "from_scratch"
    UNDO = "undo"
    NONE = "none"


@dataclass(frozen=True)
class ApplyContext:
    """本软件最近一次自动排布：``hwnd -> 排布前/排布后矩形``。"""

    applied_at: float
    before_rects: Mapping[int, Rect]
    after_rects: Mapping[int, Rect]


def _snapshot_rects(snap: Snapshot) -> dict[int, Rect]:
    return {w.hwnd: denormalize_rect(w.norm_rect, snap.work_area) for w in snap.windows}


def _all_close(now: Mapping[int, Rect], ref: Mapping[int, Rect]) -> bool:
    shared = [h for h in ref if h in now]
    return bool(shared) and all(max_edge_shift(now[h], ref[h]) < MIN_MOVE_PX for h in shared)


def classify_snapshot(snap: Snapshot, ctx: ApplyContext | None) -> tuple[GainKind, float]:
    """按用户行为场景给出基础 gain（未叠加重复与离群修正）。

    * 自动排布后 60 s 内手改 ≥1 个窗口：1.0；
    * 排布后立刻还原到排布前：0.3；排完没动：0；
    * 从零手摆：≥2 个窗口被调整才算，0.7。
    """
    if ctx is not None and ctx.applied_at <= snap.first_change_t <= ctx.applied_at + (
        AUTO_ADJUST_WINDOW_S
    ):
        now = _snapshot_rects(snap)
        arranged_moved = any(
            h in ctx.after_rects
            and max_edge_shift(ctx.before_rects[h], ctx.after_rects[h]) >= MIN_MOVE_PX
            for h in ctx.before_rects
        )
        if arranged_moved and _all_close(now, ctx.before_rects):
            return GainKind.UNDO, GAIN_UNDO
        if _all_close(now, ctx.after_rects):
            return GainKind.NONE, 0.0
        return GainKind.AUTO_ADJUST, GAIN_AUTO_ADJUST
    if snap.adjusted_count >= FROM_SCRATCH_MIN_ADJUSTED:
        return GainKind.FROM_SCRATCH, GAIN_FROM_SCRATCH
    return GainKind.NONE, 0.0


def repeat_count(app_hash: str, rects: Sequence[NRect], past: Sequence[Observation]) -> int:
    """历史里同一应用集合、摆法相近的次数。"""
    n = 0
    for p in past:
        if p.app_hash != app_hash or len(p.rects) != len(rects):
            continue
        if all(
            all(abs(a - b) <= REPEAT_TOLERANCE for a, b in zip(r1, r2, strict=True))
            for r1, r2 in zip(p.rects, rects, strict=True)
        ):
            n += 1
    return n


def outlier_factor(margin: float) -> float:
    """用户摆法比当前权重下的最优候选差得越多，越可能是特殊场合，gain 越低（但不为 0）。"""
    if margin <= OUTLIER_FREE_MARGIN:
        return 1.0
    return max(OUTLIER_FLOOR, 1.0 / (1.0 + (margin - OUTLIER_FREE_MARGIN) / OUTLIER_FREE_MARGIN))


def _tier_index(env: SizeEnvelope, width: int) -> int:
    chosen = 0
    for i, tier in enumerate(env.tiers):
        if width >= tier.width:
            chosen = i
    return chosen


def layout_placements(
    windows: Sequence[ArrangeWindowInput], rects: Mapping[int, Rect]
) -> tuple[WindowPlacement, ...]:
    """把 ``hwnd -> 矩形`` 包装成放置结果，以便复用 ``evaluate_candidate``。"""
    return tuple(
        WindowPlacement(
            hwnd=w.hwnd,
            app_id=w.envelope.app_id,
            rect=rects[w.hwnd],
            role=w.role,
            tier_index=_tier_index(w.envelope, rects[w.hwnd].width),
        )
        for w in windows
        if w.hwnd in rects
    )


def _candidate_rects(cand: LayoutCandidate) -> dict[int, Rect]:
    return {p.hwnd: p.rect for p in cand.placements}


def same_layout(rects: Mapping[int, Rect], cand: LayoutCandidate, work: Rect) -> bool:
    other = _candidate_rects(cand)
    shared = [h for h in rects if h in other]
    if len(shared) != len(rects):
        return False
    ious = [
        nrect_iou(normalize_rect(rects[h], work), normalize_rect(other[h], work)) for h in shared
    ]
    return sum(ious) / len(ious) > DUPLICATE_CANDIDATE_IOU


def build_observation(
    snap: Snapshot,
    request: ArrangeRequest,
    *,
    ctx: ApplyContext | None = None,
    past: Sequence[Observation] = (),
    solve_fn: Callable[[ArrangeRequest], ArrangePlan] | None = None,
) -> Observation | None:
    """快照 + 实时请求 → 样本；信息不足（窗口对不上、无候选、gain=0）返回 ``None``。

    ``request`` 必须是快照那一刻从真实桌面构造的（与快照同一工作区）。
    """
    if request.work_area != snap.work_area:
        return None
    kind, base = classify_snapshot(snap, ctx)
    if base <= 0.0:
        return None
    rects = _snapshot_rects(snap)
    windows = tuple(w for w in request.windows if w.hwnd in rects)
    if len(windows) < 2:
        return None
    req = dataclasses.replace(request, windows=windows, max_candidates=TOP_K)
    if kind is GainKind.UNDO:
        assert ctx is not None
        rects = {h: ctx.before_rects.get(h, r) for h, r in rects.items()}
    total, chosen = evaluate_candidate(layout_placements(windows, rects), req)
    if solve_fn is None:
        from wm.arrange.search import solve

        solve_fn = solve
    plan = solve_fn(req)
    others = [c for c in plan.candidates[:TOP_K] if not same_layout(rects, c, req.work_area)]
    if not chosen or not others:
        return None

    by_hwnd = {w.hwnd: w for w in snap.windows}
    ordered = sorted((by_hwnd[w.hwnd].app_id, by_hwnd[w.hwnd].norm_rect) for w in windows)
    app_ids = tuple(a for a, _ in ordered)
    norm = tuple(r for _, r in ordered)
    app_hash = app_set_hash(app_ids)
    gain = base
    if kind is not GainKind.UNDO:
        gain = min(GAIN_CAP, base + REPEAT_STEP * repeat_count(app_hash, norm, past))
    gain *= outlier_factor(total - min(c.total_cost for c in plan.candidates[:TOP_K]))
    return Observation(
        ts=snap.t,
        app_hash=app_hash,
        kind=kind.value,
        gain=gain,
        chosen=chosen,
        skipped=[dict(c.cost_breakdown) for c in others],
        rects=norm,
        app_ids=app_ids,
    )
