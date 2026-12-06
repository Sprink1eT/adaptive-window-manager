"""日常观察服务：把事件来源、稳定性检测与样本构造串成后台流水线。

线程模型：

* 事件来源线程（WinEvent 钩子）只往 ``_hints`` 里丢 ``(hwnd, kind)``，立刻返回；
* 观察线程每 ``interval_s`` 秒（或被事件唤醒）取一次桌面状态，喂给 ``StabilityDetector``；
* 产出快照后，由 ``ObservationPipeline`` 在主线程拍包络快照、在工作线程构造请求并求解。

时间、桌面状态、来源都是注入的，所以整条流水线能在 Linux 上用假对象做单测。
任何一步失败只记日志，绝不影响主流程。
"""

from __future__ import annotations

import logging
import sys
import threading
import time
from collections.abc import Callable
from typing import Any, Protocol

from wm.observe.samples import ApplyContext, build_observation
from wm.observe.source import SourceEvent
from wm.observe.stability import (
    DesktopState,
    EventKind,
    Snapshot,
    StabilityDetector,
    WindowEvent,
)
from wm.observe.store import app_set_hash
from wm.types import ArrangeRequest

logger = logging.getLogger(__name__)

PAST_LIMIT = 50  # 判断“重复摆法”时回看的历史条数
_WAKE_MIN_GAP_S = 0.2  # 事件唤醒后至少隔这么久才处理，避免拖动时每帧都采样桌面


class LocationSource(Protocol):
    """窗口位置事件来源（``WinEventLocationSource`` 满足它）。"""

    def start(self, on_event: Callable[[int, SourceEvent], None]) -> None: ...

    def stop(self) -> None: ...


class ObserverService:
    """后台观察线程。``step`` 可在测试里手动驱动，不起线程。"""

    def __init__(
        self,
        *,
        desktop_provider: Callable[[], DesktopState | None],
        on_snapshot: Callable[[Snapshot], None],
        observing: Callable[[float], bool] = lambda _t: True,
        source: LocationSource | None = None,
        detector: StabilityDetector | None = None,
        clock: Callable[[], float] = time.time,
        interval_s: float = 0.5,
    ) -> None:
        self._desktop_provider = desktop_provider
        self._on_snapshot = on_snapshot
        self._observing = observing
        self._source = source
        self._detector = detector if detector is not None else StabilityDetector()
        self._clock = clock
        self._interval_s = interval_s
        self._lock = threading.Lock()
        self._hints: dict[int, SourceEvent] = {}
        self._wake = threading.Event()
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None

    @property
    def detector(self) -> StabilityDetector:
        return self._detector

    def set_self_moving(self, moving: bool) -> None:
        """本软件开始/结束应用排布。"""
        with self._lock:
            self._detector.set_self_moving(moving, self._clock())

    def on_source_event(self, hwnd: int, kind: SourceEvent) -> None:
        """来源线程回调：只记提示并唤醒观察线程。"""
        if kind is SourceEvent.POLL or not hwnd:
            self._wake.set()
            return
        with self._lock:
            # MOVESIZEEND 不能被随后的 LOCATION 覆盖掉
            if (
                self._hints.get(hwnd) is not SourceEvent.MOVESIZEEND
                or kind is SourceEvent.MOVESIZEEND
            ):
                self._hints[hwnd] = kind
        self._wake.set()

    # --- 一次处理 ---

    def step(self) -> Snapshot | None:
        """取桌面状态、喂事件、推进检测器；返回本次产出的快照（若有）。"""
        now = self._clock()
        with self._lock:
            hints, self._hints = self._hints, {}
            if not self._observing(now):
                self._detector.reset()
                return None
        desktop = self._desktop_provider()  # 可能较慢，不要持锁，免得阻塞事件来源线程
        if desktop is None:
            return None
        by_hwnd = {w.hwnd: w for w in desktop.windows}
        with self._lock:
            for hwnd, kind in hints.items():
                win = by_hwnd.get(hwnd)
                if win is None:
                    continue
                ek = (
                    EventKind.MOVESIZEEND if kind is SourceEvent.MOVESIZEEND else EventKind.LOCATION
                )
                self._detector.feed(WindowEvent(now, hwnd, win.app_id, win.rect, ek))
            snap = self._detector.tick(now, desktop)
        if snap is not None:
            try:
                self._on_snapshot(snap)
            except Exception:
                logger.exception("处理摆放快照失败（忽略）")
        return snap

    # --- 线程生命周期 ---

    def start(self) -> None:
        """启动观察线程与事件来源；重复调用无副作用。"""
        if self._thread is not None and self._thread.is_alive():
            return
        self._stop.clear()
        if self._source is not None:
            try:
                self._source.start(self.on_source_event)
            except Exception:
                logger.exception("启动窗口位置事件来源失败，仅靠定时轮询观察")
        self._thread = threading.Thread(target=self._run, name="wm-observe", daemon=True)
        self._thread.start()

    def stop(self) -> None:
        """停止线程与事件来源。"""
        self._stop.set()
        self._wake.set()
        if self._source is not None:
            try:
                self._source.stop()
            except Exception:
                logger.exception("停止窗口位置事件来源失败")
        thread = self._thread
        if thread is not None and thread.is_alive():
            thread.join(timeout=2.0)
        self._thread = None

    def _run(self) -> None:
        while not self._stop.is_set():
            woke = self._wake.wait(self._interval_s)
            self._wake.clear()
            if self._stop.is_set():
                break
            if woke:
                self._stop.wait(_WAKE_MIN_GAP_S)
            try:
                self.step()
            except Exception:
                logger.exception("日常观察一轮处理失败（忽略，下一轮继续）")


