"""在工作线程里运行 ``Prober.run``，用 Qt 信号把进度与结果送回主线程。

为什么要这么绕：探测要几秒钟，放在主线程会让托盘、热键、浮层全部卡住
（AGENTS.md 规则 5）。但 Qt 的界面对象只能在主线程里操作，所以工作线程不能直接
刷新浮层，只能“发消息”。

线程之间传话的做法：

1. 工作线程向 ``_WorkerBridge`` 发信号；
2. ``_WorkerBridge`` 的信号用 ``Qt.QueuedConnection`` 连到 ``ProbeRunner`` 的槽函数。
   ``ProbeRunner`` 是在主线程创建的 QObject，排队连接会把调用放进主线程的事件队列；
3. ``ProbeRunner`` 在主线程里再把公开信号 ``progress`` / ``finished`` / ``failed`` 发出去，
   ``ProbeFlow`` 收到时已经身处主线程，可以放心操作界面和 SQLite。
"""

from __future__ import annotations

import ctypes
import logging
import sys
import threading
from collections.abc import Callable
from typing import TYPE_CHECKING, Protocol

from PySide6.QtCore import QObject, Qt, Signal, Slot

from wm.settings import Settings
from wm.types import Rect, WindowInfo

if TYPE_CHECKING:
    from wm.prober import ProbeResult, ProgressCallback

logger = logging.getLogger(__name__)


class _ConfigLike(Protocol):
    """只用到配置里的步数上限（``ProbeConfig`` 和 ``TierConfig`` 都有）。"""

    @property
    def max_steps(self) -> int: ...


class ProberLike(Protocol):
    """``ProbeRunner`` 需要的最小 Prober 接口（单元测试可用假对象）。"""

    @property
    def config(self) -> _ConfigLike: ...

    def run(self, win: WindowInfo, cancel: threading.Event) -> ProbeResult: ...


# 工厂函数：接收进度回调，返回一个 Prober。每次探测新建一个，避免状态残留。
ProberFactory = Callable[["ProgressCallback"], ProberLike]


def default_prober_factory(on_progress: ProgressCallback) -> ProberLike:
    """创建真实的探测器：按布局档位探测的 ``wm.tier_probe.TierProber``。

    旧的 ``wm.prober.Prober``（边缩边打分）会把多栏布局挤塌，已不再默认使用。
    """
    from wm.tier_probe import TierProber

    return TierProber(on_progress=on_progress)


def make_prober_factory(get_settings: Callable[[], Settings]) -> ProberFactory:
    """按“当前设置”创建探测器的工厂：每次探测都重新读设置，改了设置下次探测就生效。"""

    def factory(on_progress: ProgressCallback) -> ProberLike:
        from wm.tier_probe import TierConfig, TierProber

        st = get_settings()
        config = TierConfig(height_style=st.height_style, custom_ratio=st.custom_ratio)
        return TierProber(config=config, on_progress=on_progress)

    return factory


_COINIT_APARTMENTTHREADED = 0x2


def _com_init_thread() -> bool:
    """在当前（工作）线程初始化 COM，返回之后是否需要 ``CoUninitialize``。

    UI Automation 是 COM 接口，每个调用它的线程都必须先 ``CoInitializeEx``，否则会报
    “尚未调用 CoInitialize”。``uiautomation`` 包默认使用单线程套间（STA），这里也用 STA：
    如果 ``wm.uia`` 自己再初始化一次，会得到 S_FALSE（已初始化），不会冲突。
    非 Windows 系统直接跳过。
    """
    if sys.platform != "win32":
        return False
    try:
        ole32 = ctypes.WinDLL("ole32")
        hr = int(ole32.CoInitializeEx(None, _COINIT_APARTMENTTHREADED))
    except Exception:
        logger.debug("探测线程初始化 COM 失败（忽略）", exc_info=True)
        return False
    # S_OK(0) / S_FALSE(1) 都需要配对 CoUninitialize；负数表示失败
    return hr >= 0


def _com_uninit_thread() -> None:
    """与 ``_com_init_thread`` 配对，在工作线程退出前释放 COM。"""
    if sys.platform != "win32":
        return
    try:
        ctypes.WinDLL("ole32").CoUninitialize()
    except Exception:
        logger.debug("探测线程释放 COM 失败（忽略）", exc_info=True)


