"""能力 B 共享类型、wm.arrange 包接口与空操作管线单元测试。"""

from __future__ import annotations

import ast
import importlib
from dataclasses import FrozenInstanceError
from pathlib import Path

import pytest

from wm.arrange import (
    ApplyResult,
    ArrangePipeline,
    ScenarioMetrics,
    apply_plan,
    evaluate_candidate,
    evaluate_plan,
    solve,
)
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWeights,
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
    WindowPlacement,
    WindowRole,
    WindowTraits,
)

ARRANGE_MODULES = [
    "wm.arrange",
    "wm.arrange.geom",
    "wm.arrange.cost",
    "wm.arrange.search",
    "wm.arrange.stack_cycle",
    "wm.arrange.metrics",
    "wm.arrange.apply",
    "wm.arrange.pipeline",
]

FORBIDDEN_IMPORTS = {
    "ctypes",
    "PySide6",
    "win32api",
    "win32con",
    "win32gui",
    "win32process",
    "pywintypes",
    "wm.winapi",
}


def _sample_window(
    hwnd: int = 101,
    process_name: str = "Code.exe",
    rect: Rect | None = None,
) -> WindowInfo:
    """构造测试用窗口快照。"""
    work_area = Rect(0, 0, 2560, 1392)
    monitor = MonitorInfo(handle=1, work_area=work_area, dpi=120, resolution=(2560, 1440))
    return WindowInfo(
        hwnd=hwnd,
        process_name=process_name,
        class_name="Chrome_WidgetWin_1",
        title="workspace",
        rect=rect or Rect(100, 100, 1280, 800),
        monitor=monitor,
        min_size=(400, 300),
    )


@pytest.mark.parametrize("module_name", ARRANGE_MODULES)
def test_all_arrange_modules_importable(module_name: str) -> None:
    """验证 wm.arrange 所有子模块均可正常导入。"""
    mod = importlib.import_module(module_name)
    assert mod is not None


def test_arrange_core_has_no_windows_or_qt_imports() -> None:
    """静态检查 wm.arrange 核心模块严禁导入 Windows API 或 PySide6。"""
    arrange_dir = Path(__file__).resolve().parents[1] / "src" / "wm" / "arrange"
    py_files = sorted(arrange_dir.glob("*.py"))
    assert py_files, "未找到 wm/arrange/*.py 源码文件"

    for py_file in py_files:
        if py_file.name == "apply.py":
            continue
        tree = ast.parse(py_file.read_text(encoding="utf-8"), filename=str(py_file))
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    root = alias.name.split(".")[0]
                    assert alias.name not in FORBIDDEN_IMPORTS, (
                        f"{py_file.name} 禁止导入 {alias.name}"
                    )
                    assert root not in FORBIDDEN_IMPORTS, f"{py_file.name} 禁止导入 {root}"
            elif isinstance(node, ast.ImportFrom) and node.module is not None:
                root = node.module.split(".")[0]
                assert node.module not in FORBIDDEN_IMPORTS, (
                    f"{py_file.name} 禁止从 {node.module} 导入"
                )
                assert root not in FORBIDDEN_IMPORTS, f"{py_file.name} 禁止从 {root} 导入"


def test_enums_values() -> None:
    """验证能力 B 全部枚举成员与预期字符串值一致。"""
    assert {r.value for r in WindowRole} == {
        "primary",
        "companion",
        "reference",
        "ambient",
        "excluded",
    }
    assert {s.value for s in ContentShape} == {
        "text_stream",
        "document",
        "multipane",
        "media",
        "fixed",
        "unknown",
    }
    assert {m.value for m in InteractionMode} == {"typing", "reading", "glancing"}
    assert {p.value for p in PrivacyLevel} == {"normal", "local_only"}
    assert {h.value for h in HeightRule} == {"aspect", "free", "bound", "fixed"}
    assert {e.value for e in EnvelopeSource} == {"measured", "preset", "estimated"}
    assert {s.value for s in SlackStrategy} == {"compact_center", "fill"}
    assert {m.value for m in LayoutMode} == {"auto", "tiled", "stacked"}


