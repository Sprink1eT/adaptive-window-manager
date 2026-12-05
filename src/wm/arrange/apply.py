"""多窗口布局方案应用接口（骨架实现）。

通过 Protocol / 回调与底层 Win32 窗口操作解耦，避免在导入阶段强依赖
Windows API 或 Qt，从而保证在无窗口环境下也能进行单元测试。
完整的批量移动、回读校验、重解与整组撤销由任务 37（``feat/37-apply``）实现。
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Protocol

from wm.types import ArrangePlan, ArrangeRequest, LayoutCandidate, Rect


class WindowBackend(Protocol):
    """应用层与操作系统窗口 API 之间的最小抽象协议。"""

    def get_window_rect(self, hwnd: int) -> Rect:
        """读取窗口当前可见边框矩形（物理像素）。"""
        ...

    def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
        """设置窗口可见边框矩形，返回是否成功。"""
        ...


@dataclass(frozen=True)
class ApplyResult:
    """批量应用候选布局方案后的执行结果。

    Attributes:
        applied_hwnds: 成功移动到目标位置的窗口句柄元组。
        failed_hwnds: 移动失败（例如提权窗口拒绝访问）的窗口句柄元组。
        skipped_hwnds: 未参与移动（如 ``unplaced=True`` 或未变化）的窗口句柄元组。
        rounds: 实际执行的“应用 + 回读校验”轮次（最多 2 轮重解）。
        re_solved: 过程中是否因最小尺寸限制或权限拒绝触发了重解。
        undo_group_id: 整组撤销栈记录标识；未写入撤销栈时为 ``None``。
        errors: 失败窗口句柄到错误说明的映射。
    """

    applied_hwnds: tuple[int, ...] = ()
    failed_hwnds: tuple[int, ...] = ()
    skipped_hwnds: tuple[int, ...] = ()
    rounds: int = 0
    re_solved: bool = False
    undo_group_id: str | None = None
    errors: dict[int, str] = field(default_factory=dict)


def apply_plan(
    candidate: LayoutCandidate,
    request: ArrangeRequest | None = None,
    *,
    backend: WindowBackend | None = None,
    re_solver: Callable[[ArrangeRequest], ArrangePlan] | None = None,
    max_rounds: int = 2,
) -> ApplyResult:
    """将选中的候选布局方案批量应用到真实窗口（空实现骨架）。

    Args:
        candidate: 用户确认的候选布局。
        request: 可选的原始排布请求，用于回读发现最小尺寸冲突或障碍物时重解。
        backend: 可选的底层窗口操作后端；缺省时由任务 37 接入 ``wm.winapi``。
        re_solver: 可选的重解回调；缺省时使用 ``wm.arrange.search.solve``。
        max_rounds: 最大回读重解轮次，默认 ``2``。

    Returns:
        批量应用结果 ``ApplyResult``（骨架阶段返回空结果）。
    """
    _ = candidate, request, backend, re_solver, max_rounds
    return ApplyResult()
