"""把问卷结果（survey JSONL）转成 ``learn.Choice``，给隐式学习做冷启动。"""

from __future__ import annotations

from pathlib import Path

from wm.arrange.bench import load_scenarios
from wm.arrange.cost import evaluate_candidate
from wm.arrange.search import solve
from wm.learn import Choice
from wm.observe.samples import TOP_K, same_layout
from wm.survey.analyze import latest_responses, user_candidate
from wm.survey.store import SurveyStore


def survey_choices(path: Path) -> list[Choice]:
    """每条有效作答最多产出两个样本：

    1. 用户自己摆的排布（chosen）对求解器 Top-3（skipped）；
    2. 第二步明确选了某个候选时，该候选（chosen）对其余候选。

    找不到场景、损坏的行都直接跳过，不让一行坏数据毁掉整份导入。
    """
    specs = {s.name: s for s in load_scenarios()}
    out: list[Choice] = []
    for r in latest_responses(SurveyStore(path).read_all()):
        spec = specs.get(r.scenario)
        if spec is None:
            continue
        req = spec.request
        cands = solve(req).candidates[:TOP_K]
        mine = user_candidate(spec, r.user_rects)
        rects = {p.hwnd: p.rect for p in mine.placements}
        _, vec = evaluate_candidate(mine.placements, req)
        others = [c for c in cands if not same_layout(rects, c, req.work_area)]
        if vec and others:
            out.append(Choice(vec, [dict(c.cost_breakdown) for c in others], r.timestamp, 1.0))
        fav = r.favourite
        if fav is not None and not r.none_better and fav < len(cands):
            rest = [dict(c.cost_breakdown) for i, c in enumerate(cands) if i != fav]
            if rest:
                out.append(Choice(dict(cands[fav].cost_breakdown), rest, r.timestamp, 1.0))
    return out
