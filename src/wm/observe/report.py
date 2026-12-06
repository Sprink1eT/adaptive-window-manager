"""学习效果报告：``python -m wm.observe.report [--db learn.db] [--survey survey.jsonl]``。

回答两个问题，输出 Markdown：

1. 离线：把 ``observations`` 按时间切成训练 / 留出两段，用训练段拟合权重，
   在留出段上比较“默认权重”与“学习权重”的一致率。
2. 在线：自动排布后被微调（auto_adjust）和被撤销（undo）的占比，以及按周的趋势。

“一致率”的定义：每条样本里有“用户摆法”（chosen）和求解器的几个候选（skipped），
按给定权重给它们算加权代价；用户摆法代价**严格低于**所有候选，才算该权重下求解器
“首选最接近用户摆法”（用户摆法本身成了首选）。平局算不一致，避免默认权重靠平局占便宜。
这与 ``wm.survey.analyze`` 的留一法同一口径，只是这里的样本直接是库里存好的数值向量，
不需要重新求解。

加 ``--survey`` 时，再用问卷样本做一个固定基准：问卷不随日常使用变化，
所以“默认权重 vs 学习权重”在同一把尺子上的前后对比能看出学习是否真的有用。
报告只含数字、种类和时间，不含窗口标题、截图。
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from collections import defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path

from wm.learn import Choice, WeightLearner, default_db_path
from wm.types import ArrangeWeights

DEFAULT_HOLDOUT = 0.3  # 最新的 30% 作为留出集
MIN_HOLDOUT = 3  # 留出样本太少时不下结论
MIN_TRAIN = 3


@dataclass(frozen=True)
class ObsRow:
    """库里的一条观察：时间、类别、强度和两组分项代价向量。"""

    ts: float
    kind: str
    gain: float
    chosen: dict[str, float]
    skipped: list[dict[str, float]]

    def as_choice(self) -> Choice:
        return Choice(self.chosen, self.skipped, self.ts, self.gain)


def load_observations(db_path: Path) -> list[ObsRow]:
    """只读打开学习库，按时间升序读出 ``observations``；库不存在或没有该表返回空列表。"""
    if not db_path.exists():
        return []
    conn = sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)
    try:
        rows = conn.execute(
            "SELECT ts, kind, gain, chosen, skipped FROM observations ORDER BY ts, id"
        ).fetchall()
    except sqlite3.OperationalError:
        return []
    finally:
        conn.close()
    return [
        ObsRow(float(t), str(k), float(g), json.loads(c), json.loads(s)) for t, k, g, c, s in rows
    ]


def split_by_time(
    rows: Sequence[ObsRow], holdout: float = DEFAULT_HOLDOUT
) -> tuple[list[ObsRow], list[ObsRow]]:
    """按时间先后切分：旧的训练、新的留出。用时间而不是随机切，避免“用未来预测过去”。"""
    ordered = sorted(rows, key=lambda r: r.ts)
    cut = len(ordered) - max(1, round(len(ordered) * holdout)) if ordered else 0
    return ordered[:cut], ordered[cut:]


def _cost(vec: Mapping[str, float], weights: Mapping[str, float]) -> float:
    return sum(w * vec.get(name, 0.0) for name, w in weights.items())


def prefers_user(choice: Choice, weights: ArrangeWeights) -> bool:
    """在 ``weights`` 下用户摆法的代价是否严格低于每一个求解器候选。"""
    w = weights.to_dict()
    mine = _cost(choice.chosen, w)
    return all(mine < _cost(s, w) for s in choice.skipped)


def agreement(choices: Sequence[Choice], weights: ArrangeWeights) -> tuple[int, int]:
    """``(一致条数, 有效总条数)``；没有落选候选或强度为 0 的样本不计。"""
    valid = [c for c in choices if c.skipped and c.gain > 0.0]
    return sum(prefers_user(c, weights) for c in valid), len(valid)


def learn_weights(choices: Sequence[Choice]) -> ArrangeWeights:
    """与线上同一条路径（含冷启动平滑）：把样本喂给内存里的 ``WeightLearner``。"""
    learner = WeightLearner()
    return learner.add_choices(list(choices))


def iso_week(ts: float) -> str:
    year, week, _ = datetime.fromtimestamp(ts, UTC).isocalendar()
    return f"{year}-W{week:02d}"


def weekly_trend(rows: Sequence[ObsRow]) -> list[tuple[str, int, float, float]]:
    """按 ISO 周统计 ``(周, 样本数, auto_adjust 占比, undo 占比)``，周升序。"""
    buckets: dict[str, list[str]] = defaultdict(list)
    for r in rows:
        buckets[iso_week(r.ts)].append(r.kind)
    out = []
    for week in sorted(buckets):
        kinds = buckets[week]
        n = len(kinds)
        out.append((week, n, kinds.count("auto_adjust") / n, kinds.count("undo") / n))
    return out


def _pct(x: float) -> str:
    return f"{x * 100:.1f}%"


def _rate_line(label: str, hits: int, total: int) -> str:
    return (
        f"- {label}：{hits}/{total}（{_pct(hits / total)}）" if total else f"- {label}：无有效样本"
    )


def _offline_section(rows: Sequence[ObsRow], holdout: float) -> list[str]:
    lines = ["## 1. 留出集一致率（默认权重 vs 学习权重）", ""]
    train, test = split_by_time(rows, holdout)
    if len(train) < MIN_TRAIN or len(test) < MIN_HOLDOUT:
        lines.append(
            f"样本不足（训练 {len(train)}、留出 {len(test)}），"
            f"至少需要训练 {MIN_TRAIN}、留出 {MIN_HOLDOUT} 条。"
        )
        return lines
    learned = learn_weights([r.as_choice() for r in train])
    held = [r.as_choice() for r in test]
    d_hit, d_n = agreement(held, ArrangeWeights())
    l_hit, l_n = agreement(held, learned)
    lines.append(f"- 训练 {len(train)} 条（较早），留出 {len(test)} 条（较新），有效 {l_n} 条")
    lines.append(_rate_line("默认权重一致率", d_hit, d_n))
    lines.append(_rate_line("学习权重一致率", l_hit, l_n))
    if d_n:
        lines.append(f"- 提升：{(l_hit - d_hit) / d_n * 100:+.1f} 个百分点")
    lines.append(
        f"- 训练段学到的权重：`{ {k: round(v, 3) for k, v in learned.to_dict().items()} }`"
    )
    return lines


def _online_section(rows: Sequence[ObsRow]) -> list[str]:
    lines = ["## 2. 在线指标", ""]
    if not rows:
        return [*lines, "暂无观察样本。"]
    n = len(rows)
    auto = sum(r.kind == "auto_adjust" for r in rows)
    undo = sum(r.kind == "undo" for r in rows)
    lines.append(f"- 样本总数：{n}")
    lines.append(f"- auto_adjust 占比（自动排布后被手动微调）：{_pct(auto / n)}（{auto}/{n}）")
    lines.append(f"- undo 占比（自动排布后被撤销）：{_pct(undo / n)}（{undo}/{n}）")
    lines += ["", "| 周 | 样本数 | auto_adjust | undo |", "| --- | --- | --- | --- |"]
    for week, count, a, u in weekly_trend(rows):
        lines.append(f"| {week} | {count} | {_pct(a)} | {_pct(u)} |")
    lines.append("")
    lines.append("两项占比越低、且随周下降，说明自动排布越来越合用户心意。")
    return lines


def _survey_section(rows: Sequence[ObsRow], survey: Sequence[Choice]) -> list[str]:
    lines = ["## 3. 问卷固定基准", ""]
    if not survey:
        return [*lines, "问卷里没有可用样本。"]
    learned = learn_weights([r.as_choice() for r in rows])
    d_hit, d_n = agreement(survey, ArrangeWeights())
    l_hit, l_n = agreement(survey, learned)
    lines.append(f"- 问卷样本 {len(survey)} 条；学习权重来自全部 {len(rows)} 条日常观察")
    lines.append(_rate_line("学习前（默认权重）一致率", d_hit, d_n))
    lines.append(_rate_line("学习后一致率", l_hit, l_n))
    return lines


def build_report(
    rows: Sequence[ObsRow],
    *,
    holdout: float = DEFAULT_HOLDOUT,
    survey: Sequence[Choice] | None = None,
) -> str:
    """生成 Markdown 报告；``survey`` 给了才输出固定基准一节。"""
    lines = ["# 偏好学习效果报告", "", f"- 观察样本：{len(rows)} 条", ""]
    lines += _offline_section(rows, holdout) + [""]
    lines += _online_section(rows)
    if survey is not None:
        lines += [""] + _survey_section(rows, survey)
    return "\n".join(lines) + "\n"


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="python -m wm.observe.report")
    parser.add_argument("--db", type=Path, default=None, help="学习库路径，默认 learn.db")
    parser.add_argument(
        "--survey", type=Path, default=None, help="问卷 survey.jsonl，做固定基准对比"
    )
    parser.add_argument("--holdout", type=float, default=DEFAULT_HOLDOUT, help="留出比例，默认 0.3")
    parser.add_argument("--output", type=Path, default=None, help="写到文件；缺省打印到标准输出")
    args = parser.parse_args(argv)
    if not 0.0 < args.holdout < 1.0:
        parser.error("--holdout 必须在 0 到 1 之间")
    db = args.db if args.db is not None else default_db_path()
    survey = None
    if args.survey is not None:
        from wm.observe.importer import survey_choices

        survey = survey_choices(args.survey)
    report = build_report(load_observations(db), holdout=args.holdout, survey=survey)
    if args.output is not None:
        args.output.write_text(report, encoding="utf-8")
        sys.stdout.write(f"报告已写入 {args.output}\n")
    else:
        sys.stdout.write(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
