"""统一截图帧来源，并判断窗口画面是否已稳定。"""

from __future__ import annotations

import logging
import time
from collections.abc import Callable
from dataclasses import dataclass
from typing import TYPE_CHECKING, Protocol

from wm._capture_image import crop_to_visible, frame_diff, frame_matches_window, is_diff_plateau

if TYPE_CHECKING:
    from wm._capture_image import ImageU8
    from wm._capture_wgc import RawFrame, WindowCapturer
    from wm.types import Rect


logger = logging.getLogger("wm.capture")


# 多久拿不到新帧就“推”窗口重绘一次（毫秒），见 _WgcSource
_NUDGE_AFTER_MS = 120.0


# 剩余时间小于该值（秒）就视为已到期，避免浮点误差造成的极短等待循环
_MIN_REMAINING_S = 1e-4


# ---------------------------------------------------------------------------
# 帧来源抽象：让 wait_for_stable 的控制流可以用假数据测试
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _SourceFrame:
    """交给稳定性判断的一帧。

    Attributes:
        seq: 帧序号（单调递增）。
        timestamp: 帧产生时间（与传入的 clock 同一时间基准，秒）。
        image: 已裁剪的 BGR 图像；``None`` 表示这帧尺寸与窗口当前尺寸不符（改尺寸前的旧帧）。
    """

    seq: int
    timestamp: float
    image: ImageU8 | None


class _FrameSource(Protocol):
    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> _SourceFrame | None:
        """返回序号大于 ``after_seq`` 的最新帧，最多阻塞 ``timeout_ms``；超时返回 None。"""
        ...


class _WgcSource:
    """把 :class:`WindowCapturer` 的原始帧按窗口当前尺寸校验并裁剪。"""

    def __init__(
        self,
        capturer: WindowCapturer,
        hwnd: int,
        rects_fn: Callable[[int], tuple[Rect, Rect]] | None = None,
        nudge_fn: Callable[[int], None] | None = None,
    ) -> None:
        self._capturer = capturer
        self._hwnd = hwnd
        # 默认值在运行时才解析为模块函数，方便测试用 monkeypatch 替换
        from wm import capture

        self._rects_fn = rects_fn or capture._get_window_rects
        self._nudge_fn = nudge_fn or capture._nudge_redraw
        self._nudged = False
        # 统计信息：用于决定是否对该窗口停用 WGC，以及在日志里报告真实的帧尺寸
        self.frames_seen = 0
        self.matched_any = False
        self.last_mismatch: tuple[int, int, Rect, Rect] | None = None

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> _SourceFrame | None:
        raw: RawFrame | None
        if not self._nudged and timeout_ms > _NUDGE_AFTER_MS:
            raw = self._capturer.wait_new_frame(after_seq, _NUDGE_AFTER_MS)
            if raw is None:
                # 等了一会儿还没有新帧：请窗口重绘一次（每个来源只推一次）
                self._nudged = True
                self._nudge_fn(self._hwnd)
                raw = self._capturer.wait_new_frame(after_seq, timeout_ms - _NUDGE_AFTER_MS)
        else:
            raw = self._capturer.wait_new_frame(after_seq, timeout_ms)
        if raw is None:
            return None
        return self._convert(raw)

    def _convert(self, raw: RawFrame) -> _SourceFrame:
        outer, visible = self._rects_fn(self._hwnd)
        height, width = int(raw.bgra.shape[0]), int(raw.bgra.shape[1])
        self.frames_seen += 1
        if not frame_matches_window(width, height, outer, visible):
            self.last_mismatch = (width, height, outer, visible)
            logger.debug(
                "丢弃尺寸不符的帧 #%d: frame=%dx%d outer=%dx%d visible=%dx%d",
                raw.seq,
                width,
                height,
                outer.width,
                outer.height,
                visible.width,
                visible.height,
            )
            return _SourceFrame(raw.seq, raw.timestamp, None)
        self.matched_any = True
        return _SourceFrame(raw.seq, raw.timestamp, crop_to_visible(raw.bgra, outer, visible))


