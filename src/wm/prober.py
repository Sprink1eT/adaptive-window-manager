"""自动尺寸探测引擎（任务 13）。

在目标窗口上真实地试几组候选尺寸，每一步“改尺寸 → 等重绘 → 截图 + 读 UIA → 打分”，
最后选出得分最高的尺寸，生成来源为 AUTO 的 ``Profile``。

代码分成两层，方便学习和测试：

1. **搜索策略（纯逻辑）**：``WidthSearch``、``HeightSearch``、``place_rect`` 等，
   只做数学，不碰真实窗口，单元测试可以在任何系统上跑。它们使用“问 / 答”（ask / tell）
   接口：搜索器告诉你下一个要试的尺寸，你把打分结果告诉它，它再决定下一步。
2. **执行层**：``Prober`` 通过一个可替换的 ``ProbeBackend``（真实实现基于
   ``wm.winapi`` / ``wm.capture`` / ``wm.uia``）操作窗口，并负责步数 / 时长上限、
   取消检查和“出任何问题都还原窗口”的撤销安全网。

``Prober.probe`` 会阻塞若干秒，必须在工作线程调用（AGENTS.md 规则 5）。
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import TYPE_CHECKING, Any, Protocol

from wm.types import Anchor, Profile, ProfileSource, Rect, WindowInfo

if TYPE_CHECKING:
    import numpy as np

    from wm.scorer import ScoreInput, ScoreWeights
    from wm.uia import UiaSignals
    from wm.winapi import UndoStack

logger = logging.getLogger(__name__)

NEG_INF = float("-inf")

# 进度回调：(当前第几步，从 1 开始, 步数上限, 本步候选矩形)。在工作线程里被调用。
ProgressCallback = Callable[[int, int, Rect], None]

# 重绘较慢的应用（Electron / Chromium / Qt 大窗口），改尺寸后多等一会儿再截图。
_DEFAULT_SLOW_PROCESSES = frozenset(
    {
        "antigravity.exe",
        "claude.exe",
        "code.exe",
        "msedge.exe",
        "chrome.exe",
        "weixin.exe",
        "wechat.exe",
    }
)


# 打分函数：默认是 wm.scorer.score，单元测试可替换
ScoreFn = Callable[["ScoreInput"], tuple[float, dict[str, float]]]


# ---------------------------------------------------------------------------
# 配置
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class ProbeConfig:
    """探测参数。默认值对应计划书：粗扫 10%、细化到 16 px、高度上限 90%、24 步、5 秒。

    Attributes:
        coarse_step: 粗扫时每一步缩放的比例（0.20 表示每次缩 20%）。计划书写的是 10%，
            但实测每步要 0.4–1 秒（等重绘 + 读 UIA），10% 粗扫在 5 秒内走不完；
            20% 粗扫再二分，总步数更少，而二分仍能细化到 ``tolerance_px``。
        tolerance_px: 二分 / 细化停止的间隔阈值，单位：物理像素。
        height_max_frac: 高度上限占工作区高度的比例。
        max_steps: 总共最多试多少个候选尺寸（含起始尺寸）。
        max_duration_s: 总时长上限，单位：秒；超限后取当前最优。
        min_width_px: 宽度下限（按 96 DPI 写，运行时乘以 dpi/96 换算成物理像素）。
        min_height_px: 高度下限（同上按 96 DPI 写）。
        stable_max_ms: 改尺寸后等待重绘稳定的最长时间，单位：毫秒。
        slow_stable_max_ms: “慢应用”的等待上限，单位：毫秒。
        slow_processes: 被视为重绘较慢的进程名（小写）。
        uia_timeout_s: 每一步读取 UIA 信号的超时，单位：秒。比默认 0.5 s 短，
            因为 24 步 × 0.5 s 就超出 5 s 的总预算了。
        min_step_s: 一步的最低预计耗时。开始新一步前会按“已完成步骤的平均耗时”（不低于
            这个值）估算，剩余时间不够就不再开始，避免最后一步把总时长拖过上限。
        slow_min_wait_ms: “慢应用”改尺寸后至少等多久才允许判定画面稳定（给网页 / Electron
            重新排版留时间），单位：毫秒。
        uia_reread_delay_s: 需要“再读一次 UIA”时先等多久，单位：秒。无障碍树刚被唤醒
            或刚重排时立刻重读，大概率还是旧结果；等这一下的时间计入这一步的耗时。
        blank_margin_px: 无溢出信号的应用按“有内容的列宽”算宽度下限时额外留的余量
            （96 DPI 下的像素，按 DPI 放大），避免内容紧贴窗口边缘。
        width_budget_frac: 宽度阶段最多占用的步数 / 时长比例。每步实际要 0.3–0.8 s
            （等重绘 + 读 UIA），宽度粗扫 + 二分很容易把 5 秒用光，导致高度阶段一步都
            跑不了；给宽度设个上限，保证高度也能被优化。
    """

    coarse_step: float = 0.20
    tolerance_px: int = 16
    height_max_frac: float = 0.90
    max_steps: int = 24
    max_duration_s: float = 5.0
    min_width_px: int = 480
    min_height_px: int = 360
    stable_max_ms: int = 400
    slow_stable_max_ms: int = 700
    slow_processes: frozenset[str] = _DEFAULT_SLOW_PROCESSES
    uia_timeout_s: float = 0.3
    min_step_s: float = 0.25
    slow_min_wait_ms: int = 120
    uia_reread_delay_s: float = 0.12
    blank_margin_px: int = 24
    width_budget_frac: float = 0.6

    def __post_init__(self) -> None:
        if not 0.0 < self.coarse_step < 1.0:
            raise ValueError(f"coarse_step 必须在 (0, 1) 之间，收到 {self.coarse_step}")
        if self.tolerance_px < 1:
            raise ValueError(f"tolerance_px 必须 >= 1，收到 {self.tolerance_px}")
        if not 0.0 < self.height_max_frac <= 1.0:
            raise ValueError(f"height_max_frac 必须在 (0, 1] 之间，收到 {self.height_max_frac}")
        if self.max_steps < 1:
            raise ValueError(f"max_steps 必须 >= 1，收到 {self.max_steps}")
        if self.max_duration_s <= 0:
            raise ValueError(f"max_duration_s 必须 > 0，收到 {self.max_duration_s}")
        if not 0.0 < self.width_budget_frac <= 1.0:
            raise ValueError(f"width_budget_frac 必须在 (0, 1] 之间，收到 {self.width_budget_frac}")


# ---------------------------------------------------------------------------
# 纯函数：边界与摆放
# ---------------------------------------------------------------------------


def _clamp(value: int, lower: int, upper: int) -> int:
    return max(lower, min(value, upper))


def size_bounds(win: WindowInfo, config: ProbeConfig) -> tuple[int, int, int, int]:
    """计算本次探测允许的宽高范围 ``(min_w, max_w, min_h, max_h)``（物理像素）。

    - 下限取“配置下限按 DPI 换算”与“应用声明的最小尺寸”中较大的那个；
    - 宽度上限是工作区宽度，高度上限是工作区高度 × ``height_max_frac``；
    - 若工作区无效（0 尺寸），退回用窗口当前尺寸当上限，保证区间不为空。
    """
    scale = max(win.monitor.dpi, 1) / 96.0
    min_w = round(config.min_width_px * scale)
    min_h = round(config.min_height_px * scale)
    if win.min_size is not None:
        min_w = max(min_w, win.min_size[0])
        min_h = max(min_h, win.min_size[1])

    work = win.monitor.work_area
    max_w = work.width if work.width > 0 else win.rect.width
    max_h = round(work.height * config.height_max_frac) if work.height > 0 else win.rect.height

    # 下限比上限还大（小屏 + 高 DPI 或应用最小尺寸很大）时，以上限为准，区间退化成一个点
    min_w = min(min_w, max_w)
    min_h = min(min_h, max_h)
    return min_w, max_w, min_h, max_h


def place_rect(origin: Rect, width: int, height: int, work_area: Rect) -> Rect:
    """保持窗口左上角不动地换成新尺寸，再整体平移回工作区内。

    为什么要平移：窗口靠近屏幕右 / 下边时直接放大会伸出屏幕，部分内容看不到，
    打分就不准了；而且 Phase 1 手测发现部分在屏幕外的窗口第一次缩放会读回错误尺寸。
    """
    x, y = origin.x, origin.y
    if work_area.width > 0 and work_area.height > 0:
        width = min(width, work_area.width)
        height = min(height, work_area.height)
        x = _clamp(x, work_area.x, work_area.x + work_area.width - width)
        y = _clamp(y, work_area.y, work_area.y + work_area.height - height)
    return Rect(x=x, y=y, width=width, height=height)


def area_reduction_pct(original: Rect, new: Rect) -> float:
    """新尺寸比原尺寸小了百分之多少（负数表示变大），供结果提示使用。"""
    old_area = original.width * original.height
    if old_area <= 0:
        return 0.0
    return (1.0 - (new.width * new.height) / old_area) * 100.0


# ---------------------------------------------------------------------------
# 纯逻辑：宽度搜索（找“最窄但仍可行”的宽度）
# ---------------------------------------------------------------------------


class WidthSearch:
    """宽度搜索：从起始宽度每次缩 ``step`` 粗扫，遇到不可行后在边界上二分。

    “可行”= 打分不是 -inf（没有横向滚动条、没有布局突变、终端够 120 列……）。

    如果起始宽度本身就不可行（例如窗口本来就有横向滚动条），改为每次放大 ``step``
    往上找，找到第一个可行宽度后同样二分。

    用法::

        search = WidthSearch(start=1600, lower=600, upper=2560)
        while (w := search.next_width()) is not None:
            actual_w, ok = try_width(w)
            search.tell(actual_w, ok)
        best = search.result  # 最窄的可行宽度，或 None

    ``tell`` 传的是**读回的实际宽度**：应用可能拒绝缩到请求的宽度（到了它的最小宽度），
    这时搜索器能发现“已经缩不动了”并提前结束，不浪费步数。
    """

    def __init__(
        self, start: int, lower: int, upper: int, *, step: float = 0.10, tolerance: int = 16
    ) -> None:
        if lower > upper:
            raise ValueError(f"宽度下限 {lower} 大于上限 {upper}")
        self._lower = lower
        self._upper = upper
        self._step = step
        self._tol = max(1, tolerance)
        self._start = _clamp(start, lower, upper)
        self._phase = "baseline"
        # 已知可行的最窄宽度 / 已知不可行的最宽宽度（位于可行宽度之下或作为上扫起点）
        self._feasible: int | None = None
        self._infeasible: int | None = None
        self._pending: int | None = None
        self.history: list[tuple[int, bool]] = []

    @property
    def done(self) -> bool:
        return self._phase == "done"

    @property
    def result(self) -> int | None:
        """最窄的已知可行宽度；一个可行宽度都没找到时为 ``None``。"""
        return self._feasible

    def next_width(self) -> int | None:
        """返回下一个要试的宽度；搜索结束返回 ``None``。"""
        if self._pending is not None:
            return self._pending
        nxt = self._propose()
        if nxt is None:
            self._phase = "done"
        self._pending = nxt
        return nxt

    def _propose(self) -> int | None:
        if self._phase == "baseline":
            return self._start
        if self._phase == "shrink":
            assert self._feasible is not None
            if self._feasible <= self._lower:
                return None
            nxt = max(self._lower, round(self._feasible * (1.0 - self._step)))
            return nxt if nxt < self._feasible else None
        if self._phase == "grow":
            assert self._infeasible is not None
            if self._infeasible >= self._upper:
                return None
            nxt = min(self._upper, round(self._infeasible * (1.0 + self._step)))
            return nxt if nxt > self._infeasible else None
        if self._phase == "refine":
            assert self._feasible is not None and self._infeasible is not None
            if self._feasible - self._infeasible < self._tol:
                return None
            return (self._feasible + self._infeasible) // 2
        return None

    def tell(self, width: int, feasible: bool) -> None:
        """告诉搜索器：实际宽度 ``width`` 是否可行。"""
        self._pending = None
        self.history.append((width, feasible))
        if self._phase == "baseline":
            if feasible:
                self._feasible = width
                self._phase = "shrink"
            else:
                self._infeasible = width
                self._phase = "grow"
            return

        if self._phase == "shrink":
            assert self._feasible is not None
            if feasible:
                if width >= self._feasible:
                    # 请求缩小但实际没变窄：应用最小宽度到了，再缩也没用
                    self._phase = "done"
                else:
                    self._feasible = width
            else:
                self._infeasible = width
                self._phase = "refine" if width < self._feasible else "done"
            return

        if self._phase == "grow":
            assert self._infeasible is not None
            if feasible:
                self._feasible = width
                self._phase = "refine" if width > self._infeasible else "done"
            elif width <= self._infeasible:
                self._phase = "done"  # 请求放大但实际没变宽，放弃
            else:
                self._infeasible = width
            return

        if self._phase == "refine":
            assert self._feasible is not None and self._infeasible is not None
            if feasible and width < self._feasible:
                self._feasible = width
            elif not feasible and self._infeasible < width < self._feasible:
                self._infeasible = width
            else:
                # 读回宽度落在区间外（应用自己“吸附”到某些宽度），二分无法继续收窄
                self._phase = "done"


# ---------------------------------------------------------------------------
# 纯逻辑：高度搜索（找分数最高的高度）
# ---------------------------------------------------------------------------


class HeightSearch:
    """高度搜索：宽度固定后，找分数最高的高度。

    和宽度不同，高度允许出现纵向滚动，所以没有“可行边界”可二分，而是求最大值：

    1. **向上粗扫**：从起始高度每次放大 ``step``，分数变好就继续，变差或到上限就停；
    2. **向下粗扫**：只有向上一步都没变好时才做（分数大致随高度单调，往上更好就
       说明往下更差，省下步数）；
    3. **局部细化**：在当前最优点与左右相邻已测点之间取中点，直到间隔 < ``tolerance``。

    ``tell`` 传入读回的实际高度和分数（-inf 也可以，表示该高度不可行）。
    """

    def __init__(
        self,
        start: int,
        lower: int,
        upper: int,
        *,
        step: float = 0.10,
        tolerance: int = 16,
        start_score: float | None = None,
    ) -> None:
        if lower > upper:
            raise ValueError(f"高度下限 {lower} 大于上限 {upper}")
        self._lower = lower
        self._upper = upper
        self._step = step
        self._tol = max(1, tolerance)
        self._start = _clamp(start, lower, upper)
        self.scores: dict[int, float] = {}
        # 请求过的高度：应用可能把高度“吸附”到固定间隔（终端按行、Qt 最小尺寸），
        # 读回的实际高度和请求不同；记住请求过的值，避免反复请求同一个中点死循环
        self._tried: set[int] = set()
        self._phase = "baseline"
        self._cursor = self._start
        self._up_improved = False
        self._pending: int | None = None
        if start_score is not None:
            # 起始高度已在宽度阶段测过，直接复用，省一步
            self.scores[self._start] = start_score
            self._tried.add(self._start)
            self._phase = "up"

    @property
    def done(self) -> bool:
        return self._phase == "done"

    @property
    def best(self) -> tuple[int, float] | None:
        """当前最优 ``(高度, 分数)``；分数相同取更矮的（面积更小）。"""
        if not self.scores:
            return None
        h = min(self.scores, key=lambda k: (-self.scores[k], k))
        return h, self.scores[h]

    def next_height(self) -> int | None:
        if self._pending is not None:
            return self._pending
        nxt = self._propose()
        self._pending = nxt
        if nxt is None:
            self._phase = "done"
        else:
            self._tried.add(nxt)
        return nxt

    def _propose(self) -> int | None:
        # 用循环处理“当前阶段没有可试的点，切到下一阶段”的情况
        while True:
            if self._phase == "baseline":
                return self._start
            if self._phase == "up":
                nxt = min(self._upper, round(self._cursor * (1.0 + self._step)))
                if nxt > self._cursor and nxt not in self.scores and nxt not in self._tried:
                    return nxt
                self._enter_down_or_refine()
                continue
            if self._phase == "down":
                nxt = max(self._lower, round(self._cursor * (1.0 - self._step)))
                if nxt < self._cursor and nxt not in self.scores and nxt not in self._tried:
                    return nxt
                self._phase = "refine"
                continue
            if self._phase == "refine":
                return self._refine_point()
            return None

    def _enter_down_or_refine(self) -> None:
        if self._up_improved:
            self._phase = "refine"
        else:
            self._phase = "down"
            self._cursor = self._start

    def _refine_point(self) -> int | None:
        best = self.best
        if best is None:
            return None
        h_best = best[0]
        lower_pts = [h for h in self.scores if h < h_best]
        upper_pts = [h for h in self.scores if h > h_best]
        gaps: list[tuple[int, int]] = []
        if lower_pts:
            left = max(lower_pts)
            if h_best - left >= self._tol:
                gaps.append((h_best - left, (left + h_best) // 2))
        if upper_pts:
            right = min(upper_pts)
            if right - h_best >= self._tol:
                gaps.append((right - h_best, (h_best + right) // 2))
        # 先细化更大的那一侧间隔
        for _gap, mid in sorted(gaps, reverse=True):
            if mid not in self.scores and mid not in self._tried:
                return mid
        return None

    def tell(self, height: int, score: float) -> None:
        self._pending = None
        prev_best = self.best
        # 同一高度测过多次（应用吸附尺寸）时保留较高分
        self.scores[height] = max(score, self.scores.get(height, NEG_INF))

        if self._phase == "baseline":
            self._phase = "up"
            self._cursor = height
            return
        if self._phase == "up":
            improved = prev_best is not None and score > prev_best[1]
            if improved and height > self._cursor:
                self._up_improved = True
                self._cursor = height
            else:
                self._enter_down_or_refine()
            return
        if self._phase == "down":
            improved = prev_best is not None and score > prev_best[1]
            if improved and height < self._cursor:
                self._cursor = height
            else:
                self._phase = "refine"
            return
        # refine 阶段：分数已记录，下一次 _refine_point 会基于新的最优点继续


# ---------------------------------------------------------------------------
# 执行层
# ---------------------------------------------------------------------------


class ProbeBackend(Protocol):
    """``Prober`` 操作真实窗口所需的全部能力；单元测试用假实现替换。"""

    def save_state(self, win: WindowInfo) -> None:
        """探测开始前记录窗口原始状态（矩形 + 最大化 / 最小化状态）。"""

    def restore_state(self) -> None:
        """把窗口还原到 ``save_state`` 时的状态。"""

    def is_minimized(self, hwnd: int) -> bool:
        """窗口当前是否最小化（最小化窗口的矩形是 -32000 处的小图标，不能探测）。"""
        ...

    def set_rect(self, hwnd: int, rect: Rect) -> Rect:
        """把窗口调整到 ``rect``，返回读回的实际可见边框。"""
        ...

    def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> np.ndarray[Any, Any] | None:
        """等待重绘稳定后截图（至少等 ``min_wait_ms``）；失败返回 ``None``（打分自动降级）。"""
        ...

    def read_uia(self, hwnd: int, timeout_s: float) -> UiaSignals | None:
        """读取 UIA 结构信号；失败返回 ``None``。"""
        ...


class WindowsProbeBackend:
    """基于 ``wm.winapi`` / ``wm.capture`` / ``wm.uia`` 的真实后端（仅 Windows）。"""

    def __init__(self) -> None:
        # 一个后端实例同一时间只服务一次探测（Prober 不可重入，见 Prober 文档）
        self._undo: UndoStack | None = None

    def save_state(self, win: WindowInfo) -> None:
        from wm.winapi import UndoStack

        # 用一个私有撤销栈记录探测前状态：它会连同最大化 / 最小化状态一起还原
        self._undo = UndoStack(max_steps=1)
        self._undo.push([win])

    def restore_state(self) -> None:
        if self._undo is not None:
            self._undo.pop_and_restore()
            self._undo = None

    def is_minimized(self, hwnd: int) -> bool:
        from wm import winapi

        return winapi.is_window_minimized(hwnd)

    def set_rect(self, hwnd: int, rect: Rect) -> Rect:
        from wm import winapi

        winapi.set_window_rect(hwnd, rect)
        return winapi.get_window_info(hwnd).rect

    def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> np.ndarray[Any, Any] | None:
        from wm import capture

        try:
            return capture.wait_for_stable(hwnd, max_ms=max_ms, min_wait_ms=min_wait_ms)
        except Exception as exc:  # 截图失败不致命：scorer 会只用结构信号
            logger.warning("探测截图失败 (hwnd=0x%X): %s", hwnd, exc)
            return None

    def read_uia(self, hwnd: int, timeout_s: float) -> UiaSignals | None:
        from wm import uia

        try:
            return uia.read_signals(hwnd, timeout_s=timeout_s)
        except Exception as exc:
            logger.warning("探测读取 UIA 失败 (hwnd=0x%X): %s", hwnd, exc)
            return None


@dataclass
class ProbeCandidate:
    """探测过程中试过的一个候选尺寸及其得分（用于日志、结果提示与调试）。"""

    phase: str  # "width" 或 "height"
    requested: Rect
    actual: Rect
    score: float
    breakdown: dict[str, float]
    elapsed_ms: float


@dataclass
class ProbeResult:
    """一次探测的完整结果。

    Attributes:
        profile: 最优尺寸对应的 AUTO 配置；取消或无可行尺寸时为 ``None``。
        original_rect: 探测前的可见边框。
        best_rect: 最终应用到窗口上的矩形；未应用时为 ``None``。
        candidates: 按时间顺序试过的全部候选。
        status: ``"ok"`` / ``"cancelled"`` / ``"no_feasible"`` / ``"minimized"``。
        elapsed_s: 总耗时，单位：秒。
        budget_hit: 是否因为步数或时长上限提前结束。
        restore_failed: 取消 / 失败后尝试还原窗口时出错（窗口可能停在某个候选尺寸）。
    """

    profile: Profile | None
    original_rect: Rect
    best_rect: Rect | None
    candidates: list[ProbeCandidate] = field(default_factory=list)
    status: str = "ok"
    elapsed_s: float = 0.0
    budget_hit: bool = False
    restore_failed: bool = False


class _ProbeCancelled(Exception):
    """内部用：取消或超预算时跳出搜索循环。"""


class Prober:
    """单窗口最优尺寸自动探测器。

    必须在工作线程中调用 ``probe`` / ``run``。无论被取消还是中途报错，都会在
    ``finally`` 里把窗口还原到探测前状态（AGENTS.md 规则 7）；只有成功时才把窗口
    留在最优尺寸。

    注意：探测成功后内部记录的原始状态会被丢弃。想让用户之后还能“撤销到探测前”，
    调用方需要在探测前自己把窗口压入全局 ``UndoStack``。同一个 ``Prober`` 不可重入，
    不要在两个线程里同时调用 ``run``。
    """

    def __init__(
        self,
        *,
        config: ProbeConfig | None = None,
        backend: ProbeBackend | None = None,
        score_fn: ScoreFn | None = None,
        weights: ScoreWeights | None = None,
        on_progress: ProgressCallback | None = None,
        clock: Callable[[], float] = time.monotonic,
        sleep: Callable[[float], None] = time.sleep,
    ) -> None:
        self._config = config or ProbeConfig()
        self._backend: ProbeBackend = backend or WindowsProbeBackend()
        self._weights = weights
        self._score_fn = score_fn
        self._on_progress = on_progress
        self._clock = clock
        self._sleep = sleep
        # “纵向溢出”阈值只有一个来源：评分权重。探测器判断“有没有溢出信号”和评分器做
        # 重排否决必须用同一个数，否则两边对同一次读取的结论会不一致。
        from wm.scorer import ScoreWeights

        self._overflow_pct = (weights or ScoreWeights()).overflow_pct

    @property
    def config(self) -> ProbeConfig:
        return self._config

    def probe(self, win: WindowInfo, cancel: threading.Event) -> Profile | None:
        """对指定窗口执行自动尺寸搜索并返回最优配置（接口见任务 00）。

        成功时窗口停留在最优尺寸；取消或没有可行尺寸时窗口已还原，返回 ``None``。
        窗口操作抛出的异常（如 ``WindowAccessDenied``）会在还原后继续向上抛。
        """
        return self.run(win, cancel).profile

    # -- 内部实现 ---------------------------------------------------------

    def _score(self, inp: ScoreInput) -> tuple[float, dict[str, float]]:
        if self._score_fn is not None:
            return self._score_fn(inp)
        from wm import scorer

        return scorer.score(inp, self._weights)

    def run(self, win: WindowInfo, cancel: threading.Event) -> ProbeResult:
        """执行探测并返回包含全部候选与状态的 ``ProbeResult``。"""
        started = self._clock()
        result = ProbeResult(profile=None, original_rect=win.rect, best_rect=None)
        cfg = self._config
        if win.rect.width <= 0 or win.rect.height <= 0 or self._backend.is_minimized(win.hwnd):
            result.status = "minimized"
            return result

        min_w, max_w, min_h, max_h = size_bounds(win, cfg)
        slow = win.process_name.strip().lower() in cfg.slow_processes
        state = _RunState(
            win=win,
            origin=win.rect,
            started=started,
            stable_ms=cfg.slow_stable_max_ms if slow else cfg.stable_max_ms,
            min_wait_ms=cfg.slow_min_wait_ms if slow else 0,
            # 最大化窗口的原始高度可能超过 90% 上限：宽度阶段直接在上限内的高度上测，
            # 否则这些“超高”候选的内容分会压过高度阶段的所有候选，高度阶段白做
            base_height=_clamp(win.rect.height, min_h, max_h),
        )
        work = win.monitor.work_area

        self._backend.save_state(win)
        success = False
        try:
            try:
                width = self._search_width(state, result, min_w, max_w, cancel)
                if width is not None:
                    self._search_height(state, result, width, min_h, max_h, cancel)
            except _ProbeCancelled as stop:
                if stop.args and stop.args[0] == "cancel":
                    result.status = "cancelled"
                    logger.info("探测已取消 (hwnd=0x%X)", win.hwnd)
                    return result
                result.budget_hit = True
                logger.info("探测达到步数或时长上限，取当前最优 (hwnd=0x%X)", win.hwnd)

            best = state.best
            if best is None or best.score == NEG_INF:
                result.status = "no_feasible"
                return result

            if cancel.is_set():
                result.status = "cancelled"
                return result
            final = place_rect(state.origin, best.actual.width, best.actual.height, work)
            if state.last_actual != best.actual:
                final = self._backend.set_rect(win.hwnd, final)
            else:
                final = best.actual
            result.best_rect = final
            result.profile = self._make_profile(win, final, best.score)
            success = True
            return result
        finally:
            result.elapsed_s = self._clock() - started
            if not success:
                try:
                    self._backend.restore_state()
                except Exception:
                    result.restore_failed = True
                    logger.exception("探测结束后还原窗口失败 (hwnd=0x%X)", win.hwnd)
            logger.info(
                "探测结束: status=%s, 步数=%d, 耗时 %.2f s, 最优=%s",
                result.status,
                len(result.candidates),
                result.elapsed_s,
                result.best_rect,
            )

    def _search_width(
        self,
        state: _RunState,
        result: ProbeResult,
        min_w: int,
        max_w: int,
        cancel: threading.Event,
    ) -> int | None:
        cfg = self._config
        height = state.base_height
        search = WidthSearch(
            state.origin.width, min_w, max_w, step=cfg.coarse_step, tolerance=cfg.tolerance_px
        )
        max_steps = max(1, int(cfg.max_steps * cfg.width_budget_frac))
        max_s = cfg.max_duration_s * cfg.width_budget_frac
        while (w := search.next_width()) is not None:
            if search.result is not None and (
                len(result.candidates) >= max_steps or self._clock() - state.started >= max_s
            ):
                # 宽度预算用完：停止细化，用已知最窄的可行宽度，把剩余预算留给高度
                logger.info("宽度阶段达到预算上限，停止细化 (hwnd=0x%X)", state.win.hwnd)
                break
            floor = state.width_floor
            if state.base_uia is None and floor is not None and w < floor:
                # 没有“重排”信号的应用：比下限还窄就直接当作不可行，不真的去试（省步数），
                # 搜索会在下限附近收敛
                search.tell(w, False)
                continue
            cand = self._evaluate(state, result, "width", w, height, cancel)
            if len(result.candidates) == 1:
                state.width_floor = self._blank_floor(state, cand)
            search.tell(cand.actual.width, cand.score != NEG_INF)
        return search.result

    def _blank_floor(self, state: _RunState, cand: ProbeCandidate) -> int | None:
        """第一个候选之后决定：拿不到溢出信号时，宽度最多缩到“有内容的列宽 + 余量”。

        实测（2026-12-05）：Antigravity、微信、Claude 桌面版都拿不到纵向溢出信号，评分里
        面积越小越好，结果被一路缩到 500 px 左右，侧栏和正文都被挤坏了。没有信号判断
        “变窄会不会把内容挤乱”时，保守做法是只去掉截图里两侧确实空白的部分。

        说实话：真实截图里标题栏、菜单、侧栏边框几乎总是横跨整个宽度，“有内容的列”
        占比通常接近 100%，所以这类应用的下限实际上就等于起始宽度——宽度基本不动，只
        优化高度。这是有意的取舍：宁可不缩，也不能把多栏布局挤塌。真正能“去两侧空白”
        的场景（比如内容居中、两边大片留白）才会缩一点。
        """
        if state.base_uia is not None or cand.score == NEG_INF:
            return None
        cfg = self._config
        frac = cand.breakdown.get("h_content_frac")
        if frac is None:
            floor = cand.actual.width  # 没截图：一点都不缩，只优化高度
        else:
            margin = round(cfg.blank_margin_px * max(state.win.monitor.dpi, 1) / 96)
            floor = min(cand.actual.width, round(cand.actual.width * frac) + margin)
        logger.info(
            "未检测到纵向溢出信号，宽度下限设为 %d px（只去掉两侧空白）(hwnd=0x%X)",
            floor,
            state.win.hwnd,
        )
        return floor

    def _search_height(
        self,
        state: _RunState,
        result: ProbeResult,
        width: int,
        min_h: int,
        max_h: int,
        cancel: threading.Event,
    ) -> None:
        cfg = self._config
        # 宽度阶段在原始高度上测过这个宽度时，直接复用它的分数
        start_h = state.base_height
        known = [
            c.score
            for c in result.candidates
            if c.actual.width == width and c.actual.height == start_h
        ]
        search = HeightSearch(
            start_h,
            min_h,
            max_h,
            step=cfg.coarse_step,
            tolerance=cfg.tolerance_px,
            start_score=known[-1] if known else None,
        )
        while (h := search.next_height()) is not None:
            cand = self._evaluate(state, result, "height", width, h, cancel)
            search.tell(cand.actual.height, cand.score)

    def _evaluate(
        self,
        state: _RunState,
        result: ProbeResult,
        phase: str,
        width: int,
        height: int,
        cancel: threading.Event,
    ) -> ProbeCandidate:
        """试一个候选尺寸：检查取消 / 预算 → 改尺寸 → 等重绘截图 → 读 UIA → 打分。"""
        cfg = self._config
        if cancel.is_set():
            raise _ProbeCancelled("cancel")
        elapsed = self._clock() - state.started
        # 预计这一步要花多久：取已完成步骤的平均耗时（至少 min_step_s），做不完就别开始
        done_ms = [c.elapsed_ms for c in result.candidates]
        est_step_s = max(cfg.min_step_s, sum(done_ms) / len(done_ms) / 1000.0 if done_ms else 0.0)
        if len(result.candidates) >= cfg.max_steps or elapsed + est_step_s > cfg.max_duration_s:
            raise _ProbeCancelled("budget")

        win = state.win
        requested = place_rect(state.origin, width, height, win.monitor.work_area)
        step_no = len(result.candidates) + 1
        if self._on_progress is not None:
            try:
                self._on_progress(step_no, cfg.max_steps, requested)
            except Exception:
                logger.exception("探测进度回调出错（忽略）")

        t0 = self._clock()
        actual = self._backend.set_rect(win.hwnd, requested)
        state.last_actual = actual
        # 等待时间不超过剩余预算，避免最后一步把 5 秒上限拖穿
        # 截图等待与 UIA 都受剩余时间约束；UIA 至少留 0.1 s，否则基本读不到东西
        remaining_s = cfg.max_duration_s - (t0 - state.started)
        uia_s = max(0.1, min(cfg.uia_timeout_s, remaining_s / 2))
        grab_ms = int(max(50.0, min(state.stable_ms, (remaining_s - uia_s) * 1000)))
        image = self._backend.grab(win.hwnd, grab_ms, min(state.min_wait_ms, grab_ms))
        signals = self._backend.read_uia(win.hwnd, uia_s)
        width_phase = phase == "width"
        # 已经有“重排”基准、又比基准更窄时，这次读取必须可靠，否则没法判断内容有没有被挤长
        needs_overflow = (
            width_phase
            and state.base_uia is not None
            and state.base_rect is not None
            and actual.width < state.base_rect.width
        )
        if (not result.candidates or needs_overflow) and not self._overflowing(signals):
            # 再读一次：Edge / Electron 的无障碍树要被“唤醒”后下一次读取才完整，
            # 实测第一次读到的 v_view_pct 常常是 100（选中了外壳而不是网页）；
            # 刚改完尺寸时也可能还没重排完。先等一小会儿，否则重读大概率还是旧结果。
            self._sleep(cfg.uia_reread_delay_s)
            signals = self._backend.read_uia(win.hwnd, uia_s)
        if cancel.is_set():
            raise _ProbeCancelled("cancel")

        # 只在宽度阶段做“布局突变”比较：参照物是上一个可行候选（已知正常的布局）。
        # 高度变化时内容被拉长 / 压扁属于正常现象，不做这项比较。
        inp = self._build_input(
            state,
            actual,
            signals,
            image,
            state.ref_image if width_phase else None,
            state.ref_uia if width_phase else None,
            state.base_uia if width_phase else None,
            state.base_rect if width_phase else None,
        )
        if needs_overflow and not self._overflowing(signals):
            # 宁可不缩也不冒险：基准时能读到溢出，现在更窄反而读不到（超时 / 选错控件 /
            # 内容恰好全显示），无法证明没有重排，按不可行处理，搜索会停在已验证的宽度
            v = signals.v_view_pct if signals is not None else None
            score = NEG_INF
            breakdown = {"veto_reflow_unknown": 1.0, "v_view_pct": -1.0 if v is None else v}
        else:
            score, breakdown = self._score(inp)
        cand = ProbeCandidate(
            phase=phase,
            requested=requested,
            actual=actual,
            score=score,
            breakdown=breakdown,
            elapsed_ms=(self._clock() - t0) * 1000.0,
        )
        result.candidates.append(cand)
        if score != NEG_INF and width_phase:
            state.ref_image = image
            state.ref_uia = signals
            if state.base_uia is None and self._overflowing(signals):
                # 重排判定的基准：第一个纵向溢出、未超时的可行候选（通常是最宽的那个）
                state.base_uia = signals
                state.base_rect = actual
        if state.best is None or score > state.best.score:
            state.best = cand
        logger.info(
            "探测第 %d 步 [%s] 请求 %dx%d 实际 %dx%d 分数 %.4f 耗时 %.0f ms 明细 %s",
            step_no,
            phase,
            requested.width,
            requested.height,
            actual.width,
            actual.height,
            score,
            cand.elapsed_ms,
            breakdown,
        )
        return cand

    def _overflowing(self, signals: UiaSignals | None) -> bool:
        """UIA 是否可靠地报告了纵向溢出（能滚动、且这次读取没超时）。"""
        if signals is None or getattr(signals, "timed_out", False):
            return False
        v = signals.v_view_pct
        return v is not None and 0.0 < v < self._overflow_pct

    def _build_input(
        self,
        state: _RunState,
        actual: Rect,
        signals: UiaSignals | None,
        image: np.ndarray[Any, Any] | None,
        prev_image: np.ndarray[Any, Any] | None,
        prev_uia: UiaSignals | None,
        base_uia: UiaSignals | None = None,
        base_rect: Rect | None = None,
    ) -> ScoreInput:
        from wm.scorer import ScoreInput

        win = state.win
        return ScoreInput(
            rect=actual,
            uia=signals,
            image=image,
            prev_image=prev_image,
            work_area=win.monitor.work_area,
            prev_uia=prev_uia,
            process_name=win.process_name,
            class_name=win.class_name,
            dpi=win.monitor.dpi,
            base_uia=base_uia,
            base_rect=base_rect,
        )

    @staticmethod
    def _make_profile(win: WindowInfo, rect: Rect, score: float) -> Profile:
        from wm.store import make_key

        return Profile(
            key=make_key(win),
            width=rect.width,
            height=rect.height,
            anchor=Anchor.KEEP,
            source=ProfileSource.AUTO,
            score=score,
            updated_at=time.time(),
        )


@dataclass
class _RunState:
    """一次探测运行中的可变状态（只在探测线程内使用）。"""

    win: WindowInfo
    origin: Rect
    started: float
    stable_ms: int
    min_wait_ms: int
    base_height: int
    best: ProbeCandidate | None = None
    last_actual: Rect | None = None
    ref_image: Any = None
    ref_uia: Any = None
    base_uia: Any = None
    base_rect: Rect | None = None
    width_floor: int | None = None


# ---------------------------------------------------------------------------
# 命令行自测入口：不用启动托盘程序，就能在真实窗口上跑一次探测
# ---------------------------------------------------------------------------


def _format_candidate(i: int, c: ProbeCandidate) -> str:
    score = "  -inf" if c.score == NEG_INF else f"{c.score:+.4f}"
    vetoes = ",".join(k for k, v in c.breakdown.items() if k.startswith("veto_") and v)
    return (
        f"{i:>2}. [{c.phase:<6}] {c.actual.width:>4}x{c.actual.height:<4} "
        f"分数 {score}  {c.elapsed_ms:>4.0f} ms  {vetoes}"
    )


def _cli_main(argv: list[str] | None = None) -> int:
    """``uv run python -m wm.prober --delay 3``：3 秒后探测前台窗口并打印每一步。"""
    import argparse

    from wm import winapi

    parser = argparse.ArgumentParser(
        prog="python -m wm.prober",
        description="自动尺寸探测自测工具：对前台窗口（或指定句柄）跑一次探测并打印每一步",
    )
    parser.add_argument("--hwnd", help="目标窗口句柄（如 0x102A4）；不填则取前台窗口")
    parser.add_argument("--delay", type=float, default=3.0, help="开始前等待秒数，用来切换窗口")
    parser.add_argument("--restore", action="store_true", help="探测完把窗口还原到原尺寸")
    parser.add_argument("--max-steps", type=int, default=None, help="覆盖步数上限（默认 24）")
    parser.add_argument("--max-seconds", type=float, default=None, help="覆盖时长上限（默认 5）")
    parser.add_argument("-v", "--verbose", action="store_true", help="打印每一步的打分明细")
    args = parser.parse_args(argv)

    logging.basicConfig(
        level=logging.INFO if args.verbose else logging.WARNING,
        format="%(asctime)s [%(levelname)s] %(name)s: %(message)s",
    )
    winapi.enable_dpi_awareness()

    if args.delay > 0:
        print(f"{args.delay:.0f} 秒后开始，请切换到要探测的窗口……")
        time.sleep(args.delay)

    if args.hwnd:
        win: WindowInfo | None = winapi.get_window_info(winapi._parse_hwnd(args.hwnd))
    else:
        win = winapi.get_foreground_window()
    if win is None:
        print("没有找到目标窗口")
        return 1

    overrides: dict[str, Any] = {}
    if args.max_steps is not None:
        overrides["max_steps"] = args.max_steps
    if args.max_seconds is not None:
        overrides["max_duration_s"] = args.max_seconds
    prober = Prober(config=ProbeConfig(**overrides))
    # 自己再记一份探测前状态，--restore 时连同最大化状态一起还原
    undo = winapi.UndoStack(max_steps=1)
    undo.push([win])

    print(
        f"目标: {win.process_name} | {win.class_name} | {win.title[:40]!r} | "
        f"原尺寸 {win.rect.width}x{win.rect.height} | dpi={win.monitor.dpi}"
    )
    print("探测中……（按 Ctrl+C 取消，窗口会还原）")

    # 探测放到工作线程，主线程只负责等待和响应 Ctrl+C（与托盘程序里的用法一致）
    cancel = threading.Event()
    box: dict[str, Any] = {}

    def _worker() -> None:
        try:
            box["result"] = prober.run(win, cancel)
        except Exception as exc:  # 交给主线程打印
            box["error"] = exc

    thread = threading.Thread(target=_worker, name="probe-cli", daemon=True)
    thread.start()
    try:
        while thread.is_alive():
            thread.join(0.1)
    except KeyboardInterrupt:
        cancel.set()
        thread.join(10)

    if "error" in box:
        print(f"探测出错（窗口已尝试还原）: {box['error']!r}")
        return 2
    if "result" not in box:
        print("探测线程 10 秒内没有结束，请检查窗口状态")
        return 3
    result: ProbeResult = box["result"]
    for i, cand in enumerate(result.candidates, start=1):
        print(_format_candidate(i, cand))
    print(
        f"结果: {result.status} | 步数 {len(result.candidates)} | 耗时 {result.elapsed_s:.2f} s"
        f"{' | 触发预算上限' if result.budget_hit else ''}"
    )
    if result.best_rect is not None:
        r = result.best_rect
        pct = area_reduction_pct(result.original_rect, r)
        print(f"最优: {r.width}x{r.height}（面积{'减少' if pct >= 0 else '增加'} {abs(pct):.0f}%）")
        o = result.original_rect
        if args.restore:
            undo.pop_and_restore()
            print("已还原到探测前状态")
        else:
            print(
                f"想还原可以运行: uv run python -m wm.winapi --set 0x{win.hwnd:X} "
                f"{o.width}x{o.height}（原来是最大化的话手动最大化即可）"
            )
    return 0


if __name__ == "__main__":
    import sys

    raise SystemExit(_cli_main(sys.argv[1:]))
