"""Learner 的隐式学习接入：冷启动平滑、观察入库、暂停/开关、问卷导入、清除。"""

from __future__ import annotations

import json
import sqlite3
from pathlib import Path

from wm.arrange.bench import load_scenarios
from wm.arrange.geom import normalize_rect
from wm.learn import Choice, Learner, WeightLearner, fit_weights
from wm.observe.store import Observation, app_set_hash
from wm.survey.store import SurveyResponse, SurveyStore
from wm.types import ArrangeWeights, Rect

DEFAULTS = ArrangeWeights().to_dict()


def make_choice(gain: float = 1.0) -> Choice:
    """用户偏好“少关心 adjacency”：被选者 adjacency 代价更高。"""
    return Choice(
        {"adjacency": 0.9, "overlap": 0.0}, [{"adjacency": 0.1, "overlap": 0.0}], 0.0, gain
    )


def make_obs(
    ts: float = 1.0, gain: float = 1.0, apps: tuple[str, ...] = ("a.exe", "b.exe")
) -> Observation:
    c = make_choice()
    return Observation(
        ts,
        app_set_hash(apps),
        "from_scratch",
        gain,
        c.chosen,
        c.skipped,
        ((0, 0, 0.5, 1.0),) * 2,
        apps,
    )


def test_cold_start_blends_towards_fitted_by_n_over_10() -> None:
    wl = WeightLearner()
    for _ in range(3):
        wl.add_choice(make_choice())
    fitted = fit_weights(wl._history).to_dict()
    assert wl.cold_start_alpha == 0.3
    for name, base in DEFAULTS.items():
        expect = 0.7 * base + 0.3 * fitted[name]
        assert abs(wl.weights.to_dict()[name] - expect) < 1e-9
    assert wl.weights.adjacency < DEFAULTS["adjacency"]  # 方向仍然对


def test_cold_start_alpha_reaches_one_at_ten_samples() -> None:
    wl = WeightLearner()
    for _ in range(10):
        wl.add_choice(make_choice())
    assert wl.cold_start_alpha == 1.0
    assert wl.weights == fit_weights(wl._history)


def test_blended_weights_survive_reload(tmp_path: Path) -> None:
    lr = Learner(tmp_path / "l.db")
    for i in range(4):
        assert lr.record_observation(make_obs(ts=float(i)))
    w = lr.get_weights()
    lr.close()
    lr2 = Learner(tmp_path / "l.db")
    assert lr2.get_weights() == w
    assert lr2.weights_learner.cold_start_alpha == 0.4


def test_observation_stored_numbers_only(tmp_path: Path) -> None:
    path = tmp_path / "l.db"
    lr = Learner(path)
    assert lr.record_observation(make_obs(apps=("secret_app.exe", "b.exe")))
    lr.close()
    conn = sqlite3.connect(path)
    row = conn.execute(
        "SELECT ts, app_hash, kind, gain, chosen, skipped, rects FROM observations"
    ).fetchone()
    assert row[1] == app_set_hash(("secret_app.exe", "b.exe"))
    dump = json.dumps(row)
    assert "secret_app" not in dump
    assert conn.execute("SELECT COUNT(*) FROM choices").fetchone()[0] == 1
    conn.close()


def test_observe_enabled_switch_and_pause() -> None:
    lr = Learner(":memory:", clock=lambda: 100.0)
    assert lr.observe_enabled is True  # 默认开
    lr.observe_enabled = False
    assert not lr.record_observation(make_obs())
    lr.observe_enabled = True
    lr.pause(60.0)
    assert not lr.observing(100.0 + 59)
    assert not lr.record_observation(make_obs(), now=130.0)
    assert lr.observing(100.0 + 60)
    assert lr.record_observation(make_obs(), now=161.0)
    lr.pause(0)
    assert lr.observing(100.0)
    lr.enabled = False
    assert not lr.record_observation(make_obs())
    assert lr.observations.count() == 1


def test_recent_summary_numbers_and_app_ids() -> None:
    lr = Learner(":memory:")
    for i in range(3):
        lr.record_observation(make_obs(ts=float(i), gain=0.5 + i * 0.1))
    summary = lr.recent_summary(limit=2)
    assert summary["observations"] == 3 and summary["samples"] == 3
    assert summary["alpha"] == 0.3
    assert [r["ts"] for r in summary["recent"]] == [2.0, 1.0]
    assert summary["recent"][0]["app_ids"] == ["a.exe", "b.exe"]
    assert set(summary["weight_ratio"]) == set(DEFAULTS)
    assert summary["weight_ratio"]["adjacency"] < 1.0
    json.dumps(summary)  # 可序列化：只有数字/字符串


