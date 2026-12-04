"""Windows UI Automation 结构信号读取接口。

用于检查窗口内部是否存在横向滚动条、内容可视比例、文字截断与控件数量，
为尺寸评分模块提供结构化判据。具体实现位于任务 11。
"""

from __future__ import annotations

from dataclasses import dataclass


@dataclass
class UiaSignals:
    """从目标窗口 UI Automation 树提取的结构化可读性信号。

    Attributes:
        has_h_scrollbar: 是否检测到有效横向滚动条（内容在水平方向溢出时通常为 ``True``）。
        h_view_pct: 横向可视区域占总内容的百分比，来源为 ``ScrollPattern.HorizontalViewSize``，
            取值范围 ``0–100``（单位：%）；窗口不支持横向滚动模式时为 ``None``。
        v_view_pct: 纵向可视区域占总内容的百分比，来源为 ``ScrollPattern.VerticalViewSize``，
            取值范围 ``0–100``（单位：%）；窗口不支持纵向滚动模式时为 ``None``。
        truncated_text_count: 检测到疑似被省略号（如 ``"…"`` 或 ``"..."``）截断的文本控件数量，
            单位：个。
        element_count: 本次遍历到的有效 UI 控件总数，用于识别布局折叠或空树兜底，单位：个。
    """

    has_h_scrollbar: bool
    h_view_pct: float | None
    v_view_pct: float | None
    truncated_text_count: int
    element_count: int


def read_signals(hwnd: int, timeout_s: float = 0.5) -> UiaSignals:
    """在限定时间内读取指定窗口的 UI Automation 结构信号。

    受限于部分自绘/大型 Electron 窗口控件树较深，必须严格控制遍历耗时并在超时后
    提前返回已收集结果，避免拖慢探测流程。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。
        timeout_s: 单次读取允许的最大耗时上限，单位：秒，默认 ``0.5``。

    Returns:
        提取得到的 ``UiaSignals`` 实例。
    """
    raise NotImplementedError
