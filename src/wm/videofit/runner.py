"""视频比例自适应的流程：抓多帧 → 找黑边 → 算目标矩形 → 改窗口 → 复核。

截图和等待在工作线程里做（约 1.5 s），窗口操作和提示通过 ``dispatch_to_main`` 回主线程之外
的回调完成；所有对 Windows 的依赖都通过构造参数注入，单元测试可以用假函数。
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, Final

from wm.types import Rect, WindowInfo
from wm.videofit.plan import FitMode, plan_window_rect

if TYPE_CHECKING:
    import numpy as np

    from wm.videofit.detect import VideoDetection

logger = logging.getLogger(__name__)

FRAME_COUNT: Final[int] = 7
FRAME_INTERVAL_S: Final[float] = 0.2
# 低于它的置信度只提示不动窗口（暗场景干扰、帧数不足等）
MIN_CONFIDENCE: Final[float] = 0.6
# 改完窗口后最多再复核几轮（页面布局会随尺寸变化）
MAX_REFINE_ROUNDS: Final[int] = 2
_SETTLE_S: Final[float] = 0.5

CaptureFn = Callable[[int], "np.ndarray[Any, Any]"]
SetRectFn = Callable[[int, Rect], None]
GetWindowFn = Callable[[int], WindowInfo]
NotifyFn = Callable[[str], None]


@dataclass(frozen=True)
class FitOutcome:
    """一次适配的结果，便于测试与日志。"""

    status: (
        str  # applied / already_fit / no_video / low_confidence / fullscreen / maximized / error
    )
    message: str
    detection: VideoDetection | None = None
    rect: Rect | None = None


def _ratio_text(ratio: float) -> str:
    return f"{ratio:.2f}:1"


class VideoFitRunner:
    """在后台线程适配单个窗口；同一时刻只跑一个。"""

    def __init__(
        self,
        *,
        capture_fn: CaptureFn,
        set_rect_fn: SetRectFn,
        get_window_fn: GetWindowFn,
        is_maximized_fn: Callable[[int], bool],
        notify: NotifyFn,
        mode_getter: Callable[[], FitMode] = lambda: FitMode.KEEP_WIDTH,
        sleep_fn: Callable[[float], None] = time.sleep,
    ) -> None:
        self._capture = capture_fn
        self._set_rect = set_rect_fn
        self._get_window = get_window_fn
        self._is_maximized = is_maximized_fn
        self._notify = notify
        self._mode_getter = mode_getter
        self._sleep = sleep_fn
        self._lock = threading.Lock()
        self._busy = False

    @property
    def busy(self) -> bool:
        return self._busy

    def start(
        self,
        win: WindowInfo,
        on_done: Callable[[FitOutcome], None] | None = None,
    ) -> bool:
        """后台启动；已有任务在跑时返回 ``False``。``on_done`` 在工作线程里调用。"""
        with self._lock:
            if self._busy:
                return False
            self._busy = True

        def _job() -> None:
            try:
                outcome = self.run(win)
            except Exception:
                logger.exception("视频适配失败 (hwnd=0x%X)", win.hwnd)
                outcome = FitOutcome("error", "视频适配失败，请查看日志")
            finally:
                self._busy = False
            logger.info("视频适配结果: %s - %s", outcome.status, outcome.message)
            self._notify(outcome.message)
            if on_done is not None:
                on_done(outcome)

        threading.Thread(target=_job, name="videofit", daemon=True).start()
        return True

    def _grab_frames(self, hwnd: int) -> list[np.ndarray[Any, Any]]:
        frames: list[np.ndarray[Any, Any]] = []
        for i in range(FRAME_COUNT):
            if i:
                self._sleep(FRAME_INTERVAL_S)
            frames.append(self._capture(hwnd))
        return frames

    def run(self, win: WindowInfo) -> FitOutcome:
        """同步执行适配（工作线程里调用）。"""
        if self._is_maximized(win.hwnd):
            return FitOutcome("maximized", "窗口已最大化，请先还原窗口再适配视频比例")
        from wm.videofit.detect import detect_video_rect

        current = win
        outcome: FitOutcome | None = None
        for round_no in range(1 + MAX_REFINE_ROUNDS):
            frames = self._grab_frames(current.hwnd)
            det = detect_video_rect(frames)
            if det is None:
                return outcome or FitOutcome("no_video", "没检测到正在播放的视频画面")
            if det.confidence < MIN_CONFIDENCE:
                return outcome or FitOutcome(
                    "low_confidence", "画面太暗，黑边判断不可靠，换个亮一点的场景再试", det
                )
            monitor_res = current.monitor.resolution
            if current.rect.width >= monitor_res[0] and current.rect.height >= monitor_res[1]:
                msg = (
                    f"全屏播放，窗口无法调整；画面比例约 {_ratio_text(det.snapped_ratio)}"
                    if det.has_bars
                    else "全屏播放，画面已铺满"
                )
                return FitOutcome("fullscreen", msg, det)
            if not det.has_bars:
                return outcome or FitOutcome(
                    "already_fit", f"画面已铺满（{_ratio_text(det.snapped_ratio)}）", det
                )
            rect = plan_window_rect(
                current.rect,
                det.region,
                det.video,
                det.snapped_ratio,
                current.monitor.work_area,
                self._mode_getter(),
            )
            if rect is None:
                return outcome or FitOutcome("already_fit", "窗口已经是最合适的尺寸", det)
            logger.info(
                "视频适配 第%d轮 hwnd=0x%X 比例=%.3f(吸附 %.3f) %s -> %s",
                round_no + 1,
                current.hwnd,
                det.ratio,
                det.snapped_ratio,
                current.rect,
                rect,
            )
            self._set_rect(current.hwnd, rect)
            outcome = FitOutcome(
                "applied", f"已按视频比例 {_ratio_text(det.snapped_ratio)} 调整窗口", det, rect
            )
            self._sleep(_SETTLE_S)  # 页面按新尺寸重排后再复核
            current = self._get_window(current.hwnd)
        return outcome or FitOutcome("error", "视频适配失败")