def test_clear_all_also_clears_observations(tmp_path: Path) -> None:
    lr = Learner(tmp_path / "l.db")
    lr.record_observation(make_obs())
    assert lr.observations.count() == 1
    lr.clear_all()
    assert lr.observations.count() == 0
    assert lr.recent_summary()["recent"] == []
    assert lr.get_weights() == ArrangeWeights()


def test_recent_observations_filter_by_app_hash() -> None:
    lr = Learner(":memory:")
    lr.record_observation(make_obs(apps=("a.exe", "b.exe")))
    lr.record_observation(make_obs(apps=("c.exe", "d.exe")))
    got = lr.recent_observations(app_hash=app_set_hash(("a.exe", "b.exe")))
    assert len(got) == 1 and got[0].rects == ((0, 0, 0.5, 1.0),) * 2


def test_import_survey_jsonl(tmp_path: Path) -> None:
    specs = load_scenarios()
    spec = next(s for s in specs if s.name.startswith("04_"))
    work = spec.request.work_area
    store = SurveyStore(tmp_path / "survey.jsonl")
    third = work.width // 3
    from wm.types import Rect

    rects = {
        w.hwnd: normalize_rect(Rect(i * third, 40, third - 20, work.height - 80), work)
        for i, w in enumerate(spec.request.windows)
    }
    store.append(SurveyResponse("p1", spec.name, user_rects=rects, favourite=1, timestamp=5.0))
    store.append(SurveyResponse("p1", "no_such_scene", user_rects=rects))
    store.append(SurveyResponse("p2", spec.name, skipped=True))
    (tmp_path / "survey.jsonl").open("a", encoding="utf-8").write("{坏行\n")
    lr = Learner(":memory:")
    n = lr.import_survey_jsonl(tmp_path / "survey.jsonl")
    assert n == 2  # 用户排布样本 + 第二步最爱样本
    assert lr.weights_learner.history_size == 2
    assert lr.weights_learner.cold_start_alpha == 0.2
    assert lr.import_survey_jsonl(tmp_path / "missing.jsonl") == 0


def _counts(path: Path) -> tuple[int, int, int]:
    conn = sqlite3.connect(path)
    try:
        return tuple(  # type: ignore[return-value]
            conn.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0]
            for t in ("observations", "choices", "weights")
        )
    finally:
        conn.close()


def test_observation_weights_failure_leaves_no_rows(tmp_path: Path) -> None:
    import pytest

    path = tmp_path / "l.db"
    lr = Learner(path)
    lr._conn.execute(  # noqa: SLF001
        "CREATE TRIGGER no_w BEFORE INSERT ON weights BEGIN SELECT RAISE(ABORT, 'no'); END"
    )
    with pytest.raises(sqlite3.Error):
        lr.record_observation(make_obs(ts=1.0))
    assert lr.weights_learner.history_size == 0
    # 之后别的写入的 commit 不能把失败那次的观察顺带提交
    lr.record_scene(["a"], Rect(0, 0, 100, 100), 96, {"a": Rect(0, 0, 50, 50)}, now=2.0)
    lr.close()
    assert _counts(path) == (0, 0, 0)


def test_observation_delete_denied_rolls_back(tmp_path: Path) -> None:
    import pytest

    path = tmp_path / "l.db"
    lr = Learner(path)

    def deny_delete(action: int, *_args: object) -> int:
        return sqlite3.SQLITE_DENY if action == sqlite3.SQLITE_DELETE else sqlite3.SQLITE_OK

    lr._conn.set_authorizer(deny_delete)  # noqa: SLF001
    with pytest.raises(sqlite3.Error):
        lr.record_observation(make_obs(ts=1.0))
    lr._conn.set_authorizer(None)  # noqa: SLF001
    assert not lr._conn.in_transaction  # noqa: SLF001
    lr.record_scene(["a"], Rect(0, 0, 100, 100), 96, {"a": Rect(0, 0, 50, 50)}, now=2.0)
    lr.close()
    assert _counts(path) == (0, 0, 0)
