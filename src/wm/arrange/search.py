"""多窗口布局切分树求解器接口（骨架实现）。

本模块严格保持纯 Python，不依赖任何 Windows 或 Qt 模块。
完整的切分树枚举、形状曲线合并、倒水分配与松弛阶梯由任务 35（``feat/35-search``）实现。
"""

from __future__ import annotations

from wm.types import ArrangePlan, ArrangeRequest


def solve(request: ArrangeRequest) -> ArrangePlan:
    """根据排布请求求解多样化候选布局方案。

    Args:
        request: 包含工作区、待排布窗口、包络、障碍物与权重的纯数据请求。

    Returns:
        按总代价升序排列的 ``ArrangePlan``（骨架阶段返回空候选列表）。
    """
    return ArrangePlan(
        candidates=(),
        request_summary=f"windows={len(request.windows)}, obstacles={len(request.obstacles)}",
    )