class ObservationPipeline:
    """快照 → 样本 → 学习器。所有外部能力都注入，便于单测。

    Args:
        learner: 需要 ``observing`` / ``recent_observations`` / ``record_observation``。
        build_request: 在工作线程里按真实桌面构造 ``ArrangeRequest``，参数为主线程拍好的包络快照。
        snapshot_envelopes: 必须在主线程调用（SQLite 连接不能跨线程）。
        get_context: 最近一次自动排布的上下文。
        dispatch_to_main: 把函数投递到主线程；``None`` 表示直接在当前线程调用（单测）。
        run_async: 启动后台任务；默认起守护线程，单测里可换成同步。
    """

    def __init__(
        self,
        *,
        learner: Any,
        build_request: Callable[[Any], ArrangeRequest | None],
        snapshot_envelopes: Callable[[], Any] = lambda: None,
        get_context: Callable[[], ApplyContext | None] = lambda: None,
        dispatch_to_main: Callable[[Callable[[], None]], None] | None = None,
        run_async: Callable[[Callable[[], None]], None] | None = None,
    ) -> None:
        self._learner = learner
        self._build_request = build_request
        self._snapshot_envelopes = snapshot_envelopes
        self._get_context = get_context
        self._dispatch = dispatch_to_main or (lambda fn: fn())
        self._run_async = run_async or _spawn_daemon
        self._busy = threading.Lock()

    def on_snapshot(self, snap: Snapshot) -> None:
        """观察线程回调：转到主线程拍快照，再在工作线程处理。"""
        self._dispatch(lambda: self._start(snap))

    def _start(self, snap: Snapshot) -> None:
        try:
            envelopes = self._snapshot_envelopes()
        except Exception:
            logger.exception("拍包络快照失败，放弃本次样本")
            return
        # 求解较慢，上一条还没处理完就丢弃新的：日常观察不需要每一次都学
        if not self._busy.acquire(blocking=False):
            return
        ctx = self._get_context()

        def _work() -> None:
            try:
                self.process(snap, envelopes, ctx)
            finally:
                self._busy.release()

        self._run_async(_work)

    def process(self, snap: Snapshot, envelopes: Any, ctx: ApplyContext | None) -> bool:
        """同步处理一个快照；返回是否产生了被采纳的样本。失败只记日志。"""
        try:
            if not self._learner.observing(snap.t):
                return False
            request = self._build_request(envelopes)
            if request is None:
                return False
            past = self._learner.recent_observations(PAST_LIMIT, app_set_hash(snap.app_ids))
            obs = build_observation(snap, request, ctx=ctx, past=past)
            if obs is None:
                return False
            return bool(self._learner.record_observation(obs, now=snap.t))
        except Exception:
            logger.exception("构造日常摆放样本失败（忽略）")
            return False


def _spawn_daemon(fn: Callable[[], None]) -> None:
    threading.Thread(target=fn, name="wm-observe-sample", daemon=True).start()


def start_observer(
    runner: Any,
    *,
    dispatch_to_main: Callable[[Callable[[], None]], None],
    desktop_provider: Callable[[], DesktopState | None] | None = None,
    source: LocationSource | None = None,
) -> ObserverService | None:
    """把观察服务接到 ``ArrangeRunner`` 上并后台启动；任何失败只记日志，返回 ``None``。

    ``runner`` 需要 ``learner`` / ``build_request_sync`` / ``snapshot_envelopes`` /
    ``last_apply`` / ``set_apply_state_handler``（``ArrangeRunner`` 全部具备）。
    """
    try:
        learner = runner.learner
        if not hasattr(learner, "record_observation"):
            logger.info("学习器不支持日常观察（NullLearner），不启动观察器")
            return None
        pipeline = ObservationPipeline(
            learner=learner,
            build_request=lambda env: runner.build_request_sync(
                envelope_store=env, for_observation=True
            ),
            snapshot_envelopes=runner.snapshot_envelopes,
            get_context=lambda: runner.last_apply,
            dispatch_to_main=dispatch_to_main,
        )
        if desktop_provider is None:
            if sys.platform != "win32":
                logger.info("非 Windows 平台，不启动日常摆放观察")
                return None
            from wm.observe.desktop import collect_desktop_state

            desktop_provider = collect_desktop_state
        if source is None:
            from wm.observe.source import WinEventLocationSource

            source = WinEventLocationSource()
        service = ObserverService(
            desktop_provider=desktop_provider,
            on_snapshot=pipeline.on_snapshot,
            observing=learner.observing,
            source=source,
        )
        runner.set_apply_state_handler(service.set_self_moving)
        service.start()
        logger.info("日常摆放观察已启动")
        return service
    except Exception:
        logger.exception("启动日常摆放观察失败（不影响主功能）")
        return None
