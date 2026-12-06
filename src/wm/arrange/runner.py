"""多窗口自动排布运行器（任务 39）：串联采集、分类/VLM、包络、求解、预览、应用与学习。

设计要点（为什么这样做）：
- 遵循 AGENTS.md 规则 5：窗口采集、VLM 打标签、包络查询与求解全部在工作线程执行，
  完成后通过 Qt 信号回到主线程展示预览并执行应用，不阻塞托盘与 UI。
- ``wm.vlm`` 与 ``wm.learn`` 采用延迟导入：缺失或关闭时自动退化为 ``WindowClassifier``
  与 ``NullLearner``，保证核心排布链路随时可用。
- 最大化窗口在构造 ``ArrangeRequest`` 前先用 ``GetWindowPlacement.rcNormalPosition``
  替换其矩形，避免兜底包络把窗口当成“必须占满整屏”而导致求解器跳过。
- 微信等 ``LOCAL_ONLY`` 隐私应用在代码层严格拦截：不截图、不调 VLM、不上云。
- 预览界面（任务 38）未合并前通过可注入的 ``preview_handler`` 占位回调解耦。
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, replace
from typing import Any

from wm.arrange.apply import ApplyResult, Win32Backend, WindowBackend, apply_plan
from wm.arrange.pipeline import LearnerSlot
from wm.arrange.search import solve
from wm.classify import (
    WindowClassifier,
    compute_app_id,
    compute_weight,
    is_local_only_process,
    refine_roles,
)
from wm.envelope import EnvelopeProvider
from wm.observe.samples import ApplyContext
from wm.settings import Settings
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWeights,
    ArrangeWindowInput,
    LayoutCandidate,
    PrivacyLevel,
    Rect,
    SlackStrategy,
    WindowInfo,
    WindowRole,
    WindowTraits,
)

logger = logging.getLogger(__name__)

# 用户手动移动/吸附后的保护窗口期（秒），对应方案原则 4
RECENT_MOVE_WINDOW_S: float = 30.0
# 矩形差异超过该像素视为用户手动调整过
_MOVE_DETECT_THRESHOLD_PX: int = 8

PreviewConfirmFn = Callable[[LayoutCandidate], None]
PreviewCancelFn = Callable[[], None]
PreviewHandler = Callable[[ArrangePlan, ArrangeRequest, PreviewConfirmFn, PreviewCancelFn], None]


class NullLearner:
    """无 ``wm.learn`` 或学习关闭时的空实现，满足 ``LearnerSlot`` 协议。"""

    def get_weights(self) -> ArrangeWeights:
        return ArrangeWeights()

    def get_associations(self, app_ids: Sequence[str]) -> dict[tuple[str, str], float]:
        del app_ids
        return {}

    def get_preferred_sides(self, app_ids: Sequence[str]) -> dict[str, str]:
        del app_ids
        return {}

    def get_scene_rects(
        self,
        app_ids: Sequence[str],
        work_area: Rect,
        dpi: int,
    ) -> dict[str, Rect]:
        del app_ids, work_area, dpi
        return {}

    def record_choice(self, chosen: LayoutCandidate, skipped: Sequence[LayoutCandidate]) -> None:
        del chosen, skipped

    def record_scene(
        self,
        app_ids: Sequence[str],
        work_area: Rect,
        dpi: int,
        rects: Mapping[str, Rect],
    ) -> None:
        del app_ids, work_area, dpi, rects

    def record_side(self, app_id: str, side: str) -> None:
        del app_id, side

    def close(self) -> None:
        pass


class RecentMoveTracker:
    """追踪用户近 30 秒内手动移动或 Win+方向键吸附过的窗口。

    对比本次快照与上一次记录的矩形：若某窗口既非本程序刚刚排布移动、位置/尺寸又发生
    明显变化，则记为手动调整并赋予 30 秒保护期（``recently_moved=True``）。
    """

    def __init__(
        self,
        *,
        window_s: float = RECENT_MOVE_WINDOW_S,
        clock: Callable[[], float] = time.time,
    ) -> None:
        self._window_s = window_s
        self._clock = clock
        self._last_rects: dict[int, Rect] = {}
        self._moved_at: dict[int, float] = {}

    def mark_moved(self, hwnd: int, now: float | None = None) -> None:
        """显式标记某窗口刚被用户手动移动/吸附。"""
        self._moved_at[hwnd] = self._clock() if now is None else now

    def record_applied(self, rects: Mapping[int, Rect]) -> None:
        """记录本程序刚刚应用的新矩形，避免把自动排布误判为用户手动移动。"""
        self._last_rects.update(rects)

    def observe(self, windows: Sequence[WindowInfo], now: float | None = None) -> set[int]:
        """更新当前窗口快照，返回处于近 30 秒保护期内的 ``hwnd`` 集合。"""
        ts = self._clock() if now is None else now
        recent: set[int] = set()
        for win in windows:
            prev = self._last_rects.get(win.hwnd)
            if prev is not None and _rect_changed(prev, win.rect):
                self._moved_at[win.hwnd] = ts
            self._last_rects[win.hwnd] = win.rect
            moved_ts = self._moved_at.get(win.hwnd)
            if moved_ts is not None and 0.0 <= ts - moved_ts <= self._window_s:
                recent.add(win.hwnd)
        return recent


def _rect_changed(a: Rect, b: Rect, tol: int = _MOVE_DETECT_THRESHOLD_PX) -> bool:
    """两个矩形四项中任意一项变化超过阈值视为已移动/缩放。"""
    return (
        abs(a.x - b.x) > tol
        or abs(a.y - b.y) > tol
        or abs(a.width - b.width) > tol
        or abs(a.height - b.height) > tol
    )


def _side_of(rect: Rect, work_area: Rect) -> str:
    """按窗口中心落在工作区的左/中/右三分之一计算侧边。"""
    cx = (rect.x + rect.width / 2 - work_area.x) / max(1, work_area.width)
    if cx < 1 / 3:
        return "left"
    if cx > 2 / 3:
        return "right"
    return "center"


def is_fullscreen_window(win: WindowInfo, *, is_maximized: bool = False) -> bool:
    """判断窗口是否全屏覆盖整个显示器（排除普通最大化窗口）。"""
    if is_maximized:
        return False
    res_w, res_h = win.monitor.resolution
    if res_w <= 0 or res_h <= 0:
        return False
    return win.rect.width >= res_w and win.rect.height >= res_h


@dataclass(frozen=True)
class CollectedDesktop:
    """过滤与最大化还原预处理后的桌面窗口集合。"""

    work_area: Rect
    windows: tuple[WindowInfo, ...]
    obstacles: tuple[Rect, ...]
    foreground_hwnd: int | None
    maximized_hwnds: tuple[int, ...] = ()


def collect_arrange_windows(
    raw_windows: Sequence[WindowInfo],
    *,
    foreground_hwnd: int | None = None,
    is_minimized_fn: Callable[[int], bool] | None = None,
    is_maximized_fn: Callable[[int], bool] | None = None,
    is_topmost_fn: Callable[[int], bool] | None = None,
    is_noactivate_fn: Callable[[int], bool] | None = None,
    is_elevated_fn: Callable[[int], bool] | None = None,
    get_normal_rect_fn: Callable[[int], Rect | None] | None = None,
) -> CollectedDesktop | None:
    """按任务 39 规则过滤可见窗口，并把最大化窗口替换为还原态矩形。

    过滤规则：
    - 最小化、置顶悬浮、不可激活、全屏窗口不参与排布；
    - 提权窗口不参与移动，但作为 ``obstacles`` 传入求解器；
    - 仅排布目标显示器（前台窗口所在屏，缺省取第一个合格窗口所在屏）上的窗口；
    - 最大化窗口通过 ``get_normal_rect_fn``（``GetWindowPlacement.rcNormalPosition``）
      还原尺寸后再建请求，避免被求解器跳过。
    """
    is_min = is_minimized_fn or (lambda _h: False)
    is_max = is_maximized_fn or (lambda _h: False)
    is_top = is_topmost_fn or (lambda _h: False)
    is_noact = is_noactivate_fn or (lambda _h: False)
    is_elev = is_elevated_fn or (lambda _h: False)
    get_normal = get_normal_rect_fn or (lambda _h: None)

    target_monitor_handle: int | None = None
    target_work_area: Rect | None = None
    if foreground_hwnd is not None:
        for win in raw_windows:
            if win.hwnd == foreground_hwnd and win.monitor.work_area.width > 0:
                target_monitor_handle = win.monitor.handle
                target_work_area = win.monitor.work_area
                break

    eligible: list[WindowInfo] = []
    obstacles: list[Rect] = []
    maximized_hwnds: list[int] = []

    for win in raw_windows:
        if win.rect.width <= 0 or win.rect.height <= 0:
            continue
        if is_min(win.hwnd) or is_top(win.hwnd) or is_noact(win.hwnd):
            continue
        maximized = is_max(win.hwnd)
        if is_fullscreen_window(win, is_maximized=maximized):
            continue

        if target_monitor_handle is None:
            if win.monitor.work_area.width <= 0 or win.monitor.work_area.height <= 0:
                continue
            target_monitor_handle = win.monitor.handle
            target_work_area = win.monitor.work_area
        elif win.monitor.handle != target_monitor_handle:
            continue

        if is_elev(win.hwnd):
            obstacles.append(win.rect)
            continue

        prepared = win
        if maximized:
            maximized_hwnds.append(win.hwnd)
            normal_rect = get_normal(win.hwnd)
            if normal_rect is not None and normal_rect.width > 0 and normal_rect.height > 0:
                prepared = replace(win, rect=normal_rect)
        eligible.append(prepared)

    if target_work_area is None:
        return None

    return CollectedDesktop(
        work_area=target_work_area,
        windows=tuple(eligible),
        obstacles=tuple(obstacles),
        foreground_hwnd=foreground_hwnd,
        maximized_hwnds=tuple(maximized_hwnds),
    )


class _VlmAssistedClassifier:
    """结合 ``WindowClassifier`` 与可选 ``VlmLabeler`` 的分类包装器。

    隐私硬闸门：任何匹配内置 ``LOCAL_ONLY`` 或用户配置 ``local_only_apps`` 的窗口
    都强制标记 ``PrivacyLevel.LOCAL_ONLY``，绝不触发截图与 VLM 调用。
    """

    def __init__(
        self,
        classifier: WindowClassifier,
        *,
        vlm_labeler: Any | None = None,
        vlm_enabled: bool = False,
        capture_fn: Callable[[int], Any] | None = None,
        local_only_apps: Sequence[str] = (),
    ) -> None:
        self._classifier = classifier
        self._vlm_labeler = vlm_labeler
        self._vlm_enabled = vlm_enabled
        self._capture_fn = capture_fn
        self._local_only = frozenset(p.strip().lower() for p in local_only_apps if p.strip())

    def classify(self, window: WindowInfo) -> WindowTraits:
        proc = window.process_name.strip().lower()
        base = self._classifier.classify(window)
        is_private = (
            base.privacy is PrivacyLevel.LOCAL_ONLY
            or is_local_only_process(proc)
            or proc in self._local_only
        )
        if is_private:
            if base.privacy is not PrivacyLevel.LOCAL_ONLY:
                return replace(base, privacy=PrivacyLevel.LOCAL_ONLY)
            return base

        # 仅在规则未命中（fallback）且开启 VLM 时尝试截图打标签
        if (
            self._vlm_enabled
            and self._vlm_labeler is not None
            and self._capture_fn is not None
            and base.source == "fallback"
        ):
            try:
                image = self._capture_fn(window.hwnd)
                if image is not None:
                    layout_sig = f"{window.rect.width}x{window.rect.height}@{window.monitor.dpi}"
                    labeled = self._vlm_labeler.label(window, image, layout_sig)
                    if isinstance(labeled, WindowTraits):
                        return labeled
            except Exception:
                logger.exception("VLM 辅助打标签失败，退回规则兜底 (hwnd=0x%X)", window.hwnd)

        return base


def _try_create_vlm_labeler(settings: Settings) -> Any | None:
    """延迟导入 ``wm.vlm``；未安装或不可用时返回 ``None``。"""
    if not settings.vlm_enabled:
        return None
    try:
        from wm.vlm import VlmConfig, VlmLabeler
    except ImportError:
        logger.info("wm.vlm 未安装，跳过 VLM 打标签")
        return None
    try:
        cfg = VlmConfig(allow_cloud=settings.vlm_allow_cloud)
        return VlmLabeler(cfg)
    except Exception:
        logger.exception("初始化 VlmLabeler 失败，退回纯规则分类")
        return None


def _try_create_learner() -> Any:
    """延迟导入 ``wm.learn``；不可用时退回 ``NullLearner``。"""
    try:
        from wm.learn import Learner
    except ImportError:
        logger.info("wm.learn 未安装，退回 NullLearner")
        return NullLearner()
    try:
        return Learner()
    except Exception:
        logger.exception("初始化 Learner 失败，退回 NullLearner")
        return NullLearner()


def _try_capture_window(hwnd: int) -> Any | None:
    """延迟导入 ``wm.capture`` 截取单个窗口；失败返回 ``None``。"""
    try:
        from wm.capture import capture_window
    except ImportError:
        return None
    try:
        return capture_window(hwnd)
    except Exception:
        logger.debug("窗口截图失败 (hwnd=0x%X)，跳过 VLM", hwnd)
        return None


def _try_default_preview_ui() -> PreviewHandler | None:
    """任务 38 合并后可自动发现其预览入口；未合并时返回 ``None``。"""
    try:
        from wm.ui import arrange_preview  # type: ignore[attr-defined]
    except ImportError:
        return None
    handler = getattr(arrange_preview, "show_arrange_preview", None)
    return handler if callable(handler) else None


def build_arrange_request(
    desktop: CollectedDesktop,
    *,
    classifier: Any,
    envelope_provider: EnvelopeProvider,
    learner: LearnerSlot,
    slack_strategy: SlackStrategy = SlackStrategy.COMPACT_CENTER,
    previous_rects: Mapping[int, Rect] | None = None,
    recently_moved: set[int] | None = None,
    previous_primary_hwnd: int | None = None,
    foreground_duration_s: float = 0.0,
) -> ArrangeRequest:
    """根据预处理后的桌面窗口快照组装求解器 ``ArrangeRequest``。"""
    traits_by_hwnd: dict[int, WindowTraits] = {}
    active_windows: list[WindowInfo] = []
    merged_obstacles: list[Rect] = list(desktop.obstacles)

    for win in desktop.windows:
        traits = classifier.classify(win)
        if traits.role_hint is WindowRole.EXCLUDED:
            merged_obstacles.append(win.rect)
            continue
        traits_by_hwnd[win.hwnd] = traits
        active_windows.append(win)

    roles = refine_roles(
        traits_by_hwnd,
        foreground_hwnd=desktop.foreground_hwnd,
        foreground_duration_s=foreground_duration_s,
        previous_primary_hwnd=previous_primary_hwnd,
    )

    recent_set = recently_moved or set()
    window_inputs: list[ArrangeWindowInput] = []
    total = max(1, len(active_windows))
    for idx, win in enumerate(active_windows):
        traits = traits_by_hwnd[win.hwnd]
        role = roles.get(win.hwnd, traits.role_hint)
        envelope = envelope_provider.get_envelope(win, traits)
        # 按 Z 序靠前程度估算近度（Z 序第一接近 1.0，末尾接近 0.0）
        recency = 1.0 - (idx / total)
        weight = compute_weight(role, focus_share=0.0, recency=recency)
        window_inputs.append(
            ArrangeWindowInput(
                window=win,
                traits=traits,
                envelope=envelope,
                role=role,
                weight=weight,
                current_rect=win.rect,
                recently_moved=win.hwnd in recent_set,
            )
        )

    app_ids = [item.app_id for item in window_inputs]
    dpi = active_windows[0].monitor.dpi if active_windows else 96
    weights = learner.get_weights()
    associations = learner.get_associations(app_ids)
    preferred_sides = learner.get_preferred_sides(app_ids)
    scene_rects = learner.get_scene_rects(app_ids, desktop.work_area, dpi)

    return ArrangeRequest(
        work_area=desktop.work_area,
        windows=tuple(window_inputs),
        obstacles=tuple(merged_obstacles),
        associations=associations,
        weights=weights,
        slack_strategy=slack_strategy,
        previous_rects=dict(previous_rects) if previous_rects is not None else {},
        preferred_sides=preferred_sides,
        scene_rects=scene_rects,
    )


@dataclass(frozen=True)
class ArrangePlanReady:
    """后台线程求解完成后的不可变载荷，经 Qt 信号传回主线程。"""

    plan: ArrangePlan
    request: ArrangeRequest
    elapsed_ms: float


class _SnapshotEnvelopeStore:
    """线程安全的只读包络缓存快照（避免在工作线程直接访问主线程的 SQLite 连接）。"""

    def __init__(self, items: Mapping[str, Any]) -> None:
        self._items = dict(items)

    def get_envelope(self, app_id: str) -> Any | None:
        return self._items.get(app_id)


def _snapshot_envelope_store(store: Any | None) -> Any | None:
    """在主线程把 ``ProfileStore`` 中的包络缓存拍成只读内存快照。"""
    if store is None:
        return None
    list_fn = getattr(store, "list_envelopes", None)
    if callable(list_fn):
        return _SnapshotEnvelopeStore({env.app_id: env for env in list_fn()})
    return store


class ArrangeRunner:
    """能力 B 端到端运行器：后台线程采集与求解，主线程预览、应用与学习。

    纯 Python 实现（不直接导入 PySide6 或 ``wm.winapi``）：由调用方（如 ``wm.app``）
    注入 ``dispatch_to_main``（Qt 信号桥）与窗口查询钩子，既满足 AGENTS.md 规则 5，
    又保持 ``wm.arrange`` 核心包零 Qt/Win32 依赖。
    """

    def __init__(
        self,
        *,
        settings_getter: Callable[[], Settings],
        store: Any | None = None,
        undo_stack: Any | None = None,
        notify: Callable[[str], None] | None = None,
        dispatch_to_main: Callable[[Callable[[], None]], None] | None = None,
        list_windows_fn: Callable[[], Sequence[WindowInfo]] | None = None,
        get_foreground_fn: Callable[[], WindowInfo | None] | None = None,
        is_minimized_fn: Callable[[int], bool] | None = None,
        is_maximized_fn: Callable[[int], bool] | None = None,
        is_topmost_fn: Callable[[int], bool] | None = None,
        is_noactivate_fn: Callable[[int], bool] | None = None,
        is_elevated_fn: Callable[[int], bool] | None = None,
        get_normal_rect_fn: Callable[[int], Rect | None] | None = None,
        capture_fn: Callable[[int], Any] | None = None,
        vlm_labeler: Any | None = None,
        learner: Any | None = None,
        backend: WindowBackend | None = None,
        solver: Callable[[ArrangeRequest], ArrangePlan] | None = None,
        preview_handler: PreviewHandler | None = None,
        on_applied: Callable[[ApplyResult, LayoutCandidate], None] | None = None,
        on_apply_state: Callable[[bool], None] | None = None,
        clock: Callable[[], float] = time.time,
    ) -> None:
        self._settings_getter = settings_getter
        self._store = store
        self._undo_stack = undo_stack
        self._notify = notify or (lambda _msg: None)
        self._dispatch_to_main = dispatch_to_main or (lambda fn: fn())
        self._list_windows_fn = list_windows_fn
        self._get_foreground_fn = get_foreground_fn
        self._is_minimized_fn = is_minimized_fn
        self._is_maximized_fn = is_maximized_fn
        self._is_topmost_fn = is_topmost_fn
        self._is_noactivate_fn = is_noactivate_fn
        self._is_elevated_fn = is_elevated_fn
        self._get_normal_rect_fn = get_normal_rect_fn
        self._capture_fn = capture_fn
        self._injected_vlm = vlm_labeler
        self._owned_vlm: Any | None = None
        self._learner = learner
        self._owns_learner = learner is None
        self._backend = backend
        self._solver = solver if solver is not None else solve
        self._preview_handler = preview_handler
        self._on_applied = on_applied
        self._clock = clock

        self._busy = False
        self._closed = False
        self._worker: threading.Thread | None = None
        self._previous_rects: dict[int, Rect] = {}
        self._previous_primary_hwnd: int | None = None
        self._recent_moves = RecentMoveTracker(clock=clock)
        self._last_result: ApplyResult | None = None
        self._last_apply: ApplyContext | None = None
        self._on_apply_state = on_apply_state

    @property
    def busy(self) -> bool:
        """后台是否正在采集或求解。"""
        return self._busy

    @property
    def previous_rects(self) -> dict[int, Rect]:
        """最近一次成功排布后的窗口矩形映射（只读副本）。"""
        return dict(self._previous_rects)

    @property
    def last_result(self) -> ApplyResult | None:
        """最近一次 ``apply_plan`` 的执行结果。"""
        return self._last_result

    def set_preview_handler(self, handler: PreviewHandler | None) -> None:
        """注入或替换预览界面回调（供任务 38 接入）。"""
        self._preview_handler = handler

    def set_apply_state_handler(self, handler: Callable[[bool], None] | None) -> None:
        """注入“正在应用排布/应用结束”回调（日常观察用它忽略我们自己造成的位移）。"""
        self._on_apply_state = handler

    def mark_window_moved(self, hwnd: int) -> None:
        """外部通知某窗口被用户手动移动/吸附，记入 30 秒保护期。"""
        self._recent_moves.mark_moved(hwnd)

    def _notify_apply_state(self, applying: bool) -> None:
        if self._on_apply_state is None:
            return
        try:
            self._on_apply_state(applying)
        except Exception:
            logger.exception("通知观察器排布状态失败（忽略）")

    def _ensure_learner(self) -> Any:
        if self._learner is None:
            self._learner = _try_create_learner()
            self._owns_learner = True
        return self._learner

    def _ensure_vlm(self, settings: Settings) -> Any | None:
        if self._injected_vlm is not None:
            return self._injected_vlm if settings.vlm_enabled else None
        if not settings.vlm_enabled:
            return None
        if self._owned_vlm is None:
            self._owned_vlm = _try_create_vlm_labeler(settings)
        return self._owned_vlm

    def _resolve_winapi_hooks(
        self,
    ) -> tuple[
        Callable[[], Sequence[WindowInfo]],
        Callable[[], WindowInfo | None],
        Callable[[int], bool],
        Callable[[int], bool],
        Callable[[int], bool],
        Callable[[int], bool],
        Callable[[int], Rect | None],
    ]:
        return (
            self._list_windows_fn or (lambda: ()),
            self._get_foreground_fn or (lambda: None),
            self._is_minimized_fn or (lambda _h: False),
            self._is_maximized_fn or (lambda _h: False),
            self._is_topmost_fn or (lambda _h: False),
            self._is_noactivate_fn or (lambda _h: False),
            self._get_normal_rect_fn or (lambda _h: None),
        )

    def plan_sync(self, *, envelope_store: Any | None = None) -> ArrangePlanReady | None:
        """同步执行一次“采集 → 分类/VLM → 包络 → 求解”（供工作线程与单测调用）。"""
        started = time.perf_counter()
        request = self.build_request_sync(envelope_store=envelope_store)
        if request is None:
            return None
        plan = self._solver(request)
        elapsed_ms = (time.perf_counter() - started) * 1000.0
        return ArrangePlanReady(plan=plan, request=request, elapsed_ms=elapsed_ms)

    def snapshot_envelopes(self) -> Any | None:
        """在主线程拍包络缓存快照，供后台线程构造请求（SQLite 连接不能跨线程）。"""
        return _snapshot_envelope_store(self._store)

    @property
    def learner(self) -> Any:
        """本运行器使用的学习器（必要时创建），与日常观察共用同一份权重。"""
        return self._ensure_learner()

    @property
    def last_apply(self) -> ApplyContext | None:
        """最近一次自动排布的“排布前/后矩形”，供日常观察判断用户是在纠正还是撤销。"""
        return self._last_apply

    def build_request_sync(
        self, *, envelope_store: Any | None = None, for_observation: bool = False
    ) -> ArrangeRequest | None:
        """采集当前桌面并构造求解请求（不求解）；没有可排布窗口返回 ``None``。

        ``for_observation=True`` 给日常观察用：不改动“最近手动移动”追踪状态，
        也不触发 VLM（不截图、不联网）——观察是后台静默行为，不能有可见副作用。
        """
        settings = self._settings_getter()
        (
            list_windows,
            get_foreground,
            is_minimized,
            is_maximized,
            is_topmost,
            is_noactivate,
            get_normal_rect,
        ) = self._resolve_winapi_hooks()

        raw_windows = list(list_windows())
        fg = get_foreground()
        fg_hwnd = fg.hwnd if fg is not None else None

        desktop = collect_arrange_windows(
            raw_windows,
            foreground_hwnd=fg_hwnd,
            is_minimized_fn=is_minimized,
            is_maximized_fn=is_maximized,
            is_topmost_fn=is_topmost,
            is_noactivate_fn=is_noactivate,
            is_elevated_fn=self._is_elevated_fn,
            get_normal_rect_fn=get_normal_rect,
        )
        if desktop is None or not desktop.windows:
            return None

        recent = set() if for_observation else self._recent_moves.observe(desktop.windows)
        vlm_labeler = None if for_observation else self._ensure_vlm(settings)
        cache_lookup = (
            vlm_labeler.as_cache_lookup()
            if vlm_labeler is not None and hasattr(vlm_labeler, "as_cache_lookup")
            else None
        )
        base_classifier = WindowClassifier(vlm_cache_lookup=cache_lookup)
        capture_fn = self._capture_fn if self._capture_fn is not None else _try_capture_window
        classifier = _VlmAssistedClassifier(
            base_classifier,
            vlm_labeler=vlm_labeler,
            vlm_enabled=settings.vlm_enabled and not for_observation,
            capture_fn=capture_fn,
            local_only_apps=settings.local_only_apps,
        )
        active_store = envelope_store if envelope_store is not None else self._store
        envelope_provider = EnvelopeProvider(store=active_store)
        learner = self._ensure_learner()
        slack = (
            SlackStrategy.FILL
            if settings.arrange_slack_strategy == "fill"
            else SlackStrategy.COMPACT_CENTER
        )

        request = build_arrange_request(
            desktop,
            classifier=classifier,
            envelope_provider=envelope_provider,
            learner=learner,
            slack_strategy=slack,
            previous_rects=self._previous_rects,
            recently_moved=recent,
            previous_primary_hwnd=self._previous_primary_hwnd,
        )
        return request if request.windows else None

    def start(self) -> bool:
        """在后台线程启动一次多窗口排布规划；忙碌或能力 B 关闭时返回 ``False``。"""
        if self._closed or self._busy:
            return False
        settings = self._settings_getter()
        if not settings.arrange_enabled:
            logger.info("能力 B 已关闭，忽略本次多窗口排布请求")
            return False

        self._busy = True
        # 在主线程拍包络缓存快照，工作线程绝不跨线程访问主线程创建的 SQLite 连接
        envelope_snapshot = _snapshot_envelope_store(self._store)

        def _worker() -> None:
            try:
                ready = self.plan_sync(envelope_store=envelope_snapshot)
            except Exception as exc:
                logger.exception("后台多窗口排布求解失败")
                if not self._closed:
                    msg = f"排布计算失败：{exc}"
                    self._dispatch_to_main(lambda: self._handle_plan_failed(msg))
                return
            if not self._closed:
                self._dispatch_to_main(lambda: self._handle_plan_ready(ready))

        thread = threading.Thread(target=_worker, name="wm-arrange-worker", daemon=True)
        self._worker = thread
        thread.start()
        return True

    def _handle_plan_failed(self, message: str) -> None:
        self._busy = False
        self._notify(message)

    def _handle_plan_ready(self, payload: object) -> None:
        self._busy = False
        if self._closed:
            return
        if not isinstance(payload, ArrangePlanReady) or not payload.plan.candidates:
            self._notify("当前桌面没有可排布的窗口")
            return

        plan = payload.plan
        request = payload.request
        settings = self._settings_getter()
        logger.info(
            "多窗口排布求解完成: %d 个窗口, %d 个候选, 耗时 %.1f ms",
            len(request.windows),
            len(plan.candidates),
            payload.elapsed_ms,
        )

        def _on_confirm(chosen: LayoutCandidate) -> None:
            skipped = [c for c in plan.candidates if c is not chosen]
            self.apply_candidate(chosen, request, skipped=skipped)

        def _on_cancel() -> None:
            logger.info("用户取消了多窗口排布预览")

        if settings.arrange_auto:
            _on_confirm(plan.candidates[0])
            return

        handler = self._preview_handler or _try_default_preview_ui()
        if handler is not None:
            handler(plan, request, _on_confirm, _on_cancel)
            return

        # 任务 38 预览浮层合并前的占位路径：默认确认排名第一的候选并应用
        _on_confirm(plan.candidates[0])

    def apply_candidate(
        self,
        candidate: LayoutCandidate,
        request: ArrangeRequest,
        *,
        skipped: Sequence[LayoutCandidate] = (),
    ) -> ApplyResult:
        """在主线程执行 ``apply_plan``，保存最终矩形并记录学习反馈。"""
        backend: WindowBackend = (
            self._backend
            if self._backend is not None
            else Win32Backend(undo_stack=self._undo_stack)
        )
        # 通知日常观察：接下来的窗口位移是我们自己造成的，不是用户的摆放行为
        self._notify_apply_state(True)
        try:
            result = apply_plan(candidate, request, backend=backend, re_solver=self._solver)
        finally:
            self._notify_apply_state(False)
        self._last_result = result
        if result.final_rects:
            self._last_apply = ApplyContext(
                applied_at=self._clock(),
                before_rects={w.hwnd: w.current_rect for w in request.windows},
                after_rects=dict(result.final_rects),
            )

        # 无位移时 apply_plan 会丢弃撤销记录（undo_group_id 为 None），但有 final_rects，仍属成功；
        # 整组回滚时 final_rects 为空。
        if result.undo_group_id is not None or result.final_rects:
            if result.final_rects:
                self._previous_rects = dict(result.final_rects)
                self._recent_moves.record_applied(result.final_rects)
            # 更新最近一次的主角句柄
            for placement in candidate.placements:
                if placement.role is WindowRole.PRIMARY and not placement.unplaced:
                    self._previous_primary_hwnd = placement.hwnd
                    break
            self._record_learning(candidate, request, result, skipped=skipped)

            count = len(result.applied_hwnds)
            if count > 0:
                self._notify(f"已排布 {count} 个窗口（按 Ctrl+Alt+Z 可整组撤销）")
            elif result.failed_hwnds:
                self._notify("部分窗口无权限调整，已尽量保持原位")
            else:
                self._notify("当前窗口位置已是最优排布")
        else:
            self._notify("多窗口排布失败，已自动还原所有窗口")

        if self._on_applied is not None:
            self._on_applied(result, candidate)
        return result

    def _record_learning(
        self,
        chosen: LayoutCandidate,
        request: ArrangeRequest,
        result: ApplyResult,
        *,
        skipped: Sequence[LayoutCandidate],
    ) -> None:
        """把用户确认的选择与最终生效矩形写入学习层（忽略一切异常，不影响主流程）。"""
        learner = self._ensure_learner()
        try:
            if skipped and hasattr(learner, "record_choice"):
                learner.record_choice(chosen, list(skipped))

            # 用回读/重解后的 final_rects 映射 app_id -> Rect 供场景记忆与侧边偏好使用
            app_by_hwnd = {w.hwnd: compute_app_id(w.window) for w in request.windows}
            app_rects: dict[str, Rect] = {}
            for hwnd, rect in result.final_rects.items():
                app_id = app_by_hwnd.get(hwnd)
                if app_id:
                    app_rects[app_id] = rect

            if app_rects and hasattr(learner, "record_scene"):
                dpi = request.windows[0].window.monitor.dpi if request.windows else 96
                learner.record_scene(list(app_rects), request.work_area, dpi, app_rects)
            if app_rects and hasattr(learner, "record_side"):
                for app_id, rect in app_rects.items():
                    learner.record_side(app_id, _side_of(rect, request.work_area))
        except Exception:
            logger.exception("记录学习层反馈失败（忽略）")

    def shutdown(self) -> None:
        """清理后台状态并关闭自持的学习器与 VLM 缓存连接。"""
        self._closed = True
        worker = self._worker
        if worker is not None and worker.is_alive():
            worker.join(timeout=1.5)
        self._worker = None
        if self._owns_learner and self._learner is not None and hasattr(self._learner, "close"):
            try:
                self._learner.close()
            except Exception:
                logger.exception("关闭学习器失败")
        if self._owned_vlm is not None and hasattr(self._owned_vlm, "close"):
            try:
                self._owned_vlm.close()
            except Exception:
                logger.exception("关闭 VLM 缓存失败")
