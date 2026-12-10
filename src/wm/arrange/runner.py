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
import sqlite3
import threading
import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass, replace
from typing import TYPE_CHECKING, Any

from wm.arrange._runner_optional import NullLearner as NullLearner
from wm.arrange._runner_optional import (
    _try_capture_window,
    _try_create_learner,
    _try_create_vlm_labeler,
    _VlmAssistedClassifier,
)
from wm.arrange._runner_request import RECENT_MOVE_WINDOW_S as RECENT_MOVE_WINDOW_S
from wm.arrange._runner_request import CollectedDesktop as CollectedDesktop
from wm.arrange._runner_request import RecentMoveTracker as RecentMoveTracker
from wm.arrange._runner_request import _snapshot_envelope_store
from wm.arrange._runner_request import build_arrange_request as build_arrange_request
from wm.arrange._runner_request import collect_arrange_windows as collect_arrange_windows
from wm.arrange._runner_request import is_fullscreen_window as is_fullscreen_window
from wm.arrange.apply import ApplyResult, Win32Backend, WindowBackend, apply_plan
from wm.classify import (
    WindowClassifier,
    compute_app_id,
)
from wm.observe.samples import ApplyContext
from wm.settings import Settings
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    LayoutCandidate,
    Rect,
    SlackStrategy,
    WindowInfo,
    WindowRole,
)

if TYPE_CHECKING:
    from wm.arrange.search import solve as solve  # noqa: F401
    from wm.envelope import EnvelopeProvider as EnvelopeProvider  # noqa: F401

logger = logging.getLogger(__name__)


def _is_lock_error(exc: BaseException) -> bool:
    """学习库被占用：SQLITE_BUSY/LOCKED（含扩展码）或等 Learner 锁超时。

    按结果码低 8 位判断而不是错误文本，避免把含 busy/locked 字样的无关错误误判。
    """
    from wm.learn import LearnerBusyError

    if isinstance(exc, LearnerBusyError):
        return True
    if not isinstance(exc, sqlite3.OperationalError):
        return False
    code = getattr(exc, "sqlite_errorcode", None)
    return code is not None and (code & 0xFF) in (sqlite3.SQLITE_BUSY, sqlite3.SQLITE_LOCKED)


PreviewConfirmFn = Callable[[LayoutCandidate], None]
PreviewCancelFn = Callable[[], None]
PreviewHandler = Callable[[ArrangePlan, ArrangeRequest, PreviewConfirmFn, PreviewCancelFn], None]


def _side_of(rect: Rect, work_area: Rect) -> str:
    """按窗口中心落在工作区的左/中/右三分之一计算侧边。"""
    cx = (rect.x + rect.width / 2 - work_area.x) / max(1, work_area.width)
    if cx < 1 / 3:
        return "left"
    if cx > 2 / 3:
        return "right"
    return "center"


def _try_default_preview_ui() -> PreviewHandler | None:
    """任务 38 合并后可自动发现其预览入口；未合并时返回 ``None``。"""
    try:
        from wm.ui import arrange_preview  # type: ignore[attr-defined]
    except ImportError:
        return None
    handler = getattr(arrange_preview, "show_arrange_preview", None)
    return handler if callable(handler) else None


