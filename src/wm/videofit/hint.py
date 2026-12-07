"""视频黑边提示：前台窗口在播视频且带持续黑边时，通知界面弹出“一键适配”卡片。

为什么要克制：每次检测都要截 7 帧（约 1.4 s），所以
- 只看前台窗口，且标题或进程像“视频”（见 ``looks_like_video``）才截图；
- 隐私应用（``local_only``）永不截图；
- 要**连续两次**检测都有黑边才提示，避免转场、暗场景误报；
- 提示过一次的窗口冷却 ``COOLDOWN_S`` 秒，用户忽略后不会反复打扰。

所有对 Windows 的依赖都由构造参数注入，单元测试用假函数 + 假时钟，不起线程也能走完流程
（直接调用 ``tick()``）。
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, Final

from wm.types import Rect, WindowInfo
from wm.videofit.plan import plan_window_rect
from wm.videofit.runner import FRAME_COUNT, FRAME_INTERVAL_S, MIN_CONFIDENCE

if TYPE_CHECKING:
    import numpy as np

    from wm.videofit.detect import VideoDetection

logger = logging.getLogger(__name__)

POLL_INTERVAL_S: Final[float] = 4.0
# 连续几次检测都有黑边才提示
REQUIRED_HITS: Final[int] = 2
# 提示过（无论用户接受还是忽略）的窗口，这段时间内不再提示
COOLDOWN_S: Final[float] = 15 * 60
# 省下的窗口面积不到这个比例就不值得打扰
MIN_SAVING: Final[float] = 0.08
# 同一窗口同一原因的诊断日志最短间隔（秒），避免每 4 秒刷一条
LOG_INTERVAL_S: Final[float] = 60.0

_VIDEO_PROCESSES: Final[frozenset[str]] = frozenset(
    {
        "vlc.exe",
        "potplayermini64.exe",
        "potplayermini.exe",
        "mpv.exe",
        "wmplayer.exe",
        "kmplayer.exe",
    }
)
_BROWSER_PROCESSES: Final[frozenset[str]] = frozenset(
    {"msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe"}
)
_VIDEO_TITLE_WORDS: Final[tuple[str, ...]] = (
    "bilibili",
    "哔哩哔哩",
    "youtube",
    "netflix",
    "twitch",
    "腾讯视频",
    "爱奇艺",
    "优酷",
    "抖音",
    "直播",
    "视频",
    "video",
    "player",
    "播放",
)


def looks_like_video(win: WindowInfo) -> bool:
    """标题或进程像视频播放：专用播放器，或浏览器标题含视频站关键词。"""
    proc = win.process_name.strip().lower()
    if proc in _VIDEO_PROCESSES:
        return True
    if proc in _BROWSER_PROCESSES:
        title = win.title.lower()
        return any(word in title for word in _VIDEO_TITLE_WORDS)
    return False


@dataclass(frozen=True)
class VideoHint:
    """一次提示的内容：哪个窗口、适配后的目标矩形、省下的面积比例。"""

    win: WindowInfo
    detection: VideoDetection
    rect: Rect
    saving: float


CaptureFn = Callable[[int], "np.ndarray[Any, Any]"]
HintFn = Callable[[VideoHint], None]


class VideoHintWatcher:
    """后台低频轮询前台窗口，发现持续黑边就调用 ``on_hint``（在工作线程里调用）。"""

    def __init__(
        self,
        *,
        capture_fn: CaptureFn,
        get_foreground_fn: Callable[[], WindowInfo | None],
        is_maximized_fn: Callable[[int], bool],
        on_hint: HintFn,
        enabled_getter: Callable[[], bool],
        busy_getter: Callable[[], bool] = lambda: False,
        local_only_getter: Callable[[], frozenset[str]] = lambda: frozenset(),
        clock: Callable[[], float] = time.monotonic,
        sleep_fn: Callable[[float], None] = time.sleep,
    ) -> None:
        self._capture = capture_fn
        self._get_foreground = get_foreground_fn
        self._is_maximized = is_maximized_fn
        self._on_hint = on_hint
        self._enabled = enabled_getter
        self._busy = busy_getter
        self._local_only = local_only_getter
        self._clock = clock
        self._sleep = sleep_fn
        self._hits: dict[int, int] = {}
        self._cooldown_until: dict[int, float] = {}
        self._last_logged: dict[tuple[int, str], float] = {}
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None

    # -- 生命周期 -----------------------------------------------------------

    def start(self) -> None:
        if self._thread is not None:
            return
        self._stop.clear()
        self._thread = threading.Thread(target=self._loop, name="videofit-hint", daemon=True)
        self._thread.start()

    def stop(self) -> None:
        self._stop.set()
        self._thread = None

    def _loop(self) -> None:
        while not self._stop.wait(POLL_INTERVAL_S):
            try:
                self.tick()
            except Exception:
                logger.exception("视频黑边提示检测出错（忽略，下一轮继续）")

    def suppress(self, hwnd: int) -> None:
        """用户已经适配过或主动处理过该窗口：开始冷却。"""
        self._cooldown_until[hwnd] = self._clock() + COOLDOWN_S
        self._hits.pop(hwnd, None)

    def _note(self, hwnd: int, reason: str) -> None:
        """记一条“这一轮为什么没提示”的诊断日志（同窗口同原因 60 秒一条）。"""
        now = self._clock()
        key = (hwnd, reason)
        if now - self._last_logged.get(key, -LOG_INTERVAL_S) < LOG_INTERVAL_S:
            return
        self._last_logged[key] = now
        logger.info("视频黑边提示未触发 hwnd=0x%X：%s", hwnd, reason)

    # -- 一轮检测 -----------------------------------------------------------

    def tick(self) -> VideoHint | None:
        """检测一次；这一轮触发了提示就返回它（便于测试）。"""
        if not self._enabled() or self._busy():
            return None
        win = self._get_foreground()
        if win is None or not looks_like_video(win):
            self._hits.clear()
            return None
        hwnd = win.hwnd
        if win.process_name.strip().lower() in self._local_only():
            return None
        if self._cooldown_until.get(hwnd, 0.0) > self._clock():
            return None
        res = win.monitor.resolution
        if self._is_maximized(hwnd) or (win.rect.width >= res[0] and win.rect.height >= res[1]):
            self._note(hwnd, "窗口已最大化或铺满屏幕")
            return None  # 最大化 / 全屏改不了窗口大小

        from wm.videofit.detect import detect_video_rect

        frames: list[np.ndarray[Any, Any]] = []
        for i in range(FRAME_COUNT):
            if i:
                self._sleep(FRAME_INTERVAL_S)
            frames.append(self._capture(hwnd))
        det = detect_video_rect(frames)
        if det is None:
            self._hits.pop(hwnd, None)
            self._note(hwnd, "没找到画面（画面静止、整屏黑或页面不像播放器）")
            return None
        if not det.has_bars or det.confidence < MIN_CONFIDENCE:
            self._hits.pop(hwnd, None)
            self._note(hwnd, f"无黑边或置信度低（has_bars={det.has_bars} 置信度={det.confidence}）")
            return None
        rect = plan_window_rect(
            win.rect, det.region, det.video, det.snapped_ratio, win.monitor.work_area
        )
        if rect is None:
            self._hits.pop(hwnd, None)
            self._note(hwnd, "算不出更合适的窗口尺寸")
            return None
        saving = 1.0 - (rect.width * rect.height) / max(1, win.rect.width * win.rect.height)
        if saving < MIN_SAVING:
            self._hits.pop(hwnd, None)
            self._note(hwnd, f"省下的面积只有 {saving:.0%}，不值得打扰")
            return None
        hits = self._hits.get(hwnd, 0) + 1
        if hits < REQUIRED_HITS:
            self._hits[hwnd] = hits
            return None
        self._hits.pop(hwnd, None)
        self._cooldown_until[hwnd] = self._clock() + COOLDOWN_S
        hint = VideoHint(win, det, rect, saving)
        logger.info(
            "视频黑边提示 hwnd=0x%X 比例=%.2f 省 %.0f%%", hwnd, det.snapped_ratio, saving * 100
        )
        self._on_hint(hint)
        return hint
