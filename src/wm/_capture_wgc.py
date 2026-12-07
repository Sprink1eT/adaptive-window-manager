"""Windows Graphics Capture 会话、帧回调与空闲看门狗。"""

from __future__ import annotations

import importlib
import logging
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any

import numpy as np

if TYPE_CHECKING:
    import numpy.typing as npt

    ImageU8 = npt.NDArray[np.uint8]


logger = logging.getLogger("wm.capture")


# WGC 会话空闲多少秒后自动停止
_IDLE_STOP_S = 10.0


# ---------------------------------------------------------------------------
# WGC 会话：WindowCapturer
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class RawFrame:
    """WGC 送来的一帧。

    Attributes:
        seq: 帧序号，从 1 开始单调递增，用于判断“有没有新帧”。
        timestamp: 帧到达时间（``time.monotonic()`` 秒）。
        bgra: 整窗画面，形状 ``(H, W, 4)``，尚未裁剪。这是指向 windows-capture
            映射内存的零拷贝视图（见 ``WindowCapturer._on_frame_arrived``），请当作只读；
            需要长期保存或修改时用 :func:`crop_to_visible` 得到独立副本。
    """

    seq: int
    timestamp: float
    bgra: ImageU8


# 依次尝试的 (cursor_capture, draw_border) 组合：
# 关闭光标需要 Win10 2004+，关闭黄色边框需要 Win11（Win10 上会报 BorderConfigUnsupported），
# None 表示“保持系统默认”，任何系统都支持。
_SESSION_OPTION_ATTEMPTS: tuple[tuple[bool | None, bool | None], ...] = (
    (False, False),
    (False, None),
    (None, None),
)