@dataclass(frozen=True)
class ArrangePlanReady:
    """后台线程求解完成后的不可变载荷，经 Qt 信号传回主线程。"""

    plan: ArrangePlan
    request: ArrangeRequest
    elapsed_ms: float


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
        get_pid_fn: Callable[[int], int] | None = None,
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
        self._get_pid_fn = get_pid_fn
        self._get_normal_rect_fn = get_normal_rect_fn
        self._capture_fn = capture_fn
        self._injected_vlm = vlm_labeler
        self._owned_vlm: Any | None = None
        self._learner = learner
        self._owns_learner = learner is None
        self._backend = backend
        self._solver = solver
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

    def _get_solver(self) -> Callable[[ArrangeRequest], ArrangePlan]:
        if self._solver is None:
            from wm.arrange.search import solve

            self._solver = solve
        return self._solver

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
        plan = self._get_solver()(request)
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
            get_pid_fn=self._get_pid_fn,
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
        from wm.envelope import EnvelopeProvider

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

        def _on_confirm(
            chosen: LayoutCandidate, *, original: LayoutCandidate | None = None
        ) -> None:
            # 编辑候选沿用旧分项，不能拿它与原候选比较来训练权重。
            is_original = any(c is chosen for c in plan.candidates)
            skipped = [c for c in plan.candidates if c is not chosen] if is_original else []
            if original is None:
                original = next(
                    (
                        c
                        for c in plan.candidates
                        if replace(c, placements=chosen.placements) == chosen
                    ),
                    None,
                )
            old_rects = {p.hwnd: p.rect for p in original.placements} if original else {}
            edited = frozenset(
                p.hwnd
                for p in chosen.placements
                if p.hwnd in old_rects and p.rect != old_rects[p.hwnd]
            )
            self.apply_candidate(chosen, request, skipped=skipped, edited=edited)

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
        edited: frozenset[int] = frozenset(),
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
            result = apply_plan(
                candidate, request, backend=backend, re_solver=self._get_solver(), edited=edited
            )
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
            if count > 0 and result.undo_group_id is not None:
                self._notify(f"已排布 {count} 个窗口（按 Ctrl+Alt+Z 可整组撤销）")
            elif count > 0:
                self._notify(f"已排布 {count} 个窗口")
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
        """把用户确认的选择与最终生效矩形写入学习层（忽略一切异常，不影响主流程）。

        choice / 场景 / 侧边偏好三类写入彼此独立：任何一类失败只记 warning，
        不中止其余写入。
        """
        learner = self._ensure_learner()
        # 三类写回共用同一把 SQLite 锁：一旦遇到 locked/busy，再试只会让主线程多等
        # 一个 busy 超时，所以跳过其余阶段（逻辑错误则不影响其它阶段）。
        app_by_hwnd = {w.hwnd: compute_app_id(w.window) for w in request.windows}
        app_rects: dict[str, Rect] = {}
        for hwnd, rect in result.final_rects.items():
            app_id = app_by_hwnd.get(hwnd)
            if app_id:
                app_rects[app_id] = rect
        # 用回读/重解后的 final_rects 映射 app_id -> Rect 供场景记忆与侧边偏好使用
        app_ids = list(app_rects)

        def choice() -> None:
            if skipped and hasattr(learner, "record_choice"):
                learner.record_choice(chosen, list(skipped))

        def scene() -> None:
            if app_rects and hasattr(learner, "record_scene"):
                dpi = request.windows[0].window.monitor.dpi if request.windows else 96
                learner.record_scene(app_ids, request.work_area, dpi, app_rects)

        def side() -> None:
            if not (app_rects and hasattr(learner, "record_side")):
                return
            for app_id, rect in app_rects.items():
                try:
                    learner.record_side(app_id, _side_of(rect, request.work_area))
                except Exception as exc:
                    if _is_lock_error(exc):
                        raise
                    logger.warning("记录侧边偏好失败：%s（忽略）", app_id, exc_info=True)

        stages = (("选择学习", choice), ("场景布局", scene), ("侧边偏好", side))
        for index, (name, action) in enumerate(stages):
            try:
                action()
            except Exception as exc:
                if _is_lock_error(exc):
                    skipped_names = [n for n, _ in stages[index + 1 :]]
                    logger.warning(
                        "学习库被占用（%s阶段失败），跳过后续阶段 %s，涉及应用 %s",
                        name,
                        skipped_names,
                        app_ids,
                        exc_info=True,
                    )
                    return
                logger.warning("记录%s失败（忽略）", name, exc_info=True)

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
