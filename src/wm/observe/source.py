"""Win32 窗口位置事件来源（薄封装，写法仿 ``wm.learn.WinEventFocusSource``）。

优先 ``SetWinEventHook`` 监听 ``EVENT_OBJECT_LOCATIONCHANGE`` 与 ``EVENT_SYSTEM_MOVESIZEEND``；
安装失败时退回 500 ms 轮询（每次轮询只发一个 ``POLL`` 事件，让上层补一次桌面状态比对）。
非 Windows 上 ``start()`` 不报错也不做事。ctypes 一律在方法内部才导入。
"""

from __future__ import annotations

import logging
import threading
from collections.abc import Callable
from enum import Enum

logger = logging.getLogger(__name__)

EVENT_SYSTEM_MOVESIZEEND = 0x000B
EVENT_OBJECT_LOCATIONCHANGE = 0x800B
_OBJID_WINDOW = 0  # 位置事件也会为光标、插入符触发，只要窗口本身的
_WINEVENT_OUTOFCONTEXT = 0x0000
_WINEVENT_SKIPOWNPROCESS = 0x0002


class SourceEvent(Enum):
    """来源事件种类。"""

    LOCATION = "location"
    MOVESIZEEND = "movesizeend"
    POLL = "poll"  # 仅轮询回退：提示上层现在去比对一次桌面


class WinEventLocationSource:
    """监听窗口位置变化。回调参数：``(hwnd, SourceEvent)``，在来源线程里被调用。"""

    _POLL_INTERVAL_S = 0.5

    def __init__(self) -> None:
        self._on_event: Callable[[int, SourceEvent], None] | None = None
        self._thread: threading.Thread | None = None
        self._stop_event = threading.Event()
        self._hook_handles: list[int] = []
        self._using_hook = False

    @property
    def using_hook(self) -> bool:
        """当前是否用事件钩子（否则为轮询）。"""
        return self._using_hook

    def start(self, on_event: Callable[[int, SourceEvent], None]) -> None:
        """开始监听；重复调用会先停止旧的监听。"""
        self.stop()
        self._on_event = on_event
        self._stop_event.clear()
        ready = threading.Event()
        self._thread = threading.Thread(
            target=self._run, args=(ready,), name="wm-observe-location", daemon=True
        )
        self._thread.start()
        ready.wait(timeout=2.0)

    def stop(self) -> None:
        """停止监听并等待线程退出。"""
        self._stop_event.set()
        thread = self._thread
        if thread is not None and thread.is_alive():
            thread.join(timeout=2.0)
        self._thread = None
        self._using_hook = False

    def _emit(self, hwnd: int, kind: SourceEvent) -> None:
        handler = self._on_event
        if handler is None:
            return
        try:
            handler(hwnd, kind)
        except Exception:  # noqa: BLE001 - 回调异常绝不能冒进 Win32 消息泵
            logger.exception("位置事件回调失败")

    def _run(self, ready: threading.Event) -> None:
        """线程入口：先试钩子，失败则轮询。"""
        try:
            if self._run_hook(ready):
                return
        except Exception:  # noqa: BLE001 - 任何钩子失败都应当退回轮询
            logger.exception("安装位置事件钩子失败，退回轮询")
        self._using_hook = False
        ready.set()
        self._run_poll()

    def _run_hook(self, ready: threading.Event) -> bool:
        """安装两个 WinEvent 钩子并泵消息；失败返回 False。"""
        import ctypes  # 延迟导入：非 Windows 平台没有 ctypes.windll
        from ctypes import wintypes

        windll = getattr(ctypes, "windll", None)
        if windll is None:
            return False
        user32 = windll.user32
        callback_type = getattr(ctypes, "WINFUNCTYPE")(  # noqa: B009 - 仅 Windows 存在
            None,
            wintypes.HANDLE,
            wintypes.DWORD,
            wintypes.HWND,
            wintypes.LONG,
            wintypes.LONG,
            wintypes.DWORD,
            wintypes.DWORD,
        )

        def _callback(
            _hook: int, event: int, hwnd: int, obj: int, _child: int, _tid: int, _time: int
        ) -> None:
            if not hwnd or obj != _OBJID_WINDOW:
                return
            kind = (
                SourceEvent.MOVESIZEEND
                if event == EVENT_SYSTEM_MOVESIZEEND
                else SourceEvent.LOCATION
            )
            self._emit(int(hwnd), kind)

        # 回调对象必须在钩子存活期间保持引用，否则会被 GC 导致崩溃
        c_callback = callback_type(_callback)
        flags = _WINEVENT_OUTOFCONTEXT | _WINEVENT_SKIPOWNPROCESS
        handles: list[int] = []
        for event_id in (EVENT_SYSTEM_MOVESIZEEND, EVENT_OBJECT_LOCATIONCHANGE):
            handle = user32.SetWinEventHook(event_id, event_id, 0, c_callback, 0, 0, flags)
            if not handle:
                for h in handles:
                    user32.UnhookWinEvent(h)
                return False
            handles.append(handle)
        self._hook_handles = [int(h) for h in handles]
        self._using_hook = True
        ready.set()
        msg = wintypes.MSG()
        try:
            while not self._stop_event.is_set():
                # PeekMessage + 短睡眠：既能让 WinEvent 回调被派发，也能及时响应 stop()
                while user32.PeekMessageW(ctypes.byref(msg), 0, 0, 0, 1):
                    user32.TranslateMessage(ctypes.byref(msg))
                    user32.DispatchMessageW(ctypes.byref(msg))
                self._stop_event.wait(0.05)
        finally:
            for h in handles:
                user32.UnhookWinEvent(h)
            self._hook_handles = []
        return True

    def _run_poll(self) -> None:
        """退路：每 500 ms 发一个 POLL；非 Windows 上直接返回。"""
        import ctypes

        if getattr(ctypes, "windll", None) is None:
            return
        while not self._stop_event.wait(self._POLL_INTERVAL_S):
            self._emit(0, SourceEvent.POLL)
