"""调查工具纯逻辑测试：吸附、变换、校验、IoU、场景选择、存储往返、分析统计。"""

from __future__ import annotations

import json
import math
from pathlib import Path

import pytest

from wm.arrange.bench import load_scenarios
from wm.arrange.geom import rects_overlap
from wm.survey.analyze import (
    Sample,
    build_report,
    closest_index,
    favourite_is_first_rate,
    latest_responses,
    leave_one_out,
    user_metrics,
)
from wm.survey.logic import (
    ViewTransform,
    apply_resize_delta,
    from_normalized,
    layout_iou_distance,
    nrect_iou,
    snap_edge,
    snap_move,
    snap_resize,
    snap_to_grid,
    to_normalized,
    validate_window,
)
from wm.survey.scenarios import friendly_name, non_overlapping_initial_rects, select_scenarios
from wm.survey.store import SurveyResponse, SurveyStore, load_or_create_participant
from wm.types import ArrangeWeights, Rect

WORK = Rect(0, 0, 1600, 900)


def test_snap_to_grid() -> None:
    assert snap_to_grid(13) == 16
    assert snap_to_grid(11) == 8
    assert snap_to_grid(-3) == 0


def test_snap_edge_prefers_target_then_grid() -> None:
    assert snap_edge(103, [100, 140], 6) == (100, 100)
    value, hit = snap_edge(123, [200], 6)
    assert hit is None and value % 8 == 0


def test_snap_move_to_neighbour_and_margin() -> None:
    other = Rect(100, 100, 400, 300)
    # 左边靠近邻居右边 + gap = 508
    res = snap_move(Rect(512, 100, 300, 300), [other], WORK, margin=8, gap=8, threshold=12)
    assert res.rect.x == 508
    assert 508 in res.guides_x
    # 靠近左上角边距线
    res2 = snap_move(Rect(3, 5, 200, 200), [], WORK, margin=8, gap=8, threshold=12)
    assert (res2.rect.x, res2.rect.y) == (8, 8)


def test_snap_move_clamped_in_work_area() -> None:
    res = snap_move(Rect(1500, 850, 300, 200), [], WORK)
    assert res.rect.x + res.rect.width <= WORK.width
    assert res.rect.y + res.rect.height <= WORK.height


def test_resize_respects_min_and_handle() -> None:
    origin = Rect(100, 100, 400, 300)
    raw = apply_resize_delta(origin, "rb", 50, -20)
    assert raw == Rect(100, 100, 450, 280)
    raw_l = apply_resize_delta(origin, "l", 30, 0)
    assert raw_l == Rect(130, 100, 370, 300)
    tiny = snap_resize(apply_resize_delta(origin, "r", -390, 0), "r", [], WORK)
    assert tiny.rect.width >= 96


def test_view_transform_roundtrip_and_aspect() -> None:
    work = Rect(0, 0, 1920, 1080)
    for w, h in [(800, 450), (333, 600), (2000, 500)]:
        v = ViewTransform.fit(work, w, h)
        x, y = v.to_view(960, 540)
        wx, wy = v.to_work(x, y)
        assert wx == pytest.approx(960) and wy == pytest.approx(540)
        # 等比：整个工作区缩放后仍是 16:9
        x2, y2 = v.to_view(1920, 1080)
        x1, y1 = v.to_view(0, 0)
        assert (x2 - x1) / (y2 - y1) == pytest.approx(16 / 9)
        assert x1 >= 0 and y1 >= 0 and x2 <= w and y2 <= h


def test_validate_window_narrow_and_overlap() -> None:
    others = {1: Rect(0, 0, 500, 500), 2: Rect(400, 0, 500, 500), 3: Rect(1000, 0, 300, 300)}
    names = {1: "A", 2: "B", 3: "C"}
    issues = validate_window(others[1], 600, others, names, self_hwnd=1)
    kinds = sorted(i.kind for i in issues)
    assert kinds == ["narrow", "overlap"]
    assert validate_window(others[3], 200, others, names, self_hwnd=3) == []


def test_normalise_roundtrip() -> None:
    rects = {1: Rect(80, 40, 800, 450)}
    back = from_normalized(to_normalized(rects, WORK), WORK)
    assert back == rects


def test_iou_and_distance() -> None:
    a = (0.0, 0.0, 0.5, 0.5)
    assert nrect_iou(a, a) == pytest.approx(1.0)
    assert nrect_iou(a, (0.5, 0.5, 0.5, 0.5)) == 0.0
    assert nrect_iou(a, (0.25, 0.0, 0.5, 0.5)) == pytest.approx(1 / 3)
    assert layout_iou_distance({1: a}, {1: a}) == pytest.approx(0.0)
    assert layout_iou_distance({1: a}, {2: a}) == 1.0


