"""供 UIA 遍历及调用线程交换任务、快照和完成状态。"""

from __future__ import annotations

import queue
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass, field

from wm._uia_signals import NodeInfo, UiaSignals


class _Collector:
    """工作线程与调用方共享的结果收集器。

    工作线程每读完一个控件就 ``add`` 一次；调用方等到超时后调用 ``stop_and_snapshot``
    拿走当前已收集的部分。之后工作线程再 ``add`` 会得到 ``False``，据此尽快退出。
    """

    def __init__(self, deadline: float) -> None:
        self.deadline = deadline
        self.done = threading.Event()
        self.error: Exception | None = None
        # 遍历是否因为到达截止时间而提前结束。工作线程可能恰好在截止时刻自己收尾并
        # 设置 done，调用方会以为“正常完成”；这个标志避免把截断的结果误报为完整结果。
        self.hit_deadline = False
        self._stop = threading.Event()
        self._lock = threading.Lock()
        self._nodes: list[NodeInfo] = []
        self._info: dict[str, str] = {}

    def should_stop(self) -> bool:
        """调用方已取走结果，或已过截止时间。遍历循环在每个控件之间检查一次。"""
        if self._stop.is_set():
            return True
        if time.monotonic() >= self.deadline:
            self.hit_deadline = True
            return True
        return False

    def add(self, node: NodeInfo) -> bool:
        """追加一个控件；调用方已取走结果时返回 ``False``，遍历应立即结束。"""
        with self._lock:
            if self._stop.is_set():
                return False
            self._nodes.append(node)
            return True

    def set_info(self, key: str, value: str) -> None:
        """记录一条诊断信息（例如是否发送了 Chromium 唤醒），供命令行自测打印。"""
        with self._lock:
            self._info[key] = value

    def stop_and_snapshot(self) -> tuple[list[NodeInfo], dict[str, str]]:
        """通知工作线程停止，并返回此刻已收集的控件与诊断信息的副本。"""
        with self._lock:
            self._stop.set()
            return list(self._nodes), dict(self._info)


# 遍历函数签名：(hwnd, 收集器, 最大深度) -> None。测试里可以注入假的遍历函数。
Walker = Callable[[int, _Collector, int], None]


@dataclass
class _Job:
    """交给工作线程的一次遍历任务。"""

    hwnd: int
    max_depth: int
    walker: Walker
    collector: _Collector

    def execute(self) -> None:
        """运行遍历函数；任何异常都记录到收集器里，绝不让它杀死工作线程。"""
        try:
            self.walker(self.hwnd, self.collector, self.max_depth)
        except Exception as exc:  # 第三方 COM 调用可能抛出任意异常
            self.collector.error = exc
        finally:
            self.collector.done.set()


class _Worker(threading.Thread):
    """长期存活的 UIA 工作线程，一次只处理一个任务。

    为什么不每次新开线程：COM 需要按线程初始化，而 ``uiautomation`` 的全局
    ``IUIAutomation`` 单例是在第一个使用它的线程里创建的。让少数几个线程长期存活、
    从不 ``CoUninitialize``，可以保证这个单例所在的 COM 环境一直有效，也避免每次
    探测都新建线程、重复初始化 COM。只有当前线程卡死时才换新线程。
    （COM 线程模型的完整假设见模块文档字符串。）
    """

    def __init__(self, index: int) -> None:
        super().__init__(name=f"wm-uia-{index}", daemon=True)
        self.idle = threading.Event()
        self.idle.set()
        self._jobs: queue.SimpleQueue[_Job | None] = queue.SimpleQueue()

    def submit(self, job: _Job) -> None:
        """投递任务（调用方需已确认线程空闲）。"""
        self.idle.clear()
        self._jobs.put(job)

    def abandon(self) -> None:
        """放弃该线程：卡住的调用返回后，它读到哨兵 ``None`` 就会退出。"""
        self._jobs.put(None)

    def run(self) -> None:
        while True:
            job = self._jobs.get()
            if job is None:
                return
            job.execute()
            self.idle.set()


@dataclass
class _ReadResult:
    """一次读取的完整结果（信号 + 原始控件 + 诊断信息），命令行自测用。"""

    signals: UiaSignals
    nodes: list[NodeInfo] = field(default_factory=list)
    info: dict[str, str] = field(default_factory=dict)
