"""能力 B：多窗口自动排布核心包。

本包核心子模块（``geom``、``cost``、``search``、``metrics``、``pipeline``）
严格不依赖 Windows API 或 PySide6，可在跨平台环境下进行确定性回归测试。
"""

from __future__ import annotations

from wm.arrange.apply import ApplyResult, WindowBackend, apply_plan
from wm.arrange.cost import evaluate_candidate
from wm.arrange.geom import (
    center_distance,
    clamp,
    denormalize_rect,
    free_space_continuity,
    inset_rect,
    intersection_area,
    largest_free_rect,
    normalize_rect,
    rect_center,
    rect_contains,
    rects_overlap,
    round8,
    shared_edge_alignment_rate,
)
from wm.arrange.metrics import ScenarioMetrics, evaluate_plan
from wm.arrange.pipeline import (
    ArrangePipeline,
    ClassifierSlot,
    EnvelopeProviderSlot,
    LearnerSlot,
)
from wm.arrange.search import solve

__all__ = [
    "ApplyResult",
    "ArrangePipeline",
    "ClassifierSlot",
    "EnvelopeProviderSlot",
    "LearnerSlot",
    "ScenarioMetrics",
    "WindowBackend",
    "apply_plan",
    "center_distance",
    "clamp",
    "denormalize_rect",
    "evaluate_candidate",
    "evaluate_plan",
    "free_space_continuity",
    "inset_rect",
    "intersection_area",
    "largest_free_rect",
    "normalize_rect",
    "rect_center",
    "rect_contains",
    "rects_overlap",
    "round8",
    "shared_edge_alignment_rate",
    "solve",
]