class _WorkerBridge(QObject):
    """工作线程用来“喊话”的信号源。"""

    progress = Signal(int, int, object)
    finished = Signal(object, object)
    failed = Signal(object, object)


class ProbeRunner(QObject):
    """同一时间最多运行一个探测的后台执行器。

    Signals（都在主线程发出）:
        progress (int, int, Rect): 第几步（从 1 开始）、步数上限、本步候选矩形（物理像素）。
        finished (WindowInfo, ProbeResult): 探测正常结束（包括被取消、无可行尺寸）。
        failed (WindowInfo, Exception): ``Prober.run`` 抛出了异常（窗口已由 Prober 还原）。
    """

    progress = Signal(int, int, object)
    finished = Signal(object, object)
    failed = Signal(object, object)

    def __init__(
        self,
        prober_factory: ProberFactory | None = None,
        parent: QObject | None = None,
    ) -> None:
        super().__init__(parent)
        self._factory: ProberFactory = prober_factory or default_prober_factory
        self._thread: threading.Thread | None = None
        self._cancel = threading.Event()
        self._busy = False
        self._max_steps = 0  # 真正的上限在 start() 创建探测器后读取
        self._bridge = _WorkerBridge(self)
        queued = Qt.ConnectionType.QueuedConnection
        self._bridge.progress.connect(self._relay_progress, queued)
        self._bridge.finished.connect(self._relay_finished, queued)
        self._bridge.failed.connect(self._relay_failed, queued)

    @property
    def running(self) -> bool:
        """是否有探测尚未在主线程收尾（工作线程结束到信号送达之间也算运行中）。"""
        return self._busy

    @property
    def max_steps(self) -> int:
        """当前（或最近一次）探测的步数上限，用于浮层显示“3/24”。"""
        return self._max_steps

    def start(self, win: WindowInfo) -> bool:
        """在新的工作线程里开始探测 ``win``。

        Returns:
            成功启动返回 ``True``；已有探测在跑时返回 ``False``（调用方负责记日志）。
        """
        if self._busy:
            return False
        self._cancel = threading.Event()
        bridge = self._bridge

        def _on_progress(step: int, total: int, rect: Rect) -> None:
            # 在工作线程里被 Prober 调用：只发信号，不碰任何界面对象
            bridge.progress.emit(step, total, rect)

        prober = self._factory(_on_progress)
        self._max_steps = prober.config.max_steps
        cancel = self._cancel
        thread = threading.Thread(
            target=self._work,
            args=(prober, win, cancel),
            name="awm-probe",
            daemon=True,  # 兜底：即使等待超时，进程退出也不会被它卡住
        )
        self._busy = True
        self._thread = thread
        thread.start()
        return True

    def cancel(self) -> None:
        """请求取消当前探测（Prober 会在下一个检查点停下并还原窗口）。"""
        self._cancel.set()

    def wait(self, timeout_s: float) -> bool:
        """最多等 ``timeout_s`` 秒让工作线程结束；返回线程是否已结束。"""
        thread = self._thread
        if thread is None:
            return True
        thread.join(timeout_s)
        return not thread.is_alive()

    def _work(self, prober: ProberLike, win: WindowInfo, cancel: threading.Event) -> None:
        """工作线程入口：只调用 ``run`` 并把结果 / 异常交给桥接对象。"""
        com_ready = _com_init_thread()
        try:
            result = prober.run(win, cancel)
        except Exception as exc:
            logger.exception("探测线程异常 (hwnd=0x%X)", win.hwnd)
            self._bridge.failed.emit(win, exc)
        else:
            self._bridge.finished.emit(win, result)
        finally:
            if com_ready:
                _com_uninit_thread()

    @Slot(int, int, object)
    def _relay_progress(self, step: int, total: int, rect: object) -> None:
        if self._busy:
            self.progress.emit(step, total, rect)

    @Slot(object, object)
    def _relay_finished(self, win: object, result: object) -> None:
        self._busy = False
        self.finished.emit(win, result)

    @Slot(object, object)
    def _relay_failed(self, win: object, exc: object) -> None:
        self._busy = False
        self.failed.emit(win, exc)
