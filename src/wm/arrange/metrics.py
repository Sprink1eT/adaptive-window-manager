"""多窗口排布量化评估指标接口（骨架实现）。

本模块严格保持纯 Python，不依赖任何 Windows 或 Qt 模块。
完整指标计算（M1–M10）与场景语料评测由任务 36（``feat/36-bench``）实现。
"""

from __future__ import annotations

from dataclasses import dataclass

from wm.types import ArrangePlan, ArrangeRequest


@dataclass(frozen=True)
class ScenarioMetrics:
    """单个排布场景的量化评估指标（对应方案 §12 M1–M10）。

    Attributes:
        hard_violations: M1 硬约束违例数（低于最小档、非法重叠或超出工作区）。
        preferred_tier_rate: M2 按权重加权的偏好档满足率（0.0–1.0）。
        space_utilization: M3 窗口总面积占工作区面积比例（0.0–1.0）。
        free_space_continuity: M4 空白连续度（最大空闲矩形面积 / 总空闲面积）。
        primary_area_share: M5 主角面积占所有非背景窗口总面积的比例。
        aspect_deviation: M6 所有窗口对数长宽比偏差的均值。
        edge_alignment_rate: M7 相邻窗口共边对齐率（误差 ≤ 4 px）。
        stability_shift_px: M8 相比参考布局的平均中心位移（物理像素）。
        solve_ms: M10 求解器单次耗时（毫秒）。
    """

    hard_violations: int = 0
    preferred_tier_rate: float = 0.0
    space_utilization: float = 0.0
    free_space_continuity: float = 1.0
    primary_area_share: float = 0.0
    aspect_deviation: float = 0.0
    edge_alignment_rate: float = 1.0
    stability_shift_px: float = 0.0
    solve_ms: float = 0.0


def evaluate_plan(
    request: ArrangeRequest,
    plan: ArrangePlan,
    *,
    solve_ms: float = 0.0,
) -> ScenarioMetrics:
    """评估排布方案在给定请求下的各项量化指标（空实现骨架）。

    Args:
        request: 原始排布请求。
        plan: 求解器返回的排布方案。
        solve_ms: 本次求解耗时（毫秒）。

    Returns:
        场景指标对象 ``ScenarioMetrics``。
    """
    _ = request, plan
    return ScenarioMetrics(solve_ms=solve_ms)