def test_arrange_weights_defaults_and_serialization() -> None:
    """验证 ArrangeWeights 默认值与 §9.3 一致且支持序列化往返。"""
    w = ArrangeWeights()
    expected = {
        "shortfall": 5.0,
        "growth": 1.0,
        "role_order": 3.0,
        "aspect": 1.0,
        "eccentricity": 0.8,
        "adjacency": 1.0,
        "free_space": 1.0,
        "edge_dock": 0.5,
        "alignment": 0.5,
        "stability": 2.0,
        "preference": 2.0,
        "overlap": 2.5,
    }
    assert w.to_dict() == expected
    assert ArrangeWeights.from_dict(w.to_dict()) == w

    # 缺失字段回退默认值，提供字段覆盖
    partial = ArrangeWeights.from_dict({"shortfall": 7.5, "stability": 3.0})
    assert partial.shortfall == 7.5
    assert partial.stability == 3.0
    assert partial.eccentricity == 0.8


def test_dataclasses_construction_and_immutability() -> None:
    """验证新增核心数据类可正常构造、访问便捷属性且保持不可变。"""
    win = _sample_window()
    traits = WindowTraits(
        role_hint=WindowRole.PRIMARY,
        shape=ContentShape.MULTIPANE,
        interaction=InteractionMode.TYPING,
        privacy=PrivacyLevel.NORMAL,
        confidence=0.95,
        source="rule",
        pane_count=3,
    )
    tier = SizeTier(width=1280, min_height=720, max_height=1376, label="三栏", quality=1.0)
    env = SizeEnvelope(
        app_id="code.exe",
        tiers=(tier,),
        height_rule=HeightRule.ASPECT,
        source=EnvelopeSource.MEASURED,
        saturation_width=2000,
        aspect_ratio=1.6,
        dpi=120,
    )
    inp = ArrangeWindowInput(
        window=win,
        traits=traits,
        envelope=env,
        role=WindowRole.PRIMARY,
        weight=1.0,
        current_rect=win.rect,
    )
    assert inp.hwnd == win.hwnd
    assert inp.app_id == "code.exe"

    req = ArrangeRequest(work_area=win.monitor.work_area, windows=(inp,))
    assert req.margin == 8
    assert req.gap == 8
    assert req.slack_strategy is SlackStrategy.COMPACT_CENTER
    assert req.max_candidates == 3

    placement = WindowPlacement(
        hwnd=win.hwnd,
        app_id="code.exe",
        rect=win.rect,
        role=WindowRole.PRIMARY,
        tier_index=0,
    )
    candidate = LayoutCandidate(
        placements=(placement,),
        total_cost=1.25,
        cost_breakdown={"shortfall": 0.0},
        relaxation_level=0,
        structure_signature="leaf(primary)",
        explanation="单窗口居中",
    )
    plan = ArrangePlan(candidates=(candidate,), request_summary="1 window")
    assert len(plan.candidates) == 1

    with pytest.raises(FrozenInstanceError):
        traits.pane_count = 2  # type: ignore[misc]
    with pytest.raises(FrozenInstanceError):
        tier.width = 1600  # type: ignore[misc]
    with pytest.raises(FrozenInstanceError):
        env.dpi = 96  # type: ignore[misc]
    with pytest.raises(FrozenInstanceError):
        placement.tier_index = 1  # type: ignore[misc]


def test_stub_interfaces_callable() -> None:
    """验证骨架接口函数均可直接调用并返回约定类型。"""
    win = _sample_window()
    req = ArrangeRequest(work_area=win.monitor.work_area, windows=())

    total, breakdown = evaluate_candidate((), req)
    assert total == 0.0
    assert breakdown == {}

    plan = solve(req)
    assert isinstance(plan, ArrangePlan)
    assert plan.candidates == ()

    metrics = evaluate_plan(req, plan, solve_ms=12.5)
    assert isinstance(metrics, ScenarioMetrics)
    assert metrics.solve_ms == 12.5

    dummy_candidate = LayoutCandidate(
        placements=(),
        total_cost=0.0,
        cost_breakdown={},
        relaxation_level=0,
        structure_signature="empty",
        explanation="",
    )
    res = apply_plan(dummy_candidate, req)
    assert isinstance(res, ApplyResult)
    assert res.applied_hwnds == ()


