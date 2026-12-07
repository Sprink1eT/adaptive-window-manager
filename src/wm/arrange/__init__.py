"""能力 B：多窗口自动排布核心包。

本包核心子模块（``geom``、``cost``、``search``、``metrics``、``pipeline``）
严格不依赖 Windows API 或 PySide6，可在跨平台环境下进行确定性回归测试。
"""

from __future__ import annotations

from typing import TYPE_CHECKING, Any

from wm.arrange.apply import (
    ApplyResult,
    WindowBackend,
    apply_plan,
    get_shared_stack_cycler,
)
from wm.arrange.cost import evaluate_candidate, is_simultaneous_view_task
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
from wm.arrange.stack_cycle import (
    StackCycler,
    StackCycleTarget,
    clamp_rect_to_work_area,
    find_overlapping_stack_group,
)

if TYPE_CHECKING:
    from wm.arrange.search import (
        optimal_window_size,
        select_default_layout_mode,
        solve,
        stack_offset_px,
    )

_SEARCH_EXPORTS = frozenset(
    {
        "optimal_window_size",
        "select_default_layout_mode",
        "solve",
        "stack_offset_px",
    }
)


def __getattr__(name: str) -> Any:
    """延迟导出求解器符号，避免仅导入子模块（如 runner/apply）时预热整套 search。"""
    if name in _SEARCH_EXPORTS:
        from wm.arrange import search as _search

        value = getattr(_search, name)
        globals()[name] = value
        return value
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


__all__ = [
    "ApplyResult",
    "ArrangePipeline",
    "ClassifierSlot",
    "EnvelopeProviderSlot",
    "LearnerSlot",
    "ScenarioMetrics",
    "StackCycleTarget",
    "StackCycler",
    "WindowBackend",
    "apply_plan",
    "center_distance",
    "clamp",
    "clamp_rect_to_work_area",
    "denormalize_rect",
    "evaluate_candidate",
    "evaluate_plan",
    "find_overlapping_stack_group",
    "free_space_continuity",
    "get_shared_stack_cycler",
    "inset_rect",
    "intersection_area",
    "is_simultaneous_view_task",
    "largest_free_rect",
    "normalize_rect",
    "optimal_window_size",
    "rect_center",
    "rect_contains",
    "rects_overlap",
    "round8",
    "select_default_layout_mode",
    "shared_edge_alignment_rate",
    "solve",
    "stack_offset_px",
]
