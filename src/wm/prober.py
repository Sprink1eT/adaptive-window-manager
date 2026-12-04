"""自动尺寸探测引擎接口。

在工作线程中对目标窗口执行候选尺寸搜索（粗扫 + 二分细化）、等待重绘、
汇总评分并支持随时取消及异常还原。具体实现位于任务 13。
"""

from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import threading

    from wm.types import Profile, WindowInfo


class Prober:
    """单窗口最优尺寸自动探测器。

    探测过程中必须在工作线程执行以避免阻塞 Qt UI，且无论被用户取消还是中途报错，
    都应通过撤销安全网将窗口还原至探测前的状态。
    """

    def probe(self, win: WindowInfo, cancel: threading.Event) -> Profile | None:
        """对指定窗口执行自动尺寸搜索并返回最优配置。

        Args:
            win: 探测开始前捕获的目标窗口快照（含初始可见边框与显示器信息，单位：物理像素）。
            cancel: 跨线程取消信号；当外部触发（如用户按下 Esc）置位时，应尽快中止探测并还原窗口。

        Returns:
            找到最优尺寸时返回对应的 ``Profile``（来源为 ``ProfileSource.AUTO``，含物理像素宽高、
            评分与 Unix 秒级时间戳）；若被取消或无法得出有效结果则返回 ``None``。
        """
        raise NotImplementedError