class WindowCapturer:
    """持有一个针对单个 hwnd 的 WGC 会话，后台线程持续收帧。

    WGC 只在窗口内容变化时送帧；本类只保存“最新一帧”的副本，以及单调递增的帧序号与
    到达时间，所有状态都受同一把锁保护，可以在任意线程读取。

    典型用法::

        with WindowCapturer(hwnd) as cap:
            frame = cap.wait_new_frame(after_seq=0, timeout_ms=300)

    注意：帧回调运行在 ``windows-capture`` 的后台线程上。回调里绝不能调用 :meth:`close`
    （``close`` 会等待该线程结束，自己等自己就死锁了）。
    """

    def __init__(
        self,
        hwnd: int,
        *,
        idle_stop_s: float | None = _IDLE_STOP_S,
        clock: Callable[[], float] = time.monotonic,
        on_close: Callable[[WindowCapturer], None] | None = None,
    ) -> None:
        self._hwnd = int(hwnd)
        self._idle_stop_s = idle_stop_s
        self._clock = clock
        self._on_close = on_close
        self._cond = threading.Condition()
        self._latest: RawFrame | None = None
        self._seq = 0
        self._last_used = clock()
        self._control: Any = None
        self._started = False
        self._closed = False
        self._idle_timer: threading.Timer | None = None

    # -- 属性 -------------------------------------------------------------

    @property
    def hwnd(self) -> int:
        """目标窗口句柄。"""
        return self._hwnd

    @property
    def is_alive(self) -> bool:
        """会话已启动且尚未停止（窗口关闭、空闲自动停止或 close 后为 False）。"""
        with self._cond:
            return self._started and not self._closed

    @property
    def frame_count(self) -> int:
        """至今收到的帧数。"""
        with self._cond:
            return self._seq

    # -- 生命周期 -----------------------------------------------------------

    def start(self) -> None:
        """启动 WGC 会话（只返回会话是否建立，不等待首帧）。

        Raises:
            CaptureUnavailableError: 未安装 ``windows-capture`` 或系统/窗口不支持 WGC。
        """
        from wm import capture as capture_module
        from wm.capture import CaptureUnavailableError

        with self._cond:
            if self._started:
                return
        try:
            wc_module = importlib.import_module("windows_capture")
        except Exception as exc:  # ImportError，或其依赖 cv2 导入失败
            raise CaptureUnavailableError(f"windows-capture 不可用: {exc}") from exc

        errors: list[str] = []
        first_index = capture_module._working_option_index
        for index in range(first_index, len(_SESSION_OPTION_ATTEMPTS)):
            cursor_capture, draw_border = _SESSION_OPTION_ATTEMPTS[index]
            try:
                capture = wc_module.WindowsCapture(
                    cursor_capture=cursor_capture,
                    draw_border=draw_border,
                    window_hwnd=self._hwnd,
                )
                # 不用 @capture.event 装饰器：它按函数名识别回调，绑定方法名对不上
                capture.frame_handler = self._on_frame_arrived
                capture.closed_handler = self._on_closed
                control = capture.start_free_threaded()
            except Exception as exc:
                errors.append(f"cursor={cursor_capture}, border={draw_border}: {exc}")
                continue
            with self._cond:
                self._control = control
                self._started = True
                # 不重置 _closed：若窗口在启动过程中就关闭了，_on_closed 已把它置为 True
                self._last_used = self._clock()
                if not self._closed:
                    self._schedule_idle_timer_locked()
            capture_module._working_option_index = index
            if errors:
                logger.debug("WGC 以降级选项启动 hwnd=0x%X，之前失败: %s", self._hwnd, errors)
            return
        raise CaptureUnavailableError(f"WGC 会话启动失败 (hwnd=0x{self._hwnd:X}): {errors}")

    def _cancel_idle_timer_locked(self) -> None:
        if self._idle_timer is not None:
            self._idle_timer.cancel()
            self._idle_timer = None

    def _schedule_idle_timer_locked(self) -> None:
        """按距离空闲超时的剩余时间排期一次性后台定时器。

        使用“惰性重排”：``touch()`` / ``latest()`` / ``wait_new_frame()`` 只更新 ``_last_used``，
        不频繁销毁重建定时器；定时器到期时若又被使用过，再按剩余时间重新排期。
        """
        self._cancel_idle_timer_locked()
        if self._closed or not self._started or self._idle_stop_s is None:
            return
        delay = max(0.0, self._idle_stop_s - (self._clock() - self._last_used))
        timer = threading.Timer(delay, self._on_idle_timer)
        timer.daemon = True
        timer.name = "wgc-idle-timer"
        self._idle_timer = timer
        timer.start()

    def _on_idle_timer(self) -> None:
        self._stop_if_idle(reschedule=True)

    def stop_if_idle(self) -> bool:
        """空闲超时就停止会话并返回 ``True``。"""
        return self._stop_if_idle(reschedule=False)

    def _stop_if_idle(self, *, reschedule: bool) -> bool:
        with self._cond:
            if self._closed or not self._started or self._idle_stop_s is None:
                return self._closed
            if self._clock() - self._last_used < self._idle_stop_s:
                if reschedule:
                    self._schedule_idle_timer_locked()
                return False
            # 到期与停止接收新请求必须原子完成，之后再等待原生线程。
            control, stale_frame, on_close = self._take_close_state_locked()
        del stale_frame
        logger.debug("WGC 会话空闲，停止 hwnd=0x%X", self._hwnd)
        self._finish_close(control, on_close)
        return True

    def close(self) -> None:
        """停止会话并等待后台线程退出；可重复调用。"""
        with self._cond:
            control, stale_frame, on_close = self._take_close_state_locked()
        del stale_frame
        self._finish_close(control, on_close)

    def _take_close_state_locked(
        self,
    ) -> tuple[Any, RawFrame | None, Callable[[WindowCapturer], None] | None]:
        self._cancel_idle_timer_locked()
        control, self._control = self._control, None
        stale_frame, self._latest = self._latest, None
        on_close, self._on_close = self._on_close, None
        self._closed = True
        self._cond.notify_all()
        return control, stale_frame, on_close

    def _finish_close(
        self, control: Any, on_close: Callable[[WindowCapturer], None] | None
    ) -> None:
        # 先在锁外释放旧帧，再等待后台线程：帧回调也需要会话锁。
        if control is not None:
            try:
                control.stop()
            except Exception:
                logger.debug("停止 WGC 会话时出错 hwnd=0x%X", self._hwnd, exc_info=True)
        self._notify_closed(on_close)

    def _notify_closed(self, on_close: Callable[[WindowCapturer], None] | None) -> None:
        if on_close is not None:
            try:
                on_close(self)
            except Exception:
                logger.debug("执行 WGC 关闭回调时出错 hwnd=0x%X", self._hwnd, exc_info=True)

    def __enter__(self) -> WindowCapturer:
        self.start()
        return self

    def __exit__(self, *exc_info: object) -> None:
        self.close()

    # -- 取帧 -------------------------------------------------------------

    def touch(self) -> None:
        """标记“刚被使用过”，推迟空闲自动停止。"""
        with self._cond:
            self._last_used = self._clock()

    def try_touch(self) -> bool:
        """复用尚未关闭的会话；检查和刷新使用时间必须在同一把锁内。"""
        with self._cond:
            if not self._started or self._closed:
                return False
            self._last_used = self._clock()
            return True

    def latest(self) -> RawFrame | None:
        """返回最新一帧（没有收到过帧时为 ``None``），不等待。"""
        with self._cond:
            self._last_used = self._clock()
            return self._latest

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> RawFrame | None:
        """等待序号大于 ``after_seq`` 的帧，最多等 ``timeout_ms`` 毫秒。

        如果已经有这样的帧，立即返回最新那一帧（中间的帧被跳过——我们只关心最新画面）。
        超时、会话关闭时返回 ``None``。``timeout_ms <= 0`` 表示只查看不等待。
        """
        timeout_s = max(float(timeout_ms), 0.0) / 1000.0
        with self._cond:
            self._last_used = self._clock()
            self._cond.wait_for(
                lambda: self._closed or (self._latest is not None and self._latest.seq > after_seq),
                timeout=timeout_s,
            )
            frame = self._latest
            if frame is not None and frame.seq > after_seq:
                return frame
            return None

    # -- 回调（运行在 WGC 后台线程） ----------------------------------------

    def _on_frame_arrived(self, frame: Any, control: Any) -> None:
        """WGC 帧回调：保存最新帧的引用（零拷贝）。

        为什么可以不复制：windows-capture 2.0.1 的 Rust 源码（windows-capture-python/src/lib.rs
        ``NativeMappedFrame``）为每一帧新建一张 staging 纹理并保持映射，直到这个对象被释放；
        ``frame.frame_buffer`` 这个 NumPy 视图通过 memoryview → ctypes 数组的
        ``_windows_capture_owner`` 属性一路引用着它。所以只要我们持有视图，内存就一直有效，
        也不会被下一帧复用。真正的复制（裁剪 + 去 Alpha）推迟到有人取图时才做，
        播放视频的窗口每秒 60 帧也只是换个引用，几乎不占 CPU。
        （更早的 1.x 版本会复用缓冲区，因此 pyproject 要求 windows-capture>=2.0.1。）
        """
        try:
            on_close: Callable[[WindowCapturer], None] | None = None
            dropped: Any = None
            with self._cond:
                if self._closed:
                    return
                bgra = frame.frame_buffer
                now = self._clock()
                self._seq += 1
                previous = self._latest
                idle = self._idle_stop_s is not None and now - self._last_used > self._idle_stop_s
                if idle:
                    self._closed = True
                    self._cancel_idle_timer_locked()
                    self._control = None
                    self._latest = None
                    dropped = bgra
                    on_close = self._on_close
                    self._on_close = None
                else:
                    self._latest = RawFrame(seq=self._seq, timestamp=now, bgra=bgra)
                self._cond.notify_all()
            # 旧帧在锁外释放：释放时 Rust 侧会 Unmap 纹理，不必占着我们的锁
            del previous, dropped
            if idle:
                # InternalCaptureControl.stop() 只是设置标志，可以在回调中安全调用
                logger.debug("WGC 会话空闲，自动停止 hwnd=0x%X", self._hwnd)
                self._finish_close(control, on_close)
        except Exception:
            # 回调里抛出的异常会让后台线程终止并在 stop() 时再抛出，这里只记日志
            logger.exception("处理 WGC 帧时出错 hwnd=0x%X", self._hwnd)

    def _on_closed(self) -> None:
        """目标窗口关闭（或会话结束）时由 WGC 调用。"""
        with self._cond:
            self._closed = True
            self._cancel_idle_timer_locked()
            stale_frame = self._latest
            self._latest = None
            on_close = self._on_close
            self._on_close = None
            self._cond.notify_all()
        del stale_frame
        self._notify_closed(on_close)