class _PrintWindowSource:
    """每次调用都用 PrintWindow 现拍一张（总是“新帧”，不阻塞）。"""

    def __init__(
        self,
        hwnd: int,
        grab_fn: Callable[[int], ImageU8] | None = None,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        self._hwnd = hwnd
        from wm import capture

        self._grab_fn = grab_fn or capture._capture_printwindow
        self._clock = clock
        self._seq = 0

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> _SourceFrame | None:
        self._seq = max(self._seq, after_seq) + 1
        return _SourceFrame(self._seq, self._clock(), self._grab_fn(self._hwnd))


class _HybridSource:
    """先用 WGC；若迟迟拿不到尺寸正确的帧，本次等待剩余时间改用 PrintWindow。

    “迟迟”= 从创建起 ``give_up_ms``（默认推重绘后再等 100 ms）。探测要在 5 s 内
    调用 10–20 次 wait_for_stable，不能每次都把 ``max_ms`` 耗光在等不来的 WGC 帧上。
    一旦 WGC 给过一张尺寸正确的帧就不再切换。
    """

    def __init__(
        self,
        wgc: _WgcSource,
        printwindow: _FrameSource,
        *,
        give_up_ms: float,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        self._wgc = wgc
        self._printwindow = printwindow
        self._clock = clock
        self._give_up_ms = give_up_ms
        self._give_up_at = clock() + give_up_ms / 1000.0
        self.switched = False

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> _SourceFrame | None:
        if not self.switched and not self._wgc.matched_any:
            remaining_ms = (self._give_up_at - self._clock()) * 1000.0
            if remaining_ms > 0:
                # 最多等到放弃时刻；返回 None 后调用方会再来，届时切换
                return self._wgc.wait_new_frame(after_seq, min(timeout_ms, remaining_ms))
            self.switched = True
            logger.debug(
                "WGC 在 %.0f ms 内没有尺寸正确的帧（最后一张不符: %s），本次改用 PrintWindow",
                self._give_up_ms,
                self._wgc.last_mismatch,
            )
        if self.switched:
            return self._printwindow.wait_new_frame(after_seq, timeout_ms)
        return self._wgc.wait_new_frame(after_seq, timeout_ms)


def _wait_for_stable_core(
    source: _FrameSource,
    *,
    max_ms: float,
    diff_threshold: float,
    settle_ms: float,
    clock: Callable[[], float],
    sleep: Callable[[float], None],
    min_wait_ms: float = 0.0,
) -> ImageU8 | None:
    """``wait_for_stable`` 的控制流（与 Win32 无关，可用假来源 + 假时钟测试）。

    流程：
    1. 等一张尺寸正确的帧作为“参照帧”（改尺寸前的旧帧会被跳过）；
    2. 从参照帧产生时刻起等 ``settle_ms``，再取最新帧：
       - 没有新帧：WGC 只在内容变化时才送帧，说明画面已经静止 → 稳定，返回参照帧；
       - 新帧与参照帧差异 < 阈值 → 稳定，返回新帧；
       - 最近 3 次差异大小接近（:func:`is_diff_plateau`，视频/动画）→ 视为稳定；
       - 否则新帧成为参照帧，重复第 2 步；
    3. 判定稳定时若距开始还不到 ``min_wait_ms``，先等到那个时刻再重新确认一次
       （有些应用改尺寸后过一会儿才重排，见 :func:`wait_for_stable`）；
    4. 总耗时到 ``max_ms`` 仍未稳定：返回最近一张尺寸正确的帧（可能为 ``None``）。
    """
    start = clock()
    deadline = start + max_ms / 1000.0
    earliest = min(start + max(min_wait_ms, 0.0) / 1000.0, deadline)
    min_wait_done = min_wait_ms <= 0
    settle_s = settle_ms / 1000.0
    seen_seq = -1
    ref: _SourceFrame | None = None
    best: ImageU8 | None = None
    diffs: list[float] = []

    def stable_allowed() -> bool:
        """是否已过了最短等待时间。"""
        nonlocal min_wait_done
        if not min_wait_done and clock() >= earliest - _MIN_REMAINING_S:
            min_wait_done = True
        return min_wait_done

    def wait_until_earliest() -> None:
        """睡到最短等待时间。之后直接认为已满足，不再重新测量，避免浮点误差导致空转。"""
        nonlocal min_wait_done
        delay = earliest - clock()
        if delay > 0:
            sleep(delay)
        min_wait_done = True

    while True:
        before = clock()
        remaining_s = deadline - before
        if remaining_s <= _MIN_REMAINING_S:
            break

        if ref is None:
            frame = source.wait_new_frame(seen_seq, remaining_s * 1000.0)
            if frame is None:
                if clock() <= before:
                    sleep(min(0.005, remaining_s))  # 防御：来源没真正阻塞时避免空转
                continue
            seen_seq = frame.seq
            if frame.image is not None:
                ref = frame
                best = frame.image
            continue

        ref_image = ref.image
        assert ref_image is not None  # 只有尺寸正确（image 非 None）的帧才会成为参照帧
        # 用“计划醒来的时刻”做判断，而不是睡醒后再量一次时间：
        # 浮点误差可能让“刚好等够 settle_ms”被量成差一点点，导致空转
        target = ref.timestamp + settle_s
        cut_by_deadline = target > deadline
        delay = (deadline if cut_by_deadline else target) - clock()
        if delay > 0:
            sleep(delay)
        frame = source.wait_new_frame(seen_seq, 0.0)
        if frame is None:
            if cut_by_deadline:
                break
            # 整个 settle 期间没有新帧 → 稳定
            if stable_allowed():
                return ref_image
            wait_until_earliest()
            continue
        seen_seq = frame.seq
        if frame.image is None:
            ref = None  # 窗口尺寸又变了，重新找参照帧
            diffs.clear()
            if cut_by_deadline:
                break
            continue

        best = frame.image
        diff = frame_diff(ref_image, frame.image)
        ref = frame
        stable = diff < diff_threshold
        if not stable:
            diffs.append(diff)
            stable = is_diff_plateau(diffs)
            if stable:
                logger.debug("帧差进入平台期 %s，按稳定动画处理", [round(d, 4) for d in diffs[-3:]])
        if stable:
            if stable_allowed():
                return frame.image
            wait_until_earliest()
            continue
        if cut_by_deadline:
            break

    logger.debug("wait_for_stable 在 %.0f ms 内未等到稳定画面，返回最近一帧", max_ms)
    return best
