"""学习效果报告：留出集一致率、在线占比与周趋势、问卷固定基准、命令行入口。"""

from __future__ import annotations

from pathlib import Path

import pytest

from wm.learn import Choice, Learner
from wm.observe import report
from wm.observe.report import ObsRow, agreement, build_report, split_by_time, weekly_trend
from wm.observe.store import Observation, app_set_hash
from wm.types import ArrangeWeights

WEEK = 7 * 86400.0
T0 = 1_700_000_000.0  # 2023-11-14，周二


def row(
    i: int, kind: str = "from_scratch", gain: float = 1.0, *, ts: float | None = None
) -> ObsRow:
    """用户偏好 adjacency 高、aspect 低：默认权重会选落选者，学习后应改选用户摆法。"""
    return ObsRow(
        T0 + i if ts is None else ts,
        kind,
        gain,
        {"adjacency": 0.4, "aspect": 0.0},
        [{"adjacency": 0.0, "aspect": 0.3}],
    )


def test_agreement_is_strict_and_skips_invalid() -> None:
    win = Choice({"adjacency": 0.0}, [{"adjacency": 0.5}])
    tie = Choice({"adjacency": 0.5}, [{"adjacency": 0.5}])
    empty = Choice({"adjacency": 0.0}, [])
    zero = Choice({"adjacency": 0.0}, [{"adjacency": 0.5}], gain=0.0)
    assert agreement([win, tie, empty, zero], ArrangeWeights()) == (1, 2)


def test_split_by_time_puts_newest_in_holdout() -> None:
    rows = [row(i) for i in (5, 1, 3, 2, 4, 6, 7, 8, 9, 10)]
    train, test = split_by_time(rows, 0.3)
    assert len(test) == 3 and len(train) == 7
    assert max(r.ts for r in train) < min(r.ts for r in test)


def test_learned_weights_beat_default_on_holdout() -> None:
    rows = [row(i) for i in range(30)]
    text = build_report(rows)
    assert "默认权重一致率：0/9（0.0%）" in text
    assert "学习权重一致率：9/9（100.0%）" in text
    assert "提升：+100.0 个百分点" in text


def test_small_sample_declines_to_conclude() -> None:
    text = build_report([row(0), row(1)])
    assert "样本不足" in text
    assert "一致率" not in text.split("## 2.")[0].split("样本不足")[1]


def test_online_metrics_and_weekly_trend() -> None:
    rows = [
        row(0, "auto_adjust"),
        row(1, "auto_adjust"),
        row(2, "undo"),
        row(3, "from_scratch"),
        row(0, "auto_adjust", ts=T0 + WEEK),
        row(1, "from_scratch", ts=T0 + WEEK),
    ]
    trend = weekly_trend(rows)
    assert [(n, a, u) for _, n, a, u in trend] == [(4, 0.5, 0.25), (2, 0.5, 0.0)]
    assert trend[0][0] < trend[1][0]
    text = build_report(rows)
    assert "auto_adjust 占比（自动排布后被手动微调）：50.0%（3/6）" in text
    assert "undo 占比（自动排布后被撤销）：16.7%（1/6）" in text


def test_empty_db_reports_gracefully(tmp_path: Path) -> None:
    assert report.load_observations(tmp_path / "missing.db") == []
    text = build_report([])
    assert "暂无观察样本" in text and "样本不足" in text


def test_survey_baseline_section() -> None:
    survey = [Choice({"adjacency": 0.4, "aspect": 0.0}, [{"adjacency": 0.0, "aspect": 0.3}])] * 4
    text = build_report([row(i) for i in range(30)], survey=survey)
    assert "学习前（默认权重）一致率：0/4（0.0%）" in text
    assert "学习后一致率：4/4（100.0%）" in text
    assert "问卷固定基准" not in build_report([row(i) for i in range(30)])


def _fill_db(path: Path) -> None:
    learner = Learner(path, clock=lambda: T0)
    for i in range(12):
        r = row(i, "auto_adjust" if i % 3 == 0 else "from_scratch")
        apps = ("a.exe", "b.exe")
        learner.record_observation(
            Observation(
                r.ts, app_set_hash(apps), r.kind, r.gain, r.chosen, r.skipped, ((0, 0, 1, 1),) * 2
            ),
            now=r.ts,
        )
    learner.close()


def test_load_observations_roundtrip_and_cli(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    db = tmp_path / "learn.db"
    _fill_db(db)
    rows = report.load_observations(db)
    assert len(rows) == 12 and rows[0].kind == "auto_adjust"
    assert report.main(["--db", str(db)]) == 0
    out = capsys.readouterr().out
    assert "# 偏好学习效果报告" in out and "学习权重一致率" in out

    target = tmp_path / "r.md"
    assert report.main(["--db", str(db), "--output", str(target)]) == 0
    assert "在线指标" in target.read_text(encoding="utf-8")


def test_cli_with_survey_file(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    from wm.arrange.bench import load_scenarios
    from wm.arrange.geom import normalize_rect
    from wm.survey.store import SurveyResponse, SurveyStore
    from wm.types import Rect

    db = tmp_path / "learn.db"
    _fill_db(db)
    spec = next(s for s in load_scenarios() if s.name.startswith("04_"))
    work = spec.request.work_area
    third = work.width // 3
    rects = {
        w.hwnd: normalize_rect(Rect(i * third, 40, third - 20, work.height - 80), work)
        for i, w in enumerate(spec.request.windows)
    }
    survey = tmp_path / "survey.jsonl"
    SurveyStore(survey).append(SurveyResponse("p1", spec.name, user_rects=rects, favourite=1))
    assert report.main(["--db", str(db), "--survey", str(survey)]) == 0
    assert "问卷固定基准" in capsys.readouterr().out


def test_cli_rejects_bad_holdout(tmp_path: Path) -> None:
    with pytest.raises(SystemExit):
        report.main(["--db", str(tmp_path / "x.db"), "--holdout", "1.5"])
