"""分析调查结果，输出 Markdown 报告：``python -m wm.survey.analyze [--responses path]``。

报告内容：
1. 每个场景：用户排布与求解器各候选的 IoU 距离，以及离谁最近；
2. 用户排布自身的指标（利用率、主角占比、对齐率、稳定性）；
3. 第二步“最爱”恰好是候选 #1 的比例；
4. 若 ``wm.learn`` 可用且有 ``fit_weights``，用第二步选择拟合权重，
   并比较默认权重与拟合权重的留一法一致率（模块缺失就跳过，不报错）。
"""

from __future__ import annotations

import argparse
import importlib
import sys
from collections.abc import Callable, Sequence
from dataclasses import dataclass, replace
from pathlib import Path

from wm.arrange.bench import ScenarioSpec, load_scenarios
from wm.arrange.cost import evaluate_candidate
from wm.arrange.geom import denormalize_rect
from wm.arrange.metrics import (
    ScenarioMetrics,
    edge_alignment_rate,
    primary_area_share,
    space_utilization,
)
from wm.arrange.search import solve
from wm.survey.logic import NRect, layout_iou_distance
from wm.survey.store import SurveyResponse, SurveyStore, default_survey_dir
from wm.types import (
    ArrangeRequest,
    ArrangeWeights,
    LayoutCandidate,
    SizeEnvelope,
    WindowPlacement,
)


def latest_responses(responses: Sequence[SurveyResponse]) -> list[SurveyResponse]:
    """同一参与者同一场景只保留最后一次作答，并去掉“跳过”的记录。"""
    last: dict[tuple[str, str], SurveyResponse] = {}
    for r in responses:
        last[(r.participant_id, r.scenario)] = r
    return [r for r in last.values() if not r.skipped and r.user_rects]


def _tier_index(env: SizeEnvelope, width: int) -> int:
    chosen = 0
    for i, tier in enumerate(env.tiers):
        if width >= tier.width:
            chosen = i
    return chosen


def user_candidate(spec: ScenarioSpec, rects: dict[int, NRect]) -> LayoutCandidate:
    """把用户排布包装成 ``LayoutCandidate``，以便复用 ``wm.arrange.metrics``。"""
    req = spec.request
    by_hwnd = {w.hwnd: w for w in req.windows}
    placements = []
    for hwnd, nr in sorted(rects.items()):
        win = by_hwnd.get(hwnd)
        if win is None:
            continue
        rect = denormalize_rect(nr, req.work_area)
        placements.append(
            WindowPlacement(
                hwnd=hwnd,
                app_id=win.envelope.app_id,
                rect=rect,
                role=win.role,
                tier_index=_tier_index(win.envelope, rect.width),
            )
        )
    return LayoutCandidate(
        placements=tuple(placements),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="user",
        explanation="用户排布",
    )


def user_metrics(spec: ScenarioSpec, rects: dict[int, NRect]) -> dict[str, float]:
    """用户排布的指标：利用率、主角占比、对齐率、稳定性（相对窗口原位置的位移）。"""
    req = spec.request
    cand = user_candidate(spec, rects)
    shift = 0.0
    if req.previous_rects:
        full = _full_metrics(req, cand)
        shift = full.stability_shift_px
    return {
        "utilisation": space_utilization(req, cand),
        "primary_share": primary_area_share(req, cand),
        "alignment": edge_alignment_rate(req, cand),
        "stability_px": shift,
    }


def _full_metrics(req: ArrangeRequest, cand: LayoutCandidate) -> ScenarioMetrics:
    from wm.arrange.metrics import evaluate_candidate_metrics

    return evaluate_candidate_metrics(req, cand)


def candidate_distances(response: SurveyResponse) -> list[float]:
    """用户排布到每个已存候选的 IoU 距离。"""
    return [layout_iou_distance(response.user_rects, c) for c in response.candidates]


def closest_index(distances: Sequence[float]) -> int | None:
    """距离最小的候选下标（并列取靠前者）；没有候选返回 None。"""
    if not distances:
        return None
    return min(range(len(distances)), key=lambda i: (distances[i], i))


