"""按“布局档位”探测窗口尺寸（任务 15，取代旧的“边缩边打分”）。

为什么要换思路（2026-12-05 实测反馈）：旧探测器把窗口一点点缩窄、每一步打分，评分里
“面积越小越好”，结果 Claude、Antigravity、微信都被缩成 500 px 左右的窄条，多栏布局
塌成一栏；加了保守兜底后又几乎不改宽度。调研报告（官方设计规范 + 主流网站实测）的结论是：

- 界面是按**宽度断点**分档设计的：跨过断点，窗格数 / 栅格列数会离散地跳变；
- 同一档里，多出来的宽度只会变成空白；
- 所以好的宽度 = “想保住的那一档”的起点 + 一点余量；高度按内容类型单独决定。

本模块的做法：

1. **终端**（Windows Terminal 里的 Claude Code / Codex）：直接按 120 列算宽度，高度取整列。
2. **浏览器**（Edge / Chrome）：读地址（读不到就看标题）匹配 ``wm.sites`` 的站点规则表，
   直接用实测的推荐视口宽度；视频播放页的高度和宽度绑定，其余页面取整列高度。
3. **其他桌面应用**：在工作区全高下，从当前宽度往窄按阶梯试几个宽度，每一步截图算
   “布局签名”（``wm.layout``：几个窗格、几列内容）。签名一变就说明跨过了断点，
   在断点附近二分到 8 px，取“仍保持起始布局的最窄宽度 + 16 px”。**永远不比起始布局
   少一个窗格或一列**，这是用户定的硬约束。

无论成功、取消还是出错，窗口都会被还原或停在最终结果（和 ``wm.prober.Prober`` 相同的
安全网）。``run`` 会阻塞若干秒，必须在工作线程里调用。
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import TYPE_CHECKING, Any, Protocol

from wm.prober import (
    NEG_INF,
    HeightSearch,
    ProbeBackend,
    ProbeCandidate,
    ProbeResult,
    ProgressCallback,
    ScoreFn,
    WindowsProbeBackend,
    area_reduction_pct,
    place_rect,
)
from wm.types import (
    Anchor,
    EnvelopeSource,
    HeightRule,
    Profile,
    ProfileSource,
    Rect,
    SizeEnvelope,
    SizeTier,
    WindowInfo,
)

if TYPE_CHECKING:
    from wm.layout import LayoutSignature
    from wm.scorer import ScoreInput
    from wm.sites import SiteRule
    from wm.uia import UiaSignals

logger = logging.getLogger(__name__)

# 重绘较慢的应用（Electron / Chromium / Qt），改尺寸后多等一会儿再截图
_SLOW_PROCESSES = frozenset(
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

# 内容会滚动的应用（IDE、聊天、AI 对话）：高度没有断点，越高一屏看到越多，取整列高度。
# 不在这个名单里的应用，读到 UIA 滚动信息（v_view_pct 不是 None）也按滚动型处理。
_SCROLL_PROCESSES = frozenset(
    {
        "antigravity.exe",
        "claude.exe",
        "code.exe",
        "weixin.exe",
        "wechat.exe",
        "notepad.exe",
    }
)

# 已知的多栏应用：起始宽度太窄时先放宽到参考宽度再探测
_WIDE_REFERENCE_PROCESSES = frozenset(
    {"antigravity.exe", "claude.exe", "code.exe", "weixin.exe", "wechat.exe"}
)

# 宽度阶梯（96 DPI 下的像素，按 DPI 放大）：来自调研报告里各大厂断点的并集
_DEFAULT_LADDER = (2304, 1920, 1728, 1600, 1440, 1366, 1280, 1216, 1100, 1024, 960, 840, 768, 640)


@dataclass(frozen=True)
class TierConfig:
    """档位探测参数（像素都是 96 DPI 下的值，运行时按 DPI 放大）。

    Attributes:
        ladder_px: 扫宽时依次尝试的宽度阶梯，从宽到窄。
        tolerance_px: 断点二分停止的间隔。
        margin_px: 在“档位起点”上额外加的余量，防止滚动条出现、缩放误差导致掉档。
        wide_reference_px / wide_reference_processes: 名单里的多栏应用起始宽度比参考宽度窄时，
            先放宽到参考宽度取“完整布局”再往窄扫（防止从已经挤塌的窄条出发）。
        app_min_width_px: 一路缩到底布局都没变（单栏应用，例如记事本）时的宽度下限。
            依据：WCAG 建议中文每行不超过 40 字（16 px 字号约 640 px），再加上应用自己的
            边距和工具栏，800 px 左右读起来最舒服；再窄就是“窄条”了。
        min_width_px: 任何窗口的最小宽度。
        min_height_px: 任何窗口的最小高度（Material 规范里高度 < 480 就算“紧凑”）。
        terminal_cols: 终端要放下的列数（Claude Code / Codex 至少 120 列）。
        terminal_rows: 终端至少放下的行数。
        height_style: 滚动型内容的高度风格。``"aspect"``（默认）= 按协调长宽比；
            ``"full"`` = 整列全高；``"ratio"`` = 固定比例 ``custom_ratio``（宽 ÷ 高）。
            用户 2026-12-05 决定：不要拉满屏幕，按调好的宽度配一个协调的比例。
        custom_ratio: ``height_style == "ratio"`` 时使用的宽高比。
        max_steps: 最多尝试多少个尺寸。
        max_duration_s: 最长耗时。比旧探测器（5 s）长：扫断点要试十几个宽度，但只在第一次
            探测时做，之后直接用缓存。
        stable_max_ms / slow_stable_max_ms: 改尺寸后等重绘稳定的最长时间（普通 / 慢应用）。
        slow_min_wait_ms: 慢应用改尺寸后至少等多久再判断画面稳定。
        uia_timeout_s: 读取 UIA / 浏览器地址的超时。
        stale_wait_ms: 截到“还没重新排版的旧画面”时，复截前至少等多久。
    """

    ladder_px: tuple[int, ...] = _DEFAULT_LADDER
    tolerance_px: int = 8
    margin_px: int = 16
    app_min_width_px: int = 800
    wide_reference_px: int = 1600
    wide_reference_processes: frozenset[str] = _WIDE_REFERENCE_PROCESSES
    min_width_px: int = 480
    min_height_px: int = 480
    terminal_cols: int = 120
    terminal_rows: int = 40
    height_style: str = "aspect"
    custom_ratio: float = 1.6
    max_steps: int = 30
    max_duration_s: float = 20.0
    stable_max_ms: int = 400
    slow_stable_max_ms: int = 700
    slow_min_wait_ms: int = 120
    uia_timeout_s: float = 0.3
    stale_wait_ms: int = 250
    slow_processes: frozenset[str] = _SLOW_PROCESSES
    scroll_processes: frozenset[str] = _SCROLL_PROCESSES

    def __post_init__(self) -> None:
        if self.tolerance_px < 1:
            raise ValueError(f"tolerance_px 必须 >= 1，收到 {self.tolerance_px}")
        if self.max_steps < 1:
            raise ValueError(f"max_steps 必须 >= 1，收到 {self.max_steps}")
        if self.max_duration_s <= 0:
            raise ValueError(f"max_duration_s 必须 > 0，收到 {self.max_duration_s}")
        if self.height_style not in ("aspect", "full", "ratio"):
            raise ValueError(
                f"height_style 只能是 aspect / full / ratio，收到 {self.height_style!r}"
            )
        if any(a <= b for a, b in zip(self.ladder_px, self.ladder_px[1:], strict=False)):
            raise ValueError("ladder_px 必须从宽到窄严格递减")


# ---------------------------------------------------------------------------
# 纯逻辑（不碰真实窗口，Linux 上可测）
# ---------------------------------------------------------------------------


def scale_px(px: float, dpi: int) -> int:
    """96 DPI 下的像素换算成当前 DPI 的物理像素。"""
    return round(px * max(dpi, 1) / 96.0)


def classify_window(win: WindowInfo) -> str:
    """把窗口分成 ``"terminal"`` / ``"browser"`` / ``"app"`` 三类，决定用哪种探测方式。"""
    from wm.browser import is_browser
    from wm.scorer import is_terminal

    if is_terminal(win.process_name, win.class_name):
        return "terminal"
    if is_browser(win.process_name):
        return "browser"
    return "app"


def terminal_width(dpi: int, cols: int) -> int:
    """终端放下 ``cols`` 列需要的窗口宽度（字符宽、内边距沿用评分器里的估算）。"""
    from wm.scorer import ScoreWeights

    w = ScoreWeights()
    return scale_px(cols * w.terminal_char_width_96dpi + w.terminal_padding_px, dpi)


def ladder_below(start: int, lower: int, ladder: list[int], tolerance: int) -> list[int]:
    """阶梯里比起始宽度窄、又不低于下限的那些宽度（从宽到窄）。

    离起始宽度太近（小于两个二分步长）的阶梯值跳过：比如起始 1442 时没必要再试 1440。
    """
    return [w for w in ladder if lower <= w <= start - 2 * tolerance]


def browser_target(
    rule: SiteRule,
    extra: tuple[int, int],
    dpi: int,
    work: Rect,
    min_height: int,
    *,
    full_height: bool = False,
    ratio: float | None = None,
) -> tuple[int, int, int]:
    """按站点规则算浏览器窗口的目标尺寸 ``(宽, 高, 采用的视口宽@96dpi)``。

    规则表里是网页视口的尺寸（96 DPI）；窗口外框 = 视口 + 浏览器外壳（标签栏、地址栏、
    边框），外壳大小 ``extra`` 由调用方实测。屏幕放不下默认档时退到紧凑档，再放不下就用
    整个工作区宽度。
    """
    extra_w, extra_h = extra
    scale = max(dpi, 1) / 96.0
    work_w = work.width if work.width > 0 else 10**6
    work_h = work.height if work.height > 0 else 10**6
    vw = rule.viewport_width
    if scale_px(vw, dpi) + extra_w > work_w:
        vw = rule.compact_width
    width = min(scale_px(vw, dpi) + extra_w, work_w)
    vh = rule.viewport_height(round((width - extra_w) / scale), round(work_h / scale))
    if vh is not None:
        height = scale_px(vh, dpi) + extra_h  # 视频页：高度和播放器绑定
    elif full_height:
        height = work_h
    else:
        height = aspect_height(width, dpi, work_h, ratio=ratio)
    height = max(min(height, work_h), min(min_height, work_h))
    return width, height, vw


def _round8(value: float) -> int:
    """四舍五入到 8 的倍数（微软建议尺寸取 4 的倍数；Python 的 round 是“银行家舍入”，不用它）。"""
    return int(value / 8 + 0.5) * 8


def harmonious_ratio(width_96: float) -> float:
    """“协调长宽比” r = 宽 ÷ 高，随宽度平滑变化（宽度是 96 DPI 下的像素）。

    来自调研报告“按协调长宽比定高度”一节：
    - 窄窗口（≤ 800）用竖向 1:√2（A4 纸，r ≈ 0.707），像一页文档；
    - 宽窗口（≥ 1440）用 16:10（r = 1.6），VS Code 打开工作区的默认尺寸就是 1440×900；
    - 中间线性过渡，避免高度在某个宽度上突然跳变。
    黄金比 1.618 和 16:10 只差 1%，不单列；黄金比本身的偏好实证也很弱。
    """
    if width_96 <= 800:
        return 0.707
    if width_96 >= 1440:
        return 1.6
    return 0.707 + (width_96 - 800) / 640 * (1.6 - 0.707)


def aspect_height(width: int, dpi: int, work_height: int, *, ratio: float | None = None) -> int:
    """按协调长宽比算窗口高度（物理像素），按 8 取整，限制在 [600, 工作区高]。

    结果和工作区高度的 2/3 或 1/2 相差不到 3% 时吸附过去：以后多窗口上下拼排
    （能力 B）时正好对齐。``ratio`` 给定时用固定比例（用户自定义风格）。
    """
    scale = max(dpi, 1) / 96.0
    r = ratio if ratio is not None and ratio > 0 else harmonious_ratio(width / scale)
    height = _round8(width / r)
    if work_height > 0:
        for frac in (2 / 3, 1 / 2):
            target = round(work_height * frac)
            if abs(height - target) <= 0.03 * target:
                height = target
                break
    low = scale_px(600, dpi)
    if work_height > 0:
        return max(min(low, work_height), min(height, work_height))
    return max(low, height)


def terminal_height(width: int, dpi: int, work_height: int, rows: int) -> int:
    """终端高度：3:2（VS Code 空窗口默认 1200×800 的比例），但至少放下 ``rows`` 行。

    行高按 12 号字约 19.5 px（96 DPI）估算，另加标签栏 + 标题栏约 70 px。
    """
    need = scale_px(rows * 19.5 + 70, dpi)
    height = max(_round8(width / 1.5), need)
    return min(height, work_height) if work_height > 0 else height


# ---------------------------------------------------------------------------
# 执行层
# ---------------------------------------------------------------------------


class TierBackend(ProbeBackend, Protocol):
    """在 ``ProbeBackend`` 基础上，再加浏览器相关的两项能力。"""

    def viewport_rect(self, hwnd: int) -> Rect | None:
        """浏览器网页视口（Chrome_RenderWidgetHostHWND）的屏幕矩形；不是浏览器或失败时 ``None``。"""
        ...

    def read_url(self, hwnd: int, timeout_s: float) -> str | None:
        """浏览器当前标签页的地址；读不到返回 ``None``。"""
        ...


class WindowsTierBackend(WindowsProbeBackend):
    """真实后端：窗口操作沿用 ``WindowsProbeBackend``，浏览器部分交给 ``wm.browser``。"""

    def viewport_rect(self, hwnd: int) -> Rect | None:
        from wm import browser

        try:
            return browser.viewport_rect(hwnd)
        except Exception as exc:
            logger.warning("读取浏览器视口失败 (hwnd=0x%X): %s", hwnd, exc)
            return None

    def read_url(self, hwnd: int, timeout_s: float) -> str | None:
        from wm import browser

        try:
            return browser.read_url(hwnd, timeout_s=timeout_s)
        except Exception as exc:
            logger.warning("读取浏览器地址失败 (hwnd=0x%X): %s", hwnd, exc)
            return None


# 截图 → 布局签名；单元测试可替换成假的
AnalyzeFn = Callable[[Any, int], "LayoutSignature | None"]
# (起始签名, 当前签名, dpi) → 当前是否保住了起始布局
SameFn = Callable[[Any, Any, int], bool]


def _default_analyze(image: Any, dpi: int) -> LayoutSignature | None:
    if image is None:
        return None
    from wm.layout import analyze_layout

    sig = analyze_layout(image, dpi=dpi)
    if sig.columns == 0 and not sig.separators:
        # 全黑 / 全白的截图（捕获失败、窗口还没画出来）：看不出布局，按“没有截图”处理。
        # 否则空白和空白“布局相同”，扫描会一路缩到底（审核 B1）
        return None
    return sig


def _default_same(ref: Any, cur: Any, dpi: int) -> bool:
    from wm.layout import keeps_layout

    # 有窗格分隔线的应用只看窗格（列数会随聊天记录、代码内容抖动）；
    # 没有分隔线的单窗格页面（卡片网格）才靠列数判断
    return keeps_layout(ref, cur, dpi=dpi, column_tolerance=1 if ref.separators else 0)


def _describe(sig: Any) -> dict[str, float]:
    if sig is None:
        return {"no_image": 1.0}
    if not hasattr(sig, "content_width"):
        return {}  # 单元测试里的假签名
    from wm.layout import describe

    return describe(sig)


class _Stop(Exception):
    """内部用：取消（args[0] == "cancel"）或预算用完（"budget"）时跳出。"""


@dataclass
class _Measure:
    """试一个尺寸得到的结果。"""

    actual: Rect
    sig: Any
    image: Any
    signals: UiaSignals | None = None


@dataclass
class _State:
    win: WindowInfo
    started: float
    stable_ms: int
    min_wait_ms: int
    last_actual: Rect | None = None
    s0: Any = None  # 第一步记下的起始布局签名：“要保住的布局”
    ok_widths: set[int] = field(default_factory=set)  # 亲自验证过“布局没变”的宽度
    prev: tuple[int, Any] | None = None  # 上一步的 (实际宽度, 签名)，用来发现“旧画面”
    scroll: bool = False  # 内容会滚动：宽度定好后按长宽比（或整列）定高度
    scan_height: int = 0  # 扫宽时用的高度（复核也在这个高度上做）
    fixed_seps: bool = False  # 已确认分隔线本来就不随宽度移动，不再做“旧画面”复截
    stale_streak: int = 0  # 连续几步“复截后仍像旧画面”
    ref_w: int = 0  # 起始签名所在的宽度（复核都失败时退回这里）
    notes: dict[str, float] = field(default_factory=dict)


class TierProber:
    """按布局档位探测最优尺寸，接口和 ``wm.prober.Prober`` 一致（run / probe / config）。

    注意：成功时窗口停在结果尺寸，探测前状态不会保留；想让用户“撤销到探测前”，调用方
    要在探测前自己把窗口压入全局 ``UndoStack``。同一个实例不可重入。
    """

    def __init__(
        self,
        *,
        config: TierConfig | None = None,
        backend: TierBackend | None = None,
        on_progress: ProgressCallback | None = None,
        clock: Callable[[], float] = time.monotonic,
        analyze: AnalyzeFn | None = None,
        same: SameFn | None = None,
        score_fn: ScoreFn | None = None,
    ) -> None:
        self._config = config or TierConfig()
        self._backend: TierBackend = backend or WindowsTierBackend()
        self._on_progress = on_progress
        self._clock = clock
        self._analyze: AnalyzeFn = analyze or _default_analyze
        self._same: SameFn = same or _default_same
        self._score_fn = score_fn

    def _score(self, inp: ScoreInput) -> tuple[float, dict[str, float]]:
        if self._score_fn is not None:
            return self._score_fn(inp)
        from wm.scorer import score

        return score(inp)

    @property
    def config(self) -> TierConfig:
        return self._config

    def probe(self, win: WindowInfo, cancel: threading.Event) -> Profile | None:
        """执行探测，返回 AUTO 配置；取消或失败时窗口已还原并返回 ``None``。"""
        return self.run(win, cancel).profile

    def run(self, win: WindowInfo, cancel: threading.Event) -> ProbeResult:
        """执行探测并返回包含全部候选与状态的 ``ProbeResult``。"""
        cfg = self._config
        started = self._clock()
        result = ProbeResult(profile=None, original_rect=win.rect, best_rect=None)
        if win.rect.width <= 0 or win.rect.height <= 0 or self._backend.is_minimized(win.hwnd):
            result.status = "minimized"
            return result
        if cancel.is_set():
            result.status = "cancelled"
            return result

        slow = win.process_name.strip().lower() in cfg.slow_processes
        state = _State(
            win=win,
            started=started,
            stable_ms=cfg.slow_stable_max_ms if slow else cfg.stable_max_ms,
            min_wait_ms=cfg.slow_min_wait_ms if slow else 0,
        )
        kind = classify_window(win)
        self._backend.save_state(win)
        success = False
        try:
            try:
                if kind == "terminal":
                    target = self._plan_terminal(win)
                elif kind == "browser":
                    target = self._plan_browser(state, win)
                else:
                    target = self._plan_app(state, result, cancel)
                    if state.scroll:
                        target = (target[0], self._scroll_height(win, target[0]))
            except _Stop as stop:
                if stop.args and stop.args[0] == "cancel":
                    result.status = "cancelled"
                    logger.info("探测已取消 (hwnd=0x%X)", win.hwnd)
                    return result
                raise
            if cancel.is_set():
                result.status = "cancelled"
                return result

            try:
                final = self._apply_final(state, result, target, cancel)
            except _Stop:
                final = None  # 复核时被取消：和其他取消一样还原窗口（审核 B3）
            if final is None:
                result.status = "cancelled"
                return result
            result.best_rect = final
            result.profile = Profile(
                key=_make_key(win),
                width=final.width,
                height=final.height,
                anchor=Anchor.KEEP,
                source=ProfileSource.AUTO,
                score=None,
                updated_at=time.time(),
            )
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
                "档位探测结束 [%s]: status=%s, 步数=%d, 耗时 %.2f s, 结果=%s",
                kind,
                result.status,
                len(result.candidates),
                result.elapsed_s,
                result.best_rect,
            )

    # -- 三种窗口的规划 ----------------------------------------------------

    def _bounds(self, win: WindowInfo) -> tuple[int, int, int, int]:
        """允许的 ``(min_w, max_w, min_h, max_h)``：下限取配置与应用声明最小尺寸的较大者。"""
        cfg = self._config
        dpi = win.monitor.dpi
        min_w, min_h = scale_px(cfg.min_width_px, dpi), scale_px(cfg.min_height_px, dpi)
        if win.min_size is not None:
            min_w, min_h = max(min_w, win.min_size[0]), max(min_h, win.min_size[1])
        work = win.monitor.work_area
        max_w = work.width if work.width > 0 else win.rect.width
        max_h = work.height if work.height > 0 else win.rect.height
        return min(min_w, max_w), max_w, min(min_h, max_h), max_h

    def _plan_terminal(self, win: WindowInfo) -> tuple[int, int]:
        """终端：宽度 = 放下 120 列；高度按 3:2 且至少 40 行（或整列，见 height_style）。"""
        cfg = self._config
        min_w, max_w, min_h, max_h = self._bounds(win)
        width = max(min_w, min(terminal_width(win.monitor.dpi, cfg.terminal_cols), max_w))
        if cfg.height_style == "full":
            height = max_h
        else:
            height = terminal_height(width, win.monitor.dpi, max_h, cfg.terminal_rows)
        height = max(min_h, height)
        logger.info("终端窗口：按 %d 列定宽 %d px，高 %d px", cfg.terminal_cols, width, height)
        return width, height

    def _plan_browser(self, state: _State, win: WindowInfo) -> tuple[int, int]:
        """浏览器：按站点规则表直接给出尺寸，不逐步试探（网页断点已在调研里实测）。"""
        from wm.browser import chrome_size
        from wm.sites import match_site

        _min_w, _max_w, min_h, _max_h = self._bounds(win)
        # 只按标题判断站点：缓存键（store.make_key）也只看标题，两边必须一致，否则
        # YouTube 播放页按地址算出的尺寸会被存进“YouTube 列表页”的缓存（审核 S1）。
        # 地址栏读取（browser.read_url）留给以后按网址细分缓存时再用。
        url = None
        rule = match_site(url, win.title)
        viewport = self._backend.viewport_rect(win.hwnd)
        extra = chrome_size(win.rect, viewport, win.monitor.dpi)
        width, height, vw = browser_target(
            rule,
            extra,
            win.monitor.dpi,
            win.monitor.work_area,
            min_h,
            full_height=self._config.height_style == "full",
            ratio=self._config.custom_ratio if self._config.height_style == "ratio" else None,
        )
        state.notes.update({"viewport_width_96": float(vw), "chrome_w": float(extra[0])})
        logger.info(
            "浏览器站点规则: %s (%s)，地址=%s，视口宽 %d（96 DPI），外壳 %s，目标 %dx%d",
            rule.site_id,
            rule.kind.value,
            "按标题判断",
            vw,
            extra,
            width,
            height,
        )
        return width, height

    def _plan_app(
        self, state: _State, result: ProbeResult, cancel: threading.Event
    ) -> tuple[int, int]:
        """桌面应用：全高下从当前宽度往窄扫阶梯，找出保持起始布局的最窄宽度。"""
        cfg = self._config
        win = state.win
        dpi = win.monitor.dpi
        min_w, max_w, min_h, max_h = self._bounds(win)
        tol = scale_px(cfg.tolerance_px, dpi)
        start_w = max(min_w, min(win.rect.width, max_w))
        proc = win.process_name.strip().lower()
        wide = scale_px(cfg.wide_reference_px, dpi)
        if proc in cfg.wide_reference_processes and start_w < wide:
            # 已知的多栏应用（Claude、IDE、微信）比参考宽度窄：可能已经被挤塌了（例如旧版
            # 探测器留下的 500 px 窄条）。先放宽到参考宽度看“完整布局”，以它为准往窄扫，
            # 这样重新探测能把窄条恢复过来（审核 B2）。小工具类应用不在名单里，不会被放大。
            start_w = min(wide, max_w)
        height = max_h

        # 第 1 步：起始宽度 + 全高，记录“要保住的布局” S0；顺便读一次 UIA 判断内容类型
        first = self._measure(state, result, "start", start_w, height, cancel, read_uia=True)
        scroll = self._is_scroll(win, first.signals)
        state.scroll = scroll
        if not scroll:
            height = self._fixed_height(state, result, first.actual.width, min_h, max_h, cancel)
            # 布局签名和高度有关：在选定的高度上重新取起始签名，后面扫宽也在这个高度上
            state.s0 = None
            first = self._measure(state, result, "start", first.actual.width, height, cancel)
        state.scan_height = height
        s0 = first.sig
        if s0 is None:
            # 没有截图就看不出布局：宽度一点都不动，只按内容类型调整高度
            logger.info("没有截图，无法判断布局档位，保持宽度 %d px", first.actual.width)
            return first.actual.width, height

        start_w = first.actual.width  # 以读回的实际宽度为准（应用可能有自己的最小 / 吸附）
        state.ok_widths.add(start_w)
        state.ref_w = start_w
        ladder = ladder_below(start_w, min_w, [scale_px(w, dpi) for w in cfg.ladder_px], tol)
        last_ok = start_w
        first_bad: int | None = None
        samples: list[tuple[int, Any]] = [(start_w, s0)]
        try:
            for w in ladder:
                m = self._measure(state, result, "scan", w, height, cancel)
                if m.actual.width >= last_ok:
                    logger.info("应用拒绝继续变窄（最小宽度约 %d px），停止扫宽", m.actual.width)
                    break
                if self._keeps(state, m):
                    last_ok = m.actual.width
                    samples.append((last_ok, m.sig))
                else:
                    first_bad = m.actual.width
                    break

            # 签名在 first_bad 和 last_ok 之间变化：二分到 tolerance
            if first_bad is not None:
                lo, hi = first_bad, last_ok
                while hi - lo > tol:
                    mid = (lo + hi) // 2
                    m = self._measure(state, result, "bisect", mid, height, cancel)
                    if m.actual.width >= hi or m.actual.width <= lo:
                        break  # 应用吸附到了已测过的宽度，再分也没意义
                    if self._keeps(state, m):
                        hi = m.actual.width
                        samples.append((hi, m.sig))
                    else:
                        lo = m.actual.width
                last_ok = hi
        except _Stop as stop:
            if stop.args and stop.args[0] == "cancel":
                raise
            # 预算用完：用已经验证过的最窄宽度（不加余量也安全，因为它亲自测过）
            result.budget_hit = True
            logger.info("档位探测达到步数或时长上限，用已验证的最窄宽度 %d px", last_ok)
            return last_ok, height

        state.notes["saturation"] = float(_saturation_width(samples))
        if first_bad is not None:
            width = min(start_w, last_ok + scale_px(cfg.margin_px, dpi))
            logger.info("找到断点：窄于 %d px 布局会变化，取 %d px（起点 + 余量）", last_ok, width)
        else:
            # 一路缩到底布局都没变（单栏应用）：不缩成窄条，至少留到阅读舒适宽度
            width = min(start_w, max(last_ok, scale_px(cfg.app_min_width_px, dpi)))
            logger.info("布局在 %d px 以上都没变化（单栏应用），取 %d px", last_ok, width)
        return width, height

    def _scroll_height(self, win: WindowInfo, width: int) -> int:
        """滚动型内容的高度：默认按协调长宽比；风格设为 full 时整列全高。"""
        cfg = self._config
        _min_w, _max_w, min_h, max_h = self._bounds(win)
        if cfg.height_style == "full":
            return max_h
        ratio = cfg.custom_ratio if cfg.height_style == "ratio" else None
        return max(min_h, aspect_height(width, win.monitor.dpi, max_h, ratio=ratio))

    def _is_scroll(self, win: WindowInfo, signals: UiaSignals | None) -> bool:
        """内容会不会滚动：已知的 IDE / 聊天 / AI 应用，或 UIA 读到了纵向滚动信息。"""
        if win.process_name.strip().lower() in self._config.scroll_processes:
            return True
        if signals is None or getattr(signals, "timed_out", False):
            return True  # 读不到时按滚动型处理：取整列高度不会裁掉内容
        return signals.v_view_pct is not None

    def _fixed_height(
        self,
        state: _State,
        result: ProbeResult,
        width: int,
        min_h: int,
        max_h: int,
        cancel: threading.Event,
    ) -> int:
        """固定内容（设置页、工具窗口）：用评分器找“刚好不浪费空白”的高度。"""
        from wm.scorer import ScoreInput

        cfg = self._config
        start_h = max(min_h, min(state.win.rect.height, max_h))
        search = HeightSearch(
            start_h,
            min_h,
            max_h,
            step=0.2,
            tolerance=scale_px(cfg.tolerance_px * 2, state.win.monitor.dpi),
        )
        best_h, best_score = max_h, NEG_INF
        try:
            while (h := search.next_height()) is not None:
                m = self._measure(state, result, "height", width, h, cancel, read_uia=True)
                inp = ScoreInput(
                    rect=m.actual,
                    uia=m.signals,
                    image=m.image,
                    prev_image=None,
                    work_area=state.win.monitor.work_area,
                    process_name=state.win.process_name,
                    class_name=state.win.class_name,
                    dpi=state.win.monitor.dpi,
                )
                s, _ = self._score(inp)
                result.candidates[-1].score = s
                search.tell(m.actual.height, s)
                if s > best_score:
                    best_h, best_score = m.actual.height, s
        except _Stop as stop:
            if stop.args and stop.args[0] == "cancel":
                raise
            result.budget_hit = True
        logger.info("固定内容：高度取 %d px", best_h)
        return best_h

    # -- 每一步 ------------------------------------------------------------

    def _check_budget(self, state: _State, result: ProbeResult, cancel: threading.Event) -> None:
        cfg = self._config
        if cancel.is_set():
            raise _Stop("cancel")
        elapsed = self._clock() - state.started
        done = [c.elapsed_ms for c in result.candidates]
        est = max(0.25, sum(done) / len(done) / 1000.0 if done else 0.0)
        if len(result.candidates) >= cfg.max_steps or elapsed + est > cfg.max_duration_s:
            raise _Stop("budget")

    def _measure(
        self,
        state: _State,
        result: ProbeResult,
        phase: str,
        width: int,
        height: int,
        cancel: threading.Event,
        *,
        read_uia: bool = False,
        check_budget: bool = True,
    ) -> _Measure:
        """试一个尺寸：改尺寸 → 等重绘截图 → 算布局签名（可选读 UIA）。"""
        if check_budget:
            self._check_budget(state, result, cancel)
        elif cancel.is_set():
            raise _Stop("cancel")
        win = state.win
        requested = place_rect(win.rect, width, height, win.monitor.work_area)
        step_no = len(result.candidates) + 1
        if self._on_progress is not None:
            try:
                self._on_progress(step_no, self._config.max_steps, requested)
            except Exception:
                logger.exception("探测进度回调出错（忽略）")

        t0 = self._clock()
        actual = self._backend.set_rect(win.hwnd, requested)
        state.last_actual = actual
        image = self._backend.grab(win.hwnd, state.stable_ms, state.min_wait_ms)
        signals = self._backend.read_uia(win.hwnd, self._config.uia_timeout_s) if read_uia else None
        if cancel.is_set():
            raise _Stop("cancel")
        try:
            sig = self._analyze(image, win.monitor.dpi)
        except Exception:
            logger.exception("计算布局签名失败（按无截图处理）")
            sig = None
        stale_retry = False
        if not state.fixed_seps and _looks_stale(
            state.prev, sig, actual.width, scale_px(self._config.tolerance_px, 96)
        ):
            # 实测 Claude 第三轮：宽度变了，分隔线却和上一步一模一样——截到的是应用还没
            # 重新排版的旧画面。多等一会儿再截一次。
            stale_retry = True
            image = self._backend.grab(win.hwnd, state.stable_ms, self._config.stale_wait_ms)
            try:
                sig = self._analyze(image, win.monitor.dpi)
            except Exception:
                logger.exception("复截的布局签名失败（按无截图处理）")
                sig = None
            if _looks_stale(state.prev, sig, actual.width, scale_px(self._config.tolerance_px, 96)):
                # 多等了一会儿分隔线还是不动：可能这个应用的窗格本来就固定贴左（实测微信：
                # 图标栏 61 px + 会话列表 216 px），不是旧画面。连续两步都这样才认定（慢应用
                # 要三步：它重绘可能真的比 250 ms 慢，太早关掉检测会把旧画面当成“布局没变”，
                # 放过太窄的宽度，审核 S4）。认定后不再复截，省下每步 250 ms。
                state.stale_streak += 1
                slow = state.win.process_name.strip().lower() in self._config.slow_processes
                if state.stale_streak >= (3 if slow else 2):
                    state.fixed_seps = True
            else:
                state.stale_streak = 0
        state.prev = (actual.width, sig)

        if state.s0 is None and phase == "start":
            state.s0 = sig
        same = None
        breakdown = _describe(sig)
        if state.s0 is not None and sig is not None and phase != "start":
            same = self._same(state.s0, sig, win.monitor.dpi)
            breakdown["same_layout"] = 1.0 if same else 0.0
        if signals is not None and signals.v_view_pct is not None:
            breakdown["v_view_pct"] = float(signals.v_view_pct)
        if stale_retry:
            breakdown["stale_retry"] = 1.0
        cand = ProbeCandidate(
            phase=phase,
            requested=requested,
            actual=actual,
            score=NEG_INF if same is False else 0.0,
            breakdown=breakdown,
            elapsed_ms=(self._clock() - t0) * 1000.0,
        )
        result.candidates.append(cand)
        logger.info(
            "探测第 %d 步 [%s] 请求 %dx%d 实际 %dx%d 耗时 %.0f ms 签名 %s",
            step_no,
            phase,
            requested.width,
            requested.height,
            actual.width,
            actual.height,
            cand.elapsed_ms,
            breakdown,
        )
        return _Measure(actual=actual, sig=sig, image=image, signals=signals)

    def _apply_final(
        self,
        state: _State,
        result: ProbeResult,
        target: tuple[int, int],
        cancel: threading.Event,
    ) -> Rect | None:
        """把窗口设到最终尺寸；桌面应用再取一次签名确认没有掉档，掉档就退回起始宽度。"""
        win = state.win
        width, height = target
        final = place_rect(win.rect, width, height, win.monitor.work_area)
        if cancel.is_set():
            return None
        last = state.last_actual
        if (
            last is not None
            and (last.width, last.height) == (final.width, final.height)
            and (state.s0 is None or last.width in state.ok_widths)
        ):
            return last
        s0 = state.s0
        if s0 is None:
            actual = self._backend.set_rect(win.hwnd, final)
            state.last_actual = actual
            return actual
        # 复核在扫描时的高度上做：布局签名和高度有关（实测 Antigravity 改高度后列数从 7
        # 变成 4），换了高度再比会误判掉档。复核通过后再把高度设成最终值。
        scan_h = state.scan_height or height
        m = self._measure(state, result, "verify", width, scan_h, cancel, check_budget=False)
        if not self._keeps(state, m):
            # 掉档了：依次退到更宽的、扫描时亲自验证过的宽度（最多试两个），都不行才回起始宽度
            for w in [w for w in sorted(state.ok_widths) if w > m.actual.width][:2]:
                logger.warning("最终宽度 %d 布局和起始不同，退到已验证的 %d px", m.actual.width, w)
                m = self._measure(state, result, "verify", w, scan_h, cancel, check_budget=False)
                if self._keeps(state, m):
                    break
            else:
                back = state.ref_w or win.rect.width
                logger.warning("已验证的宽度也对不上，退回起始宽度 %d px", back)
                m = self._measure(state, result, "verify", back, scan_h, cancel, check_budget=False)
        if state.scroll and m.actual.width != width:
            # 退到了更宽的宽度：高度按新宽度重新算，才符合 r(W)（审核 S2）
            height = self._scroll_height(win, m.actual.width)
        if m.actual.height == height:
            return m.actual
        if cancel.is_set():
            raise _Stop("cancel")
        final = place_rect(win.rect, m.actual.width, height, win.monitor.work_area)
        actual = self._backend.set_rect(win.hwnd, final)
        state.last_actual = actual
        return actual

    def _keeps(self, state: _State, m: _Measure) -> bool:
        """这一步是否保住了起始布局；看起来变了就再截一次图确认，排除重绘到一半的瞬间。

        实测 Claude 桌面版：同一宽度两次读数可能不同（动画、光标、正在加载的内容）。
        误判“变了”只会让结果偏宽（安全），但会让二分停在错误的位置，所以多花一次截图确认。
        """
        if state.s0 is None or m.sig is None:
            return False
        dpi = state.win.monitor.dpi
        if self._same(state.s0, m.sig, dpi):
            state.ok_widths.add(m.actual.width)
            return True
        image = self._backend.grab(state.win.hwnd, state.stable_ms, 0)
        try:
            sig = self._analyze(image, dpi)
        except Exception:
            logger.exception("复核截图的布局签名失败")
            return False
        if sig is not None and self._same(state.s0, sig, dpi):
            logger.info("宽度 %d 第一次读数像是变了，复核后布局相同", m.actual.width)
            state.ok_widths.add(m.actual.width)
            return True
        return False


def _looks_stale(prev: tuple[int, Any] | None, sig: Any, width: int, tol: int) -> bool:
    """这一步的截图是不是“旧画面”：宽度明显变了，至少两条分隔线却分毫不差。

    两条以上的分隔线全都不动，说明连弹性窗格也没变——几乎只会发生在应用还没来得及
    重新排版的时候。（两条线都贴左的应用会被误判，代价只是多截一次图。）
    """
    if prev is None or sig is None:
        return False
    prev_w, prev_sig = prev
    seps = getattr(sig, "separators", None)
    prev_seps = getattr(prev_sig, "separators", None)
    if not seps or seps != prev_seps or len(seps) < 2:
        return False
    return abs(width - prev_w) > 2 * tol


def _saturation_width_from_points(pts: list[tuple[int, int]]) -> int:
    """从已排序的 ``(窗口宽, 内容宽)`` 序列中计算饱和宽度。"""
    if len(pts) < 2:
        return pts[-1][0] if pts else 0
    for (w1, c1), (w2, c2) in zip(pts, pts[1:], strict=False):
        if w2 > w1 and (c2 - c1) < 0.5 * (w2 - w1):
            return w1
    return pts[-1][0]


def _saturation_width(samples: list[tuple[int, Any]]) -> int:
    """同一档位的样本里，内容宽度不再增长的最窄窗口宽度（只做记录，供以后切换档位用）。

    样本 = (窗口宽, 签名)，签名带 ``content_width``。从窄往宽看，内容宽增长不到窗口宽
    增长的一半时，说明多出来的宽度主要变成了两侧空白。
    """
    pts = sorted((w, int(getattr(s, "content_width", 0))) for w, s in samples if s is not None)
    return _saturation_width_from_points(pts)


def build_envelope_from_probe(
    win: WindowInfo,
    result: ProbeResult,
    *,
    app_id: str | None = None,
    height_rule: HeightRule | None = None,
    now: float | None = None,
) -> SizeEnvelope:
    """从 ``TierProber`` 的扫描结果构造 ``MEASURED`` 尺寸包络（纯函数，不触碰窗口）。

    以探测结果中的不塌缩宽度（``result.best_rect.width`` 或扫描中保住布局的最窄宽度）作为
    第一档硬门槛，并结合扫描候选里的布局签名变化点与内容饱和宽度生成升序档位。

    Args:
        win: 探测时的窗口只读快照。
        result: ``TierProber.run`` 返回的完整探测结果。
        app_id: 可选覆盖应用标识；未提供时自动按进程名（浏览器附站点 ID）生成。
        height_rule: 可选覆盖高度规则；未提供时若存在 ``height`` 阶段则判为 ``FIXED``，
            否则判为 ``ASPECT``。
        now: 可选当前 Unix 时间戳（秒），单元测试可注入。

    Returns:
        来源为 ``EnvelopeSource.MEASURED`` 的不可变 ``SizeEnvelope``。
    """
    from wm.sites import site_title_rule

    if app_id is None:
        proc = win.process_name.strip().lower()
        if not proc:
            resolved_app_id = f"hwnd:{win.hwnd}"
        else:
            site_id = site_title_rule(proc, win.title)
            resolved_app_id = f"{proc}:{site_id}" if site_id else proc
    else:
        resolved_app_id = app_id

    dpi = win.monitor.dpi
    work_h = win.monitor.work_area.height
    sys_min_w, sys_min_h = win.min_size if win.min_size is not None else (0, 0)

    if height_rule is None:
        has_fixed_height = any(c.phase == "height" for c in result.candidates)
        resolved_rule = HeightRule.FIXED if has_fixed_height else HeightRule.ASPECT
    else:
        resolved_rule = height_rule

    ok_cands = [
        c
        for c in result.candidates
        if c.phase in ("start", "scan", "bisect", "verify")
        and (c.phase == "start" or c.breakdown.get("same_layout") == 1.0)
    ]

    if result.best_rect is not None and result.best_rect.width > 0:
        base_w = result.best_rect.width
    elif ok_cands:
        base_w = min(c.actual.width for c in ok_cands)
    else:
        base_w = max(1, win.rect.width)
    base_w = max(base_w, sys_min_w)

    # 提取起始布局的栏数用于第一档标签
    base_label = "min"
    for cand in ok_cands:
        panes_val = cand.breakdown.get("panes")
        if panes_val is not None and int(panes_val) >= 2:
            base_label = f"{int(panes_val)}栏"
            break

    # 计算饱和宽度：优先用扫描记录里的 content_width 曲线，无该字段时取已验证的最宽宽度
    cw_by_width: dict[int, int] = {}
    for cand in ok_cands:
        w = cand.actual.width
        if w < base_w:
            continue
        cw = cand.breakdown.get("content_width")
        if cw is not None:
            cw_int = int(cw)
            if w not in cw_by_width or cw_int > cw_by_width[w]:
                cw_by_width[w] = cw_int

    if len(cw_by_width) >= 2:
        sat_w = max(base_w, _saturation_width_from_points(sorted(cw_by_width.items())))
    elif ok_cands:
        sat_w = max(base_w, max(c.actual.width for c in ok_cands))
    else:
        sat_w = base_w

    # 收集 base_w 与 sat_w 之间的布局签名变化点（例如列数或栏数上升的宽度）
    tier_specs: list[tuple[int, str]] = [(base_w, base_label)]
    seen_widths: set[int] = {base_w}
    last_sig_key: tuple[int, int] | None = None
    for cand in sorted(ok_cands, key=lambda c: c.actual.width):
        w = cand.actual.width
        if w <= base_w or w >= sat_w or w in seen_widths:
            continue
        panes_raw = cand.breakdown.get("panes")
        cols_raw = cand.breakdown.get("columns")
        if panes_raw is None and cols_raw is None:
            continue
        sig_key = (int(panes_raw or 0), int(cols_raw or 0))
        if last_sig_key is not None and sig_key != last_sig_key:
            label = f"{sig_key[0]}栏" if sig_key[0] >= 2 else f"{sig_key[1]}列"
            tier_specs.append((w, label))
            seen_widths.add(w)
        last_sig_key = sig_key

    if sat_w > base_w and sat_w not in seen_widths:
        tier_specs.append((sat_w, "saturation"))

    floor_h = max(scale_px(480, dpi), sys_min_h)
    if work_h > 0:
        floor_h = min(floor_h, work_h)

    tiers: list[SizeTier] = []
    total = len(tier_specs)
    for idx, (width, label) in enumerate(tier_specs):
        quality = 1.0 if total == 1 else round(0.8 + 0.2 * (idx / (total - 1)), 4)
        if resolved_rule is HeightRule.FIXED:
            fixed_h = result.best_rect.height if result.best_rect is not None else win.rect.height
            fixed_h = max(1, fixed_h, sys_min_h)
            min_h, max_h = fixed_h, fixed_h
        else:
            min_h = floor_h
            max_h = max(min_h, work_h) if work_h > 0 else max(min_h, aspect_height(width, dpi, 0))
        tiers.append(
            SizeTier(
                width=width,
                min_height=min_h,
                max_height=max_h,
                label=label,
                quality=quality,
            )
        )

    if resolved_rule is HeightRule.FIXED:
        aspect_ratio = round(tiers[0].width / max(1, tiers[0].min_height), 4)
    else:
        aspect_ratio = round(harmonious_ratio(tiers[0].width / (max(dpi, 1) / 96.0)), 4)

    return SizeEnvelope(
        app_id=resolved_app_id,
        tiers=tuple(tiers),
        height_rule=resolved_rule,
        source=EnvelopeSource.MEASURED,
        min_size=(max(sys_min_w, tiers[0].width), max(sys_min_h, tiers[0].min_height)),
        saturation_width=tiers[-1].width,
        aspect_ratio=aspect_ratio,
        dpi=dpi,
        updated_at=time.time() if now is None else now,
    )


def _make_key(win: WindowInfo) -> Any:
    from wm.store import make_key

    return make_key(win)


# ---------------------------------------------------------------------------
# 命令行自测：uv run python -m wm.tier_probe --delay 3
# ---------------------------------------------------------------------------


def _cli_main(argv: list[str] | None = None) -> int:
    """3 秒后对前台窗口跑一次档位探测，打印每一步的布局签名。"""
    import argparse

    from wm import winapi

    parser = argparse.ArgumentParser(
        prog="python -m wm.tier_probe",
        description="档位探测自测：对前台窗口（或指定句柄）找布局断点并打印每一步",
    )
    parser.add_argument("--hwnd", help="目标窗口句柄（如 0x102A4）；不填则取前台窗口")
    parser.add_argument("--delay", type=float, default=3.0, help="开始前等待秒数，用来切换窗口")
    parser.add_argument("--restore", action="store_true", help="探测完把窗口还原到原尺寸")
    parser.add_argument("-v", "--verbose", action="store_true", help="打印详细日志")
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

    undo = winapi.UndoStack(max_steps=1)
    undo.push([win])
    print(
        f"目标: {win.process_name} | {win.class_name} | {win.title[:40]!r} | "
        f"原尺寸 {win.rect.width}x{win.rect.height} | 类型 {classify_window(win)}"
    )
    print("探测中……（按 Ctrl+C 取消，窗口会还原）")
    cancel = threading.Event()
    box: dict[str, Any] = {}

    def _worker() -> None:
        try:
            box["result"] = TierProber().run(win, cancel)
        except Exception as exc:
            box["error"] = exc

    thread = threading.Thread(target=_worker, name="tier-probe-cli", daemon=True)
    thread.start()
    try:
        while thread.is_alive():
            thread.join(0.1)
    except KeyboardInterrupt:
        cancel.set()
        thread.join(30)
    if "error" in box:
        print(f"探测出错（窗口已尝试还原）: {box['error']!r}")
        return 2
    if "result" not in box:
        print("探测线程 30 秒内没有结束，请检查窗口状态")
        return 3
    result: ProbeResult = box["result"]
    for i, c in enumerate(result.candidates, start=1):
        same = c.breakdown.get("same_layout")
        mark = "" if same is None else ("  布局相同" if same else "  布局变了")
        info = ", ".join(
            f"{k}={v:g}"
            for k, v in c.breakdown.items()
            if k in ("panes", "columns", "content_width") or k.startswith("sep")
        )
        print(
            f"{i:>2}. [{c.phase:<6}] {c.actual.width:>4}x{c.actual.height:<4} "
            f"{c.elapsed_ms:>4.0f} ms  {info}{mark}"
        )
    print(f"结果: {result.status} | 步数 {len(result.candidates)} | 耗时 {result.elapsed_s:.2f} s")
    if result.best_rect is not None:
        r = result.best_rect
        pct = area_reduction_pct(result.original_rect, r)
        print(f"最终: {r.width}x{r.height}（面积{'减少' if pct >= 0 else '增加'} {abs(pct):.0f}%）")
        if args.restore:
            undo.pop_and_restore()
            print("已还原到探测前状态")
    return 0


if __name__ == "__main__":
    import sys

    raise SystemExit(_cli_main(sys.argv[1:]))