def test_select_scenarios_deterministic_and_filtered() -> None:
    a = select_scenarios("p1")
    b = select_scenarios("p1")
    c = select_scenarios("another-participant")
    assert [s.name for s in a] == [s.name for s in b]
    assert sorted(s.name for s in a) == sorted(s.name for s in c)
    assert all(2 <= len(s.request.windows) <= 5 for s in a)
    assert len(a) >= 5
    assert [s.name for s in a] != [s.name for s in c] or len(a) < 3


def test_friendly_name() -> None:
    assert friendly_name("msedge.exe:docs") == "Edge 浏览器 · docs"
    assert friendly_name("WeChat.exe") == "微信"
    assert friendly_name("foo.exe") == "foo"


def test_store_roundtrip_and_export(tmp_path: Path) -> None:
    store = SurveyStore(tmp_path / "sub" / "responses.jsonl")
    r = SurveyResponse(
        participant_id="abc",
        scenario="s1",
        user_rects={1: (0.1, 0.2, 0.3, 0.4)},
        identity="程序员",
        seconds=12.345,
        drags=4,
        candidates=[{1: (0.0, 0.0, 0.5, 0.5)}],
        favourite=0,
        ratings=[5, 3, 2],
    )
    store.append(r)
    store.append(SurveyResponse(participant_id="abc", scenario="s2", skipped=True))
    with store.path.open("a", encoding="utf-8") as f:
        f.write("{坏行\n")
    got = store.read_all()
    assert len(got) == 2
    assert got[0].user_rects == r.user_rects
    assert got[0].candidates == r.candidates
    assert got[0].favourite == 0 and got[0].ratings == [5, 3, 2]
    assert got[1].skipped
    out = tmp_path / "export.json"
    assert store.export_json(out) == 2
    assert len(json.loads(out.read_text(encoding="utf-8"))) == 2


def test_participant_id_persisted(tmp_path: Path) -> None:
    a = load_or_create_participant(tmp_path)
    assert a == load_or_create_participant(tmp_path)
    assert len(a) == 32


def _resp(
    pid: str, name: str, fav: int | None, rects: dict[int, tuple[float, float, float, float]]
) -> SurveyResponse:
    return SurveyResponse(
        participant_id=pid, scenario=name, user_rects=rects, favourite=fav, ratings=[4, 3, 2]
    )


def test_latest_and_favourite_rate() -> None:
    rect = {1: (0.0, 0.0, 0.5, 0.5)}
    rows = latest_responses(
        [
            _resp("a", "s", 1, rect),
            _resp("a", "s", 0, rect),  # 重答覆盖
            _resp("b", "s", 2, rect),
            SurveyResponse(participant_id="c", scenario="s", skipped=True),
        ]
    )
    assert len(rows) == 2
    assert favourite_is_first_rate(rows) == (1, 2)


def test_closest_index() -> None:
    assert closest_index([0.5, 0.2, 0.2]) == 1
    assert closest_index([]) is None


def test_user_metrics_and_report_on_real_scenario() -> None:
    spec = next(s for s in load_scenarios() if len(s.request.windows) == 2)
    rects = {
        w.hwnd: to_normalized({w.hwnd: w.current_rect}, spec.request.work_area)[w.hwnd]
        for w in spec.request.windows
    }
    m = user_metrics(spec, rects)
    assert 0.0 <= m["utilisation"] <= 1.0
    assert set(m) == {"utilisation", "primary_share", "alignment", "stability_px"}
    resp = SurveyResponse(
        participant_id="abcdef123",
        scenario=spec.name,
        user_rects=rects,
        candidates=[rects, rects, rects],
        favourite=0,
        ratings=[5, 4, 3],
    )
    report = build_report([resp], {spec.name: spec}, fit=None)
    assert spec.name in report and "最爱是候选 #1：1/1" in report
    assert "0.000" in report
    assert "abcdef123" in report
    assert report.count("| abcdef123 |") == 2


def test_non_overlapping_initial_rects_for_all_survey_scenarios() -> None:
    specs = select_scenarios("tester") + load_scenarios(
        names=["01_golden_tianzi", "10_pinned_window"]
    )
    for spec in specs:
        rects = non_overlapping_initial_rects(spec)
        vals = list(rects.values())
        assert len(vals) == len(spec.request.windows)
        for i, a in enumerate(vals):
            for b in vals[i + 1 :]:
                assert not rects_overlap(a, b), spec.name


def test_leave_one_out_with_fake_fit() -> None:
    specs = [s for s in load_scenarios() if 2 <= len(s.request.windows) <= 5][:3]
    from wm.arrange.search import solve

    samples = []
    for s in specs:
        plan = solve(s.request)
        samples.append(Sample(s.request, plan.candidates, 0))

    def fake_fit(_: object) -> ArrangeWeights:
        return ArrangeWeights()

    d, f = leave_one_out(samples, fake_fit)
    assert d == f  # 拟合权重等于默认权重时两者一致
    assert d == pytest.approx(1.0)  # 默认权重下代价最低的就是候选 #1
    nan_d, _ = leave_one_out(samples[:1], fake_fit)
    assert math.isnan(nan_d)
