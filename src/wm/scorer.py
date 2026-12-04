"""窗口候选尺寸的纯函数评分接口。

综合 UI Automation 结构信号与截图视觉信号计算“内容刚好装下且面积尽量小”的得分。
本模块保持无副作用纯函数设计，便于完全脱离真实窗口进行单元测试。具体实现位于任务 12。
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from typing import Any

    import numpy as np

    from wm.types import Rect
    from wm.uia import UiaSignals


@dataclass
class ScoreInput:
    """单次候选尺寸评分所需的全部输入信号。

    Attributes:
        rect: 当前被测候选窗口的可见边框矩形，单位：物理像素。
        uia: 当前候选尺寸下采集到的 UIA 结构信号；采集失败或不可用时为 ``None``。
        image: 当前候选尺寸下的窗口 BGR 截图数组（形状 ``(height, width, 3)``，物理像素）；
            截图不可用时为 ``None``。
        prev_image: 上一个候选尺寸的窗口 BGR 截图数组，用于检测网页响应式切换或侧栏收起等
            布局突变；首个候选或未提供时为 ``None``。
    """

    rect: Rect
    uia: UiaSignals | None
    image: np.ndarray[Any, Any] | None
    prev_image: np.ndarray[Any, Any] | None


def score(inp: ScoreInput) -> tuple[float, dict[str, float]]:
    """根据结构信号与视觉信号对单个候选尺寸打分。

    Args:
        inp: 包含候选矩形、UIA 信号及前后截图的 ``ScoreInput`` 对象。

    Returns:
        二元组 ``(total_score, breakdown)``：
        - ``total_score``: 综合得分（无量纲浮点数，越大越优）；当判定内容被裁切或无法装下时
          返回负无穷 ``float("-inf")``。
        - ``breakdown``: 各分项得分明细字典（键为分项名称，值为对应分项分数，单位：分），
          便于调试与日志展示。
    """
    raise NotImplementedError