def test_pipeline_noop_end_to_end() -> None:
    """验证 ArrangePipeline 在无任何可选插槽时可端到端跑通。"""
    pipeline = ArrangePipeline()
    work_area = Rect(0, 0, 2560, 1392)
    windows = [
        _sample_window(hwnd=1, process_name="Antigravity.exe", rect=Rect(0, 0, 1400, 900)),
        _sample_window(hwnd=2, process_name="msedge.exe", rect=Rect(1400, 0, 1100, 900)),
    ]

    req = pipeline.build_request(windows, work_area)
    assert len(req.windows) == 2
    assert req.windows[0].envelope.source is EnvelopeSource.ESTIMATED
    assert req.windows[0].traits.source == "fallback"

    plan, apply_result = pipeline.run(windows, work_area, auto_apply=True)
    assert isinstance(plan, ArrangePlan)
    assert len(plan.candidates) >= 1
    assert isinstance(apply_result, ApplyResult)

    # 显式注入空 solver 时，auto_apply 不会崩溃且 apply_result 为 None
    empty_pipeline = ArrangePipeline(solver=lambda _req: ArrangePlan(candidates=()))
    empty_plan, empty_apply_result = empty_pipeline.run(windows, work_area, auto_apply=True)
    assert empty_plan.candidates == ()
    assert empty_apply_result is None


def test_pipeline_with_custom_slots_and_excluded_window() -> None:
    """验证 ArrangePipeline 接入自定义插槽及 EXCLUDED 窗口转障碍物逻辑。"""

    class FakeClassifier:
        def classify(self, window: WindowInfo) -> WindowTraits:
            role = WindowRole.EXCLUDED if window.hwnd == 2 else WindowRole.PRIMARY
            return WindowTraits(
                role_hint=role,
                shape=ContentShape.MULTIPANE,
                interaction=InteractionMode.TYPING,
                privacy=PrivacyLevel.NORMAL,
                confidence=1.0,
                source="rule",
            )

    class FakeEnvelopeProvider:
        def get_envelope(self, window: WindowInfo, traits: WindowTraits) -> SizeEnvelope:
            _ = traits
            return SizeEnvelope(
                app_id=window.process_name.lower(),
                tiers=(SizeTier(width=1280, min_height=720, max_height=1376),),
                height_rule=HeightRule.ASPECT,
                source=EnvelopeSource.PRESET,
            )

    def fake_solver(req: ArrangeRequest) -> ArrangePlan:
        placements = tuple(
            WindowPlacement(
                hwnd=item.hwnd,
                app_id=item.app_id,
                rect=item.current_rect,
                role=item.role,
                tier_index=0,
            )
            for item in req.windows
        )
        cand = LayoutCandidate(
            placements=placements,
            total_cost=0.1,
            cost_breakdown={"shortfall": 0.0},
            relaxation_level=0,
            structure_signature="leaf(primary)",
            explanation="ok",
        )
        return ArrangePlan(candidates=(cand,), request_summary="custom")

    def fake_applier(cand: LayoutCandidate, req: ArrangeRequest | None) -> ApplyResult:
        _ = req
        return ApplyResult(
            applied_hwnds=tuple(p.hwnd for p in cand.placements),
            rounds=1,
        )

    pipeline = ArrangePipeline(
        classifier=FakeClassifier(),
        envelope_provider=FakeEnvelopeProvider(),
        solver=fake_solver,
        applier=fake_applier,
    )
    work_area = Rect(0, 0, 2560, 1392)
    excluded_rect = Rect(2000, 1000, 400, 300)
    windows = [
        _sample_window(hwnd=1, process_name="Antigravity.exe", rect=Rect(0, 0, 1400, 900)),
        _sample_window(hwnd=2, process_name="Taskmgr.exe", rect=excluded_rect),
    ]

    req = pipeline.build_request(windows, work_area)
    assert len(req.windows) == 1
    assert req.windows[0].hwnd == 1
    assert req.obstacles == (excluded_rect,)

    plan, apply_res = pipeline.run(windows, work_area, auto_apply=True)
    assert len(plan.candidates) == 1
    assert apply_res is not None
    assert apply_res.applied_hwnds == (1,)
    assert apply_res.rounds == 1
