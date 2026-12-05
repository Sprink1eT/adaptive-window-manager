"""多窗口布局代价函数接口（骨架实现）。

本模块严格保持纯 Python，不依赖任何 Windows 或 Qt 模块。
完整 11 项归一化代价计算由任务 35（``feat/35-search``）实现。
"""

from __future__ import annotations

from collections.abc import Sequence

from wm.types import ArrangeRequest, WindowPlacement


def evaluate_candidate(
    placements: Sequence[WindowPlacement],
    request: ArrangeRequest,
) -> tuple[float, dict[str, float]]:
    """计算单个候选布局的总代价及各分项代价明细。

    Args:
        placements: 候选布局中所有窗口的放置结果。
        request: 对应的完整排布请求（含权重、角色、关联度、工作区等）。

    Returns:
        二元组 ``(total_cost, cost_breakdown)``：
        - ``total_cost``：加权总代价，越小越优。
        - ``cost_breakdown``：各分项未加权或加权明细，键名与 ``ArrangeWeights`` 一致。
    """
    _ = placements, request
    return 0.0, {}
