"""wm.videofit 检测与规划的单元测试（全部用合成帧，不依赖 Windows）。"""

from __future__ import annotations

from typing import Any

import numpy as np
import pytest

from wm.types import Rect
from wm.videofit.detect import detect_video_rect, snap_ratio
from wm.videofit.plan import FitMode, plan_window_rect

W, H = 960, 600


def _scene(seed: int, box: tuple[int, int, int, int], *, level: int = 120) -> np.ndarray[Any, Any]:
    """黑底，box=(x,y,w,h) 内是随机纹理（模拟动态视频）。"""
    rng = np.random.default_rng(seed)
    frame = np.zeros((H, W, 3), np.uint8)
    x, y, w, h = box
    frame[y : y + h, x : x + w] = (
        rng.integers(0, level * 2, (h, w, 3), dtype=np.uint16).clip(0, 255).astype(np.uint8)
    )
    return frame


def _frames(box: tuple[int, int, int, int], n: int = 6, level: int = 120) -> list[Any]:
    return [_scene(i, box, level=level) for i in range(n)]


def test_letterbox_detected() -> None:
    # 960x600 窗口里放 16:9 画面：上下各有黑边
    vh = round(W * 9 / 16)
    top = (H - vh) // 2
    det = detect_video_rect(_frames((0, top, W, vh)))
    assert det is not None and det.has_bars
    assert det.video.height == pytest.approx(vh, abs=6)
    assert det.snapped_ratio == pytest.approx(16 / 9)


def test_pillarbox_detected() -> None:
    vw = round(H * 4 / 3)
    left = (W - vw) // 2
    det = detect_video_rect(_frames((left, 0, vw, H)))
    assert det is not None and det.has_bars
    assert det.snapped_ratio == pytest.approx(4 / 3)


def test_no_bars_when_video_fills_window() -> None:
    det = detect_video_rect(_frames((0, 0, W, H)))
    assert det is not None and not det.has_bars
    assert det.video.width == pytest.approx(W, abs=4)


def test_dark_scene_does_not_widen_bars() -> None:
    # 画面真实比例 16:9。多数帧上缘有一条很暗的区域，只有一帧是亮的：取最小值仍应得到真实边界
    vh = round(W * 9 / 16)
    top = (H - vh) // 2
    frames = _frames((0, top, W, vh))
    for f in frames[1:]:
        f[top : top + 40] = 0  # 暗场景：画面最上 40 行全黑
    det = detect_video_rect(frames)
    assert det is not None
    assert det.video.height == pytest.approx(vh, abs=6)


def test_window_border_does_not_break_detection() -> None:
    # 真机问题：截图四周有 1px 灰色窗口边框，曾导致整行/整列都不算黑
    vh = round(W * 9 / 16)
    top = (H - vh) // 2
    frames = _frames((0, top, W, vh))
    for f in frames:
        f[0, :] = f[-1, :] = f[:, 0] = f[:, -1] = 90
    det = detect_video_rect(frames)
    assert det is not None and det.has_bars
    assert det.video.height == pytest.approx(vh, abs=6)


def test_static_image_returns_none() -> None:
    frame = _scene(0, (0, 80, W, 440))
    assert detect_video_rect([frame.copy() for _ in range(6)]) is None


def test_all_black_returns_none() -> None:
    assert detect_video_rect([np.zeros((H, W, 3), np.uint8)] * 6) is None


def test_one_sided_bar_rejected() -> None:
    # 只有顶部有黑条（像控制条）：不采纳
    det = detect_video_rect(_frames((0, 90, W, H - 90)))
    assert det is not None and not det.has_bars


def test_browser_chrome_excluded() -> None:
    # 顶部 80 行是静态灰色工具栏，下面才是带黑边的视频
    vh = 440  # 区域高 520，上下黑边各 40
    frames = []
    for i in range(6):
        f = _scene(i, (0, 80 + 40, W, vh))  # 工具栏之下再留 40 行黑边
        f[:80] = 200
        frames.append(f)
    det = detect_video_rect(frames)
    assert det is not None and det.has_bars
    assert det.region.y == pytest.approx(80, abs=4)
    assert det.video.height == pytest.approx(vh, abs=6)


def test_too_few_or_mismatched_frames() -> None:
    assert detect_video_rect(_frames((0, 0, W, H), n=2)) is None
    a = _scene(0, (0, 0, W, H))
    assert detect_video_rect([a, a, a[:-10]]) is None


def test_snap_ratio() -> None:
    assert snap_ratio(1.78) == pytest.approx(16 / 9)
    assert snap_ratio(1.5) == 1.5


def test_plan_keep_width_removes_letterbox() -> None:
    window = Rect(100, 100, 1280, 900)
    region = Rect(0, 80, 1280, 820)  # 80 px 外壳
    video = Rect(0, 80 + 50, 1280, 720)
    out = plan_window_rect(window, region, video, 16 / 9, Rect(0, 0, 2560, 1400))
    assert out is not None
    assert out.width == 1280 and out.height == 720 + 80
    assert (out.x, out.y) == (100, 100)