def favourite_is_first_rate(responses: Sequence[SurveyResponse]) -> tuple[int, int]:
    """返回 ``(最爱 = 候选 #1 的次数, 做出了选择的总次数)``；“都不如我的”不计入。"""
    chosen = [r for r in responses if r.favourite is not None and not r.none_better]
    return sum(1 for r in chosen if r.favourite == 0), len(chosen)


# ---- 权重拟合与留一法 ---------------------------------------------------

# 对外统一成“（被选中的候选，未被选中的候选们）”的样本；
# ``load_fit_weights`` 负责转成 ``wm.learn.Choice``。
FitFn = Callable[[Sequence[tuple[LayoutCandidate, Sequence[LayoutCandidate]]]], ArrangeWeights]


def load_fit_weights() -> FitFn | None:
    """延迟导入 ``wm.learn.fit_weights`` 并适配成（被选候选，落选候选们）的签名。"""
    try:
        mod = importlib.import_module("wm.learn")
    except ImportError:
        return None
    fn = getattr(mod, "fit_weights", None)
    choice_cls = getattr(mod, "Choice", None)
    if not callable(fn) or choice_cls is None:
        return None

    def adapted(
        samples: Sequence[tuple[LayoutCandidate, Sequence[LayoutCandidate]]],
    ) -> ArrangeWeights:
        choices = [
            choice_cls(
                chosen=dict(win.cost_breakdown),
                skipped=[dict(c.cost_breakdown) for c in lost],
                timestamp=float(i),
            )
            for i, (win, lost) in enumerate(samples)
        ]
        result: ArrangeWeights = fn(choices)
        return result

    return adapted


@dataclass(frozen=True)
class Sample:
    """一次第二步选择：请求、求解器候选和被选下标。"""

    request: ArrangeRequest
    candidates: tuple[LayoutCandidate, ...]
    chosen: int


def pick_by_weights(sample: Sample, weights: ArrangeWeights) -> int:
    """按给定权重重新给候选算总代价，返回代价最低的下标。"""
    req = replace(sample.request, weights=weights)
    costs = [evaluate_candidate(c.placements, req)[0] for c in sample.candidates]
    return min(range(len(costs)), key=lambda i: (costs[i], i))


def leave_one_out(
    samples: Sequence[Sample],
    fit: FitFn,
    default: ArrangeWeights | None = None,
) -> tuple[float, float]:
    """留一法：每次用其余样本拟合权重，预测被留出的一次选择。

    Returns:
        ``(默认权重一致率, 拟合权重一致率)``；样本少于 2 个时返回 ``(nan, nan)``。
    """
    if len(samples) < 2:
        return float("nan"), float("nan")
    base = default or ArrangeWeights()
    hit_default = 0
    hit_fitted = 0
    for i, held in enumerate(samples):
        train = [
            (s.candidates[s.chosen], [c for j, c in enumerate(s.candidates) if j != s.chosen])
            for j, s in enumerate(samples)
            if j != i
        ]
        fitted = fit(train)
        hit_default += pick_by_weights(held, base) == held.chosen
        hit_fitted += pick_by_weights(held, fitted) == held.chosen
    n = len(samples)
    return hit_default / n, hit_fitted / n


def build_samples(
    responses: Sequence[SurveyResponse],
    specs: dict[str, ScenarioSpec],
) -> list[Sample]:
    """为有明确最爱的作答重新求解（求解器确定性），得到可重算代价的候选。"""
    out: list[Sample] = []
    for r in responses:
        spec = specs.get(r.scenario)
        if spec is None or r.favourite is None or r.none_better:
            continue
        plan = solve(spec.request)
        if r.favourite < len(plan.candidates):
            out.append(Sample(spec.request, plan.candidates, r.favourite))
    return out


# ---- 报告 ---------------------------------------------------------------


def _pct(x: float) -> str:
    return f"{x * 100:.1f}%"