def test_plan_clamps_to_work_area() -> None:
    window = Rect(0, 0, 1200, 800)
    region = Rect(0, 0, 1200, 800)
    video = Rect(0, 200, 1200, 400)
    out = plan_window_rect(window, region, video, 1.0, Rect(0, 0, 2560, 1000))
    assert out is not None
    assert out.height <= 1000 and out.width == out.height  # 1:1


def test_plan_noop_when_already_fit() -> None:
    window = Rect(0, 0, 1280, 720)
    region = Rect(0, 0, 1280, 720)
    assert plan_window_rect(window, region, region, 16 / 9, Rect(0, 0, 2560, 1400)) is None


def test_plan_keep_height_mode() -> None:
    window = Rect(0, 0, 1000, 600)
    region = Rect(0, 0, 1000, 600)
    video = Rect(250, 0, 450, 600)
    out = plan_window_rect(window, region, video, 0.75, Rect(0, 0, 2560, 1400), FitMode.KEEP_HEIGHT)
    assert out is not None and out.height == 600 and out.width == 450


# ---- runner ----
from wm.types import MonitorInfo, WindowInfo  # noqa: E402
from wm.videofit.runner import VideoFitRunner  # noqa: E402


def _win(rect: Rect) -> WindowInfo:
    mon = MonitorInfo(1, Rect(0, 0, 2560, 1400), 96, (2560, 1440))
    return WindowInfo(1, "msedge.exe", "Chrome_WidgetWin_1", "x", rect, mon, None)


def test_runner_applies_and_second_round_noop() -> None:
    vh = round(W * 9 / 16)
    top = (H - vh) // 2
    letterboxed = _frames((0, top, W, vh), n=7)
    full = _frames((0, 0, W, vh), n=7)
    seq = iter(letterboxed + full)
    applied: list[Rect] = []
    win = _win(Rect(100, 100, W, H))
    fitted = _win(Rect(100, 100, W, vh))
    runner = VideoFitRunner(
        capture_fn=lambda _h: next(seq),
        set_rect_fn=lambda _h, r: applied.append(r),
        get_window_fn=lambda _h: fitted,
        is_maximized_fn=lambda _h: False,
        notify=lambda _m: None,
        sleep_fn=lambda _s: None,
    )
    out = runner.run(win)
    assert out.status == "applied"
    assert applied and applied[0].width == W and applied[0].height == pytest.approx(vh, abs=6)


def test_runner_maximized_and_fullscreen() -> None:
    runner = VideoFitRunner(
        capture_fn=lambda _h: _scene(0, (0, 0, W, H)),
        set_rect_fn=lambda _h, _r: None,
        get_window_fn=lambda _h: _win(Rect(0, 0, 2560, 1440)),
        is_maximized_fn=lambda _h: True,
        notify=lambda _m: None,
        sleep_fn=lambda _s: None,
    )
    assert runner.run(_win(Rect(0, 0, 2560, 1400))).status == "maximized"
    runner2 = VideoFitRunner(
        capture_fn=lambda _h: _scene(0, (0, 0, W, H)),
        set_rect_fn=lambda _h, _r: None,
        get_window_fn=lambda _h: _win(Rect(0, 0, 2560, 1440)),
        is_maximized_fn=lambda _h: False,
        notify=lambda _m: None,
        sleep_fn=lambda _s: None,
    )
    frames = iter(_frames((0, 0, W, H), n=7))
    runner2._capture = lambda _h: next(frames)  # type: ignore[method-assign]
    assert runner2.run(_win(Rect(0, 0, 2560, 1440))).status == "fullscreen"


def test_letterbox_with_danmaku_progress_line_and_scrollbar() -> None:
    """真实播放器：黑边里有弹幕文字、底部进度细线、右侧滚动条，仍要认出上下黑边。"""
    vh = round(W * 9 / 16)
    top = (H - vh) // 2
    frames = _frames((0, top, W, vh))
    for i, f in enumerate(frames):
        f[10:22, 40 + 30 * i : 300 + 30 * i] = 200  # 顶部黑边里漂过的弹幕
        f[H - 2 :, : W * 3 // 4] = (200, 120, 0)  # 底部进度条
        f[:, W - 12 :] = 210  # 滚动条
    det = detect_video_rect(frames)
    assert det is not None and det.has_bars
    assert det.snapped_ratio == pytest.approx(16 / 9, rel=0.03)


def test_snap_ratio_tolerates_dark_edges_widening_the_picture() -> None:
    assert snap_ratio(1.866) == pytest.approx(16 / 9)  # 暗场景让画面看起来偏宽
    assert snap_ratio(1.75) == pytest.approx(16 / 9)
    assert snap_ratio(1.70) == pytest.approx(1.70)  # 偏窄超过 2%：不吸附