def build_report(
    responses: Sequence[SurveyResponse],
    specs: dict[str, ScenarioSpec],
    fit: FitFn | None = None,
) -> str:
    """生成 Markdown 报告。``fit`` 为 None 时自动尝试 ``wm.learn``。"""
    rows = latest_responses(responses)
    lines = ["# 排布偏好调查报告", ""]
    people = {r.participant_id for r in rows}
    lines.append(f"- 有效作答：{len(rows)} 条，参与者：{len(people)} 人")
    ids = sorted({r.identity for r in rows if r.identity})
    if ids:
        lines.append(f"- 身份标签：{'、'.join(ids)}")
    lines += ["", "## 1. 用户排布与求解器候选的距离（1 − 平均 IoU，越小越接近）", ""]
    lines.append("| 场景 | 参与者 | 候选#1 | 候选#2 | 候选#3 | 最接近 |")
    lines.append("| --- | --- | --- | --- | --- | --- |")
    closest_first = 0
    closest_total = 0
    for r in rows:
        d = candidate_distances(r)
        c = closest_index(d)
        cells = [f"{x:.3f}" for x in d] + ["-"] * (3 - len(d))
        near = f"#{c + 1}" if c is not None else "-"
        if c is not None:
            closest_total += 1
            closest_first += c == 0
        lines.append(
            f"| {r.scenario} | {r.participant_id[:6]} | {' | '.join(cells[:3])} | {near} |"
        )
    if closest_total:
        lines.append("")
        lines.append(f"用户排布最接近候选 #1 的比例：{_pct(closest_first / closest_total)}")

    lines += ["", "## 2. 用户排布自身指标", ""]
    lines.append("| 场景 | 参与者 | 利用率 | 主角占比 | 对齐率 | 稳定性(px) | 耗时(s) | 拖动次数 |")
    lines.append("| --- | --- | --- | --- | --- | --- | --- | --- |")
    for r in rows:
        spec = specs.get(r.scenario)
        if spec is None:
            continue
        m = user_metrics(spec, r.user_rects)
        lines.append(
            f"| {r.scenario} | {r.participant_id[:6]} | {_pct(m['utilisation'])} | "
            f"{_pct(m['primary_share'])} | {_pct(m['alignment'])} | "
            f"{m['stability_px']:.0f} | {r.seconds:.0f} | {r.drags} |"
        )

    lines += ["", "## 3. 第二步选择", ""]
    hit, total = favourite_is_first_rate(rows)
    none_better = sum(1 for r in rows if r.none_better)
    if total:
        lines.append(f"- 最爱是候选 #1：{hit}/{total}（{_pct(hit / total)}）")
    else:
        lines.append("- 暂无第二步选择数据")
    lines.append(f"- 选“都不如我的”：{none_better} 次")
    rated = [r for r in rows if r.ratings]
    for k in range(3):
        vals = [r.ratings[k] for r in rated if len(r.ratings) > k]
        if vals:
            lines.append(f"- 候选 #{k + 1} 平均评分：{sum(vals) / len(vals):.2f}（n={len(vals)}）")

    lines += ["", "## 4. 权重拟合与留一法", ""]
    fit_fn = fit if fit is not None else load_fit_weights()
    if fit_fn is None:
        lines.append("`wm.learn.fit_weights` 不可用，跳过。")
    else:
        samples = build_samples(rows, specs)
        d_rate, f_rate = leave_one_out(samples, fit_fn)
        if len(samples) < 2:
            lines.append(f"有效样本 {len(samples)} 个，不足 2 个，无法做留一法。")
        else:
            lines.append(f"- 样本数：{len(samples)}")
            lines.append(f"- 默认权重一致率：{_pct(d_rate)}")
            lines.append(f"- 拟合权重一致率：{_pct(f_rate)}")
            weights = fit_fn(
                [
                    (
                        s.candidates[s.chosen],
                        [c for j, c in enumerate(s.candidates) if j != s.chosen],
                    )
                    for s in samples
                ]
            )
            lines.append(f"- 全量拟合权重：`{weights.to_dict()}`")
    return "\n".join(lines) + "\n"


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="python -m wm.survey.analyze")
    parser.add_argument("--responses", type=Path, default=default_survey_dir() / "responses.jsonl")
    parser.add_argument("--output", type=Path, default=None, help="报告路径，默认与数据同目录")
    args = parser.parse_args(argv)
    responses = SurveyStore(args.responses).read_all()
    specs = {s.name: s for s in load_scenarios()}
    report = build_report(responses, specs)
    out = args.output or args.responses.with_name("report.md")
    out.write_text(report, encoding="utf-8")
    sys.stdout.write(f"报告已写入 {out}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
