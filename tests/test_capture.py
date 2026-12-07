"""wm.capture 的单元测试（可在 Linux 上运行，Windows 相关部分全部用假对象替代）。"""

from __future__ import annotations

import sys
import threading
import types
from dataclasses import replace
from functools import partial
from pathlib import Path
from typing import Any

import cv2
import numpy as np
import pytest

from wm import capture
from wm.capture import (
    DEFAULT_DIFF_THRESHOLD,
    CaptureUnavailableError,
    RawFrame,
    WindowCapturer,
    _SourceFrame,
    _wait_for_stable_core,
    _WgcSource,
    compute_crop_box,
    crop_to_visible,
    frame_diff,
    frame_matches_window,
    is_diff_plateau,
    is_mostly_black,
    save_debug_image,
)
from wm.types import Rect

# 典型 Win11 窗口：外框比可见边框左右各宽 7 px、下方高 7 px，顶部没有隐形边
OUTER = Rect(x=93, y=50, width=1214, height=807)
VISIBLE = Rect(x=100, y=50, width=1200, height=800)


@pytest.fixture(autouse=True)
def _reset_module_state() -> Any:
    """每个测试前后清空模块级会话缓存，避免测试之间互相影响。"""
    capture.close_all()
    capture._wgc_globally_unavailable = False
    capture._working_option_index = 0
    yield
    capture.close_all()
    capture._wgc_globally_unavailable = False
    capture._working_option_index = 0


def _text_like_image(width: int = 1280, height: int = 720) -> np.ndarray[Any, Any]:
    """白底上画几行“文字”（黑色小块），模拟真实窗口画面。"""
    img = np.full((height, width, 3), 255, dtype=np.uint8)
    rng = np.random.default_rng(42)
    for row in range(40, height - 40, 28):
        for col in range(20, width - 200, 12):
            if rng.random() < 0.7:
                img[row : row + 14, col : col + 8] = 30
    return img


# ---------------------------------------------------------------------------
# 导入
# ---------------------------------------------------------------------------


def test_module_imports_without_windows_packages() -> None:
    # 仅导入不应拉起 windows_capture（Linux 上也没有安装）
    assert "windows_capture" not in sys.modules
    assert callable(capture.capture_window)
    assert callable(capture.wait_for_stable)


# ---------------------------------------------------------------------------
# 裁剪
# ---------------------------------------------------------------------------


def test_crop_box_frame_equals_visible_means_no_crop() -> None:
    assert compute_crop_box(1200, 800, OUTER, VISIBLE) == (0, 0, 1200, 800)


def test_crop_box_frame_equals_outer_uses_invisible_border_offset() -> None:
    assert compute_crop_box(1214, 807, OUTER, VISIBLE) == (7, 0, 1200, 800)


def test_crop_box_maximized_window_outer_beyond_screen() -> None:
    outer = Rect(x=-8, y=-8, width=2576, height=1416)
    visible = Rect(x=0, y=0, width=2560, height=1400)
    assert compute_crop_box(2576, 1416, outer, visible) == (8, 8, 2560, 1400)


def test_crop_box_clamps_offset_when_frame_slightly_larger() -> None:
    # 帧只比可见区域大 3 px，而偏移是 7 px：起点被夹到 3，结果仍在帧内
    x, y, w, h = compute_crop_box(1203, 805, OUTER, VISIBLE)
    assert (x, w) == (3, 1200)
    assert (y, h) == (0, 800)
    assert x + w <= 1203 and y + h <= 805


def test_crop_box_frame_smaller_than_visible_keeps_whole_frame() -> None:
    assert compute_crop_box(1000, 700, OUTER, VISIBLE) == (0, 0, 1000, 700)


def test_crop_box_negative_offset_is_clamped_to_zero() -> None:
    outer = Rect(x=100, y=100, width=1220, height=820)
    visible = Rect(x=90, y=95, width=1200, height=800)
    assert compute_crop_box(1220, 820, outer, visible) == (0, 0, 1200, 800)


def test_crop_box_degenerate_sizes() -> None:
    assert compute_crop_box(0, 0, OUTER, VISIBLE) == (0, 0, 0, 0)
    assert compute_crop_box(10, 10, OUTER, Rect(0, 0, 0, 0)) == (0, 0, 0, 0)


def test_frame_matches_window_is_strict() -> None:
    assert frame_matches_window(1214, 807, OUTER, VISIBLE)
    assert frame_matches_window(1200, 800, OUTER, VISIBLE)
    # 改尺寸前留下的旧帧（只差几个像素）也必须被拒绝
    assert not frame_matches_window(1206, 807, OUTER, VISIBLE)
    assert not frame_matches_window(1214, 806, OUTER, VISIBLE)
    assert not frame_matches_window(1400, 900, OUTER, VISIBLE)


def test_crop_to_visible_converts_bgra_and_copies() -> None:
    bgra = np.zeros((807, 1214, 4), dtype=np.uint8)
    bgra[:, :, 3] = 255
    bgra[0:800, 7:1207, 0:3] = (10, 20, 30)  # 可见区域
    out = crop_to_visible(bgra, OUTER, VISIBLE)
    assert out.shape == (800, 1200, 3)
    assert out.dtype == np.uint8
    assert out.flags["C_CONTIGUOUS"]
    assert np.all(out == np.array([10, 20, 30], dtype=np.uint8))
    bgra[:] = 99  # 修改原缓冲区不应影响结果（模拟 GPU 映射内存被释放/复用）
    assert np.all(out == np.array([10, 20, 30], dtype=np.uint8))


def test_crop_to_visible_bgr_input_without_crop() -> None:
    img = _text_like_image(1200, 800)
    out = crop_to_visible(img, OUTER, VISIBLE)
    assert out.shape == (800, 1200, 3)
    assert np.array_equal(out, img)
    assert out is not img


# ---------------------------------------------------------------------------
# 帧差与黑屏
# ---------------------------------------------------------------------------


def test_frame_diff_identical_is_zero() -> None:
    img = _text_like_image()
    assert frame_diff(img, img.copy()) == 0.0


def test_frame_diff_different_shapes_is_one() -> None:
    assert frame_diff(np.zeros((10, 10, 3), np.uint8), np.zeros((10, 11, 3), np.uint8)) == 1.0


def test_frame_diff_full_inversion_is_one() -> None:
    black = np.zeros((100, 400, 3), np.uint8)
    white = np.full((100, 400, 3), 255, np.uint8)
    assert frame_diff(black, white) == pytest.approx(1.0)


def test_frame_diff_blinking_cursor_counts_as_stable() -> None:
    a = _text_like_image(2560, 1440)
    b = a.copy()
    b[700:720, 300:302] = 0  # 2×20 px 的文字光标
    c = a.copy()
    c[700:720, 300:310] = 0  # 粗一点的块状光标
    assert 0.0 < frame_diff(a, b) < DEFAULT_DIFF_THRESHOLD
    assert frame_diff(a, c) < DEFAULT_DIFF_THRESHOLD


def test_frame_diff_layout_change_is_unstable() -> None:
    a = _text_like_image()
    # 重新排版：整块文字向下移动 14 px
    b = np.full_like(a, 255)
    b[14:, :] = a[:-14, :]
    assert frame_diff(a, b) > DEFAULT_DIFF_THRESHOLD * 5


def test_frame_diff_accepts_bgra_and_gray() -> None:
    a = _text_like_image(400, 300)
    a4 = cv2.cvtColor(a, cv2.COLOR_BGR2BGRA)
    assert frame_diff(a4, a4.copy()) == 0.0
    g = cv2.cvtColor(a, cv2.COLOR_BGR2GRAY)
    assert frame_diff(g, 255 - g) > 0.5


def test_frame_diff_empty_images() -> None:
    empty = np.zeros((0, 0, 3), np.uint8)
    assert frame_diff(empty, empty.copy()) == 0.0


def test_is_mostly_black() -> None:
    assert is_mostly_black(np.zeros((600, 800, 3), np.uint8))
    assert is_mostly_black(np.zeros((0, 0, 3), np.uint8))
    # 深色终端背景（Campbell 配色约为 12）不算黑屏
    assert not is_mostly_black(np.full((600, 800, 3), 12, np.uint8))
    # 正常白底画面
    assert not is_mostly_black(_text_like_image())
    # 几乎全黑，只有极少亮点：仍判为黑屏
    img = np.zeros((600, 800, 3), np.uint8)
    img[0:4, 0:8] = 255
    assert is_mostly_black(img)
    # 一半有内容
    img[:300] = 200
    assert not is_mostly_black(img)


def test_is_mostly_black_ignores_alpha_and_handles_gray() -> None:
    bgra = np.zeros((100, 100, 4), np.uint8)
    bgra[:, :, 3] = 255
    assert is_mostly_black(bgra)
    assert is_mostly_black(np.zeros((100, 100), np.uint8))
    assert not is_mostly_black(np.full((100, 100), 128, np.uint8))


# ---------------------------------------------------------------------------
# 调试图片
# ---------------------------------------------------------------------------


def test_save_debug_image_writes_png_under_localappdata(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    img = _text_like_image(64, 48)
    path = save_debug_image(img, "probe-1200x800")
    assert path is not None
    assert path.parent == tmp_path / "AdaptiveWM" / "debug"
    assert path.suffix == ".png"
    assert "probe-1200x800" in path.name
    decoded = cv2.imdecode(np.frombuffer(path.read_bytes(), np.uint8), cv2.IMREAD_COLOR)
    assert decoded is not None
    assert np.array_equal(decoded, img)


def test_save_debug_image_sanitizes_tag(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    path = save_debug_image(np.zeros((4, 4, 3), np.uint8), "../../evil/名字 tag")
    assert path is not None
    assert path.parent == tmp_path / "AdaptiveWM" / "debug"
    assert ".." not in path.name and "/" not in path.name
    # 连续保存不会互相覆盖
    path2 = save_debug_image(np.zeros((4, 4, 3), np.uint8), "../../evil/名字 tag")
    assert path2 is not None and path2 != path


def test_save_debug_image_falls_back_to_home(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv("LOCALAPPDATA", raising=False)
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    path = save_debug_image(np.zeros((4, 4, 3), np.uint8), "x")
    assert path is not None
    assert path.parent == tmp_path / "AppData" / "Local" / "AdaptiveWM" / "debug"


def test_save_debug_image_empty_returns_none(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    assert save_debug_image(np.zeros((0, 0, 3), np.uint8), "x") is None
    assert not (tmp_path / "AdaptiveWM").exists()


def test_save_debug_image_write_failure_returns_none(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    blocker = tmp_path / "file"
    blocker.write_text("not a dir")
    monkeypatch.setenv("LOCALAPPDATA", str(blocker))  # 目录无法创建
    assert save_debug_image(np.zeros((4, 4, 3), np.uint8), "x") is None


def test_save_debug_image_disabled_writes_nothing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    assert save_debug_image(np.zeros((4, 4, 3), np.uint8), "x", enabled=False) is None
    assert not (tmp_path / "AdaptiveWM").exists()


def test_cleanup_debug_images_respects_24h_boundary(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    import os

    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    # 目录不存在时不创建且返回 0
    assert capture.cleanup_debug_images(now=100_000.0) == 0
    debug = capture.debug_dir()
    assert not debug.exists()

    debug.mkdir(parents=True)
    now = 200_000.0
    expired = debug / "expired.png"
    boundary = debug / "boundary.png"
    fresh = debug / "fresh.png"
    non_png = debug / "keep.txt"
    for p in (expired, boundary, fresh, non_png):
        p.write_bytes(b"data")
    os.utime(expired, (now - 86401.0, now - 86401.0))
    os.utime(boundary, (now - 86400.0, now - 86400.0))
    os.utime(fresh, (now - 100.0, now - 100.0))
    os.utime(non_png, (now - 99999.0, now - 99999.0))

    assert capture.cleanup_debug_images(now=now) == 1
    assert not expired.exists()
    assert boundary.exists()
    assert fresh.exists()
    assert non_png.exists()


# ---------------------------------------------------------------------------
# wait_for_stable 控制流：假时钟 + 假帧来源
# ---------------------------------------------------------------------------


class FakeClock:
    def __init__(self) -> None:
        self.now = 0.0
        self.sleeps: list[float] = []

    def __call__(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        assert seconds >= 0
        self.sleeps.append(seconds)
        self.now += seconds


class FakeSource:
    """按时间表“送帧”的假来源，语义与 _WgcSource 相同：只在有新帧时返回。"""

    def __init__(self, clock: FakeClock, schedule: list[tuple[float, Any]]) -> None:
        self.clock = clock
        # (到达时间, 图像或 None)，seq 从 1 开始
        self.frames = [
            _SourceFrame(seq=i + 1, timestamp=t, image=img) for i, (t, img) in enumerate(schedule)
        ]
        self.calls = 0

    def _latest_newer(self, after_seq: int, at: float) -> _SourceFrame | None:
        arrived = [f for f in self.frames if f.timestamp <= at and f.seq > after_seq]
        return arrived[-1] if arrived else None

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> _SourceFrame | None:
        self.calls += 1
        frame = self._latest_newer(after_seq, self.clock.now)
        if frame is not None:
            return frame
        upcoming = [
            f
            for f in self.frames
            if f.seq > after_seq
            and self.clock.now < f.timestamp <= self.clock.now + timeout_ms / 1000
        ]
        if upcoming:
            self.clock.now = upcoming[0].timestamp
            return self._latest_newer(after_seq, self.clock.now)
        self.clock.now += max(timeout_ms, 0) / 1000
        return None


def _run(source: Any, clock: FakeClock, max_ms: float = 400, settle_ms: float = 80) -> Any:
    return _wait_for_stable_core(
        source,
        max_ms=max_ms,
        diff_threshold=DEFAULT_DIFF_THRESHOLD,
        settle_ms=settle_ms,
        clock=clock,
        sleep=clock.sleep,
    )


def test_stable_static_window_returns_after_settle() -> None:
    clock = FakeClock()
    a = _text_like_image(320, 200)
    source = FakeSource(clock, [(0.0, a)])
    result = _run(source, clock)
    assert result is a
    assert clock.now == pytest.approx(0.08)


def test_stable_old_frame_returns_immediately() -> None:
    # 最新帧早在 1 秒前到达、尺寸也对：画面早已静止，不必再等
    clock = FakeClock()
    clock.now = 1.0
    a = _text_like_image(320, 200)
    source = FakeSource(clock, [(0.0, a)])
    assert _run(source, clock) is a
    assert clock.now == pytest.approx(1.0)


def test_stable_skips_stale_size_frames_and_waits_for_repaint() -> None:
    clock = FakeClock()
    a = _text_like_image(320, 200)
    shifted = np.full_like(a, 255)
    shifted[20:, :] = a[:-20, :]
    final = shifted.copy()
    schedule: list[tuple[float, Any]] = [
        (0.0, None),  # 改尺寸前的旧帧（尺寸不符）
        (0.05, a),  # 新尺寸的第一帧，内容还在重排
        (0.07, shifted),  # 重排后
        (0.09, final),  # 之后保持不变（与 shifted 相同内容）
    ]
    source = FakeSource(clock, schedule)
    result = _run(source, clock)
    assert result is not None
    assert np.array_equal(result, shifted)
    assert clock.now <= 0.4


def test_stable_irregular_changes_time_out_with_latest_frame() -> None:
    # 每 70 ms 一帧、变化幅度忽大忽小（真正的重排/加载中），既不收敛也不成平台期
    clock = FakeClock()
    levels = [0, 200, 180, 30, 40, 240, 230, 20, 30, 250]  # 帧差大小交替
    frames: list[tuple[float, Any]] = []
    t = 0.0
    for level in levels:
        frames.append((t, np.full((50, 80, 3), level, np.uint8)))
        t += 0.07
    source = FakeSource(clock, frames)
    result = _run(source, clock, max_ms=400)
    assert clock.now == pytest.approx(0.4, abs=0.02)
    assert result is not None
    # 返回的是超时前拿到的最近一帧
    latest_seen = [img for ts, img in frames if ts <= clock.now][-1]
    assert np.array_equal(result, latest_seen)


def _video_tile_frames(count: int, interval: float) -> list[tuple[float, Any]]:
    """文字页面中嵌一个每帧都在变的“视频小窗”（随机噪声），模拟 B 站播放器或动态缩略图。"""
    base = _text_like_image(640, 400)
    rng = np.random.default_rng(7)
    frames: list[tuple[float, Any]] = []
    for i in range(count):
        img = base.copy()
        img[50:200, 300:560] = rng.integers(0, 256, size=(150, 260, 3), dtype=np.uint8)
        frames.append((i * interval, img))
    return frames


def test_stable_video_tile_plateau_returns_early() -> None:
    clock = FakeClock()
    source = FakeSource(clock, _video_tile_frames(60, 1 / 60))
    result = _run(source, clock, max_ms=1000)
    assert result is not None and result.shape == (400, 640, 3)
    # 需要 3 次比较（每次间隔 settle 80 ms），远早于 1000 ms 的上限
    assert 0.2 <= clock.now < 0.4


def test_stable_video_plateau_respects_hard_cap() -> None:
    clock = FakeClock()
    source = FakeSource(clock, _video_tile_frames(60, 1 / 60))
    result = _run(source, clock, max_ms=150)
    assert result is not None
    assert clock.now == pytest.approx(0.15, abs=0.02)


def _run_min_wait(source: Any, clock: FakeClock, max_ms: float, min_wait_ms: float) -> Any:
    return _wait_for_stable_core(
        source,
        max_ms=max_ms,
        diff_threshold=DEFAULT_DIFF_THRESHOLD,
        settle_ms=80,
        clock=clock,
        sleep=clock.sleep,
        min_wait_ms=min_wait_ms,
    )


def test_stable_min_wait_delays_static_result() -> None:
    clock = FakeClock()
    a = _text_like_image(320, 200)
    assert _run_min_wait(FakeSource(clock, [(0.0, a)]), clock, 400, 120) is a
    assert clock.now == pytest.approx(0.12)


def test_stable_min_wait_catches_late_reflow() -> None:
    a = _text_like_image(320, 200)
    reflowed = np.full_like(a, 255)
    reflowed[30:, :] = a[:-30, :]
    schedule: list[tuple[float, Any]] = [(0.0, a), (0.1, reflowed)]  # 100 ms 后才重排

    clock = FakeClock()
    early = _run(FakeSource(clock, schedule), clock)
    assert early is a  # 不设最短等待：在重排之前就判定稳定了

    clock = FakeClock()
    late = _run_min_wait(FakeSource(clock, schedule), clock, 400, 120)
    assert late is not None and np.array_equal(late, reflowed)
    assert clock.now == pytest.approx(0.18)


def test_stable_min_wait_longer_than_max_is_capped() -> None:
    clock = FakeClock()
    a = _text_like_image(320, 200)
    assert _run_min_wait(FakeSource(clock, [(0.0, a)]), clock, 200, 1000) is a
    assert clock.now <= 0.2 + 1e-9


def test_is_diff_plateau() -> None:
    assert is_diff_plateau([0.05, 0.06, 0.055])
    assert is_diff_plateau([0.9, 0.2, 0.05, 0.06, 0.055])  # 只看最近 3 次
    assert not is_diff_plateau([0.05, 0.06])  # 次数不够
    assert not is_diff_plateau([0.2, 0.05, 0.02])  # 逐渐收敛（重排）不是平台期
    assert not is_diff_plateau([0.05, 0.1, 0.05])
    assert not is_diff_plateau([0.0, 0.0, 0.0])
    assert is_diff_plateau([0.1, 0.13, 0.1], tolerance=0.3)
    assert not is_diff_plateau([0.1, 0.2, 0.1], tolerance=0.3)


def test_stable_blinking_cursor_is_stable() -> None:
    clock = FakeClock()
    base = _text_like_image(640, 400)
    blink = base.copy()
    blink[100:118, 50:52] = 0
    frames: list[tuple[float, Any]] = [(i * 0.03, base if i % 2 == 0 else blink) for i in range(40)]
    source = FakeSource(clock, frames)
    result = _run(source, clock)
    assert result is not None
    assert clock.now < 0.2  # 第一轮比较就判定稳定


def test_stable_no_frames_returns_none_at_deadline() -> None:
    clock = FakeClock()
    source = FakeSource(clock, [])
    assert _run(source, clock, max_ms=300) is None
    assert clock.now == pytest.approx(0.3)


def test_stable_only_stale_frames_returns_none() -> None:
    clock = FakeClock()
    source = FakeSource(clock, [(0.0, None), (0.1, None), (0.2, None)])
    assert _run(source, clock) is None
    assert clock.now == pytest.approx(0.4)


def test_stable_resets_reference_when_size_changes_again() -> None:
    clock = FakeClock()
    a = _text_like_image(320, 200)
    b = _text_like_image(300, 200)
    # a 之后窗口又被改了尺寸：出现尺寸不符的帧，随后是新尺寸的 b
    source = FakeSource(clock, [(0.0, a), (0.03, None), (0.2, b)])
    result = _run(source, clock)
    assert result is b
    assert clock.now == pytest.approx(0.28)


def test_stable_source_that_does_not_block_still_terminates() -> None:
    class NonBlocking:
        def wait_new_frame(self, after_seq: int, timeout_ms: float) -> None:
            return None

    clock = FakeClock()
    assert _run(NonBlocking(), clock, max_ms=50) is None
    assert clock.now == pytest.approx(0.05, abs=1e-3)


def test_printwindow_source_with_static_content() -> None:
    clock = FakeClock()
    img = _text_like_image(200, 100)
    grabs: list[int] = []

    def grab(hwnd: int) -> Any:
        grabs.append(hwnd)
        clock.now += 0.02  # 每次 PrintWindow 约 20 ms
        return img.copy()

    source = capture._PrintWindowSource(0x1234, grab_fn=grab, clock=clock)
    result = _run(source, clock)
    assert result is not None and np.array_equal(result, img)
    assert grabs == [0x1234, 0x1234]  # 一张参照帧 + 一张比较帧
    assert clock.now < 0.2


# ---------------------------------------------------------------------------
# WindowCapturer：用假的 windows_capture 模块
# ---------------------------------------------------------------------------


class FakeInternalControl:
    def __init__(self) -> None:
        self.stopped = False

    def stop(self) -> None:
        self.stopped = True


class FakeCaptureControl:
    def __init__(self) -> None:
        self.stop_calls = 0

    def stop(self) -> None:
        self.stop_calls += 1


class FakeFrame:
    def __init__(self, buffer: np.ndarray[Any, Any]) -> None:
        self.frame_buffer = buffer


class FakeWindowsCaptureModule:
    """模拟 windows_capture：Win10 上 draw_border=False 会启动失败。"""

    def __init__(self, border_supported: bool = False, fail_all: bool = False) -> None:
        self.border_supported = border_supported
        self.fail_all = fail_all
        self.attempts: list[dict[str, Any]] = []
        self.instances: list[Any] = []
        self.controls: list[FakeCaptureControl] = []
        module = self

        class WindowsCapture:
            def __init__(self, **kwargs: Any) -> None:
                module.attempts.append(kwargs)
                self.kwargs = kwargs
                self.frame_handler: Any = None
                self.closed_handler: Any = None

            def start_free_threaded(self) -> FakeCaptureControl:
                if module.fail_all:
                    raise RuntimeError("Capture session threw an exception: Unsupported")
                if self.kwargs["draw_border"] is False and not module.border_supported:
                    raise RuntimeError(
                        "Capture session threw an exception: BorderConfigUnsupported"
                    )
                module.instances.append(self)
                control = FakeCaptureControl()
                module.controls.append(control)
                return control

        self.WindowsCapture = WindowsCapture

    def deliver(self, buffer: np.ndarray[Any, Any]) -> FakeInternalControl:
        control = FakeInternalControl()
        self.instances[-1].frame_handler(FakeFrame(buffer), control)
        return control


@pytest.fixture
def fake_wc(monkeypatch: pytest.MonkeyPatch) -> FakeWindowsCaptureModule:
    module = FakeWindowsCaptureModule()
    monkeypatch.setitem(sys.modules, "windows_capture", module)
    return module


def test_capturer_falls_back_when_border_option_unsupported(
    fake_wc: FakeWindowsCaptureModule,
) -> None:
    cap = WindowCapturer(0x10)
    cap.start()
    assert cap.is_alive
    assert fake_wc.attempts[0] == {
        "cursor_capture": False,
        "draw_border": False,
        "window_hwnd": 0x10,
    }
    assert fake_wc.attempts[1]["draw_border"] is None
    assert fake_wc.instances[-1].kwargs["cursor_capture"] is False
    cap.close()


def test_capturer_uses_no_border_when_supported(fake_wc: FakeWindowsCaptureModule) -> None:
    fake_wc.border_supported = True
    with WindowCapturer(0x10):
        assert len(fake_wc.attempts) == 1


def test_capturer_start_failure_raises(fake_wc: FakeWindowsCaptureModule) -> None:
    fake_wc.fail_all = True
    with pytest.raises(CaptureUnavailableError):
        WindowCapturer(0x10).start()
    assert len(fake_wc.attempts) == len(capture._SESSION_OPTION_ATTEMPTS)


def test_capturer_missing_package_raises(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setitem(sys.modules, "windows_capture", None)
    with pytest.raises(CaptureUnavailableError) as info:
        WindowCapturer(0x10).start()
    assert isinstance(info.value.__cause__, ImportError)


def test_capturer_keeps_zero_copy_reference_and_counts(
    fake_wc: FakeWindowsCaptureModule,
) -> None:
    cap = WindowCapturer(0x10)
    cap.start()
    assert cap.latest() is None
    buffer = np.full((4, 6, 4), 7, np.uint8)
    fake_wc.deliver(buffer)
    frame = cap.latest()
    assert frame is not None
    assert frame.seq == 1 and cap.frame_count == 1
    # 回调里不复制：windows-capture 2.0.1 的视图自己持有映射内存
    assert frame.bgra is buffer
    # 需要独立副本时由 crop_to_visible 复制
    out = crop_to_visible(frame.bgra, Rect(0, 0, 6, 4), Rect(0, 0, 6, 4))
    assert not np.shares_memory(out, buffer)

    assert cap.wait_new_frame(0, 0) is frame
    assert cap.wait_new_frame(1, 0) is None
    fake_wc.deliver(np.full((4, 6, 4), 9, np.uint8))
    second = cap.wait_new_frame(1, 0)
    assert second is not None and second.seq == 2
    cap.close()


def test_capturer_remembers_working_option_index(fake_wc: FakeWindowsCaptureModule) -> None:
    WindowCapturer(0x10).start()
    assert len(fake_wc.attempts) == 2  # Win10：先失败一次再降级
    WindowCapturer(0x20).start()
    assert len(fake_wc.attempts) == 3  # 第二个会话直接用能工作的组合
    assert fake_wc.attempts[-1]["draw_border"] is None


def test_capturer_start_keeps_closed_if_window_closed_during_start(
    fake_wc: FakeWindowsCaptureModule,
) -> None:
    original = fake_wc.WindowsCapture.start_free_threaded

    def start_and_close(self: Any) -> FakeCaptureControl:
        control: FakeCaptureControl = original(self)
        self.closed_handler()  # 窗口在启动过程中就关闭了
        return control

    fake_wc.WindowsCapture.start_free_threaded = start_and_close  # type: ignore[method-assign]
    cap = WindowCapturer(0x10)
    cap.start()
    assert not cap.is_alive


def test_capturer_wait_new_frame_wakes_on_arrival(fake_wc: FakeWindowsCaptureModule) -> None:
    cap = WindowCapturer(0x10)
    cap.start()
    timer = threading.Timer(0.05, fake_wc.deliver, args=(np.zeros((2, 2, 4), np.uint8),))
    timer.start()
    try:
        frame = cap.wait_new_frame(0, 2000)
    finally:
        timer.join()
    assert frame is not None and frame.seq == 1
    cap.close()


def test_capturer_wait_times_out(fake_wc: FakeWindowsCaptureModule) -> None:
    cap = WindowCapturer(0x10)
    cap.start()
    assert cap.wait_new_frame(0, 20) is None
    cap.close()


def test_capturer_close_stops_once_and_wakes_waiters(fake_wc: FakeWindowsCaptureModule) -> None:
    cap = WindowCapturer(0x10)
    cap.start()
    result: list[Any] = []
    waiter = threading.Thread(target=lambda: result.append(cap.wait_new_frame(0, 5000)))
    waiter.start()
    cap.close()
    waiter.join(timeout=2)
    assert not waiter.is_alive()
    assert result == [None]
    cap.close()
    assert fake_wc.controls[-1].stop_calls == 1
    assert not cap.is_alive
    # 关闭后到达的帧被忽略
    fake_wc.deliver(np.zeros((2, 2, 4), np.uint8))
    assert cap.frame_count == 0


def test_capturer_window_closed_marks_dead(fake_wc: FakeWindowsCaptureModule) -> None:
    cap = WindowCapturer(0x10)
    cap.start()
    fake_wc.instances[-1].closed_handler()
    assert not cap.is_alive
    cap.close()


def test_capturer_idle_auto_stop(fake_wc: FakeWindowsCaptureModule) -> None:
    clock = FakeClock()
    cap = WindowCapturer(0x10, idle_stop_s=10.0, clock=clock)
    cap.start()
    clock.now = 5.0
    control = fake_wc.deliver(np.zeros((2, 2, 4), np.uint8))
    assert not control.stopped and cap.is_alive
    clock.now = 16.0  # 距离上次使用（t=0）已超过 10 s
    control = fake_wc.deliver(np.zeros((2, 2, 4), np.uint8))
    assert control.stopped
    assert not cap.is_alive
    cap.close()


def test_capturer_idle_watchdog_stops_without_frames(fake_wc: FakeWindowsCaptureModule) -> None:
    """窗口静止、没有新帧时，看门狗也要关掉会话（黄框不能一直留着）。"""
    clock = FakeClock()
    cap = WindowCapturer(0x10, idle_stop_s=10.0, clock=clock)
    cap.start()
    clock.now = 5.0
    assert not cap.stop_if_idle() and cap.is_alive
    clock.now = 16.0
    assert cap.stop_if_idle()
    assert not cap.is_alive
    cap.close()


def test_capturer_idle_timer_auto_stops_static_window(fake_wc: FakeWindowsCaptureModule) -> None:
    """真实独立定时器：窗口静止不再送帧时，到达空闲期限自动停止并释放最近帧内存。"""
    import time

    cap = WindowCapturer(0x10, idle_stop_s=0.06)
    cap.start()
    fake_wc.deliver(np.zeros((4, 4, 4), np.uint8))
    deadline = time.monotonic() + 1.5
    control = fake_wc.controls[-1]
    while not control.stop_calls and time.monotonic() < deadline:
        time.sleep(0.01)
    assert not cap.is_alive
    assert control.stop_calls == 1
    assert cap._latest is None


def test_capturer_idle_timer_reschedules_after_touch(fake_wc: FakeWindowsCaptureModule) -> None:
    """到达原截止时间时，根据最近一次取用时间安排新的截止。"""
    now = 0.0
    cap = WindowCapturer(0x10, idle_stop_s=60.0, clock=lambda: now)
    cap.start()
    try:
        first = cap._idle_timer
        assert first is not None and first.interval == 60.0
        now = 30.0
        cap.touch()
        now = 60.0
        cap._on_idle_timer()
        second = cap._idle_timer
        assert cap.is_alive
        assert first.finished.is_set() and second is not first
        assert second is not None and second.interval == 30.0

        now = 90.0
        cap._on_idle_timer()
        assert not cap.is_alive and cap._idle_timer is None
        assert fake_wc.controls[-1].stop_calls == 1
    finally:
        cap.close()


def test_idle_timer_clears_cached_capturer(
    fake_wc: FakeWindowsCaptureModule,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """空闲定时器自动停止会话时，应同步清理模块级 _cached_capturer 引用。"""
    import time

    orig_capturer = capture.WindowCapturer

    def _short_idle(hwnd: int, **kwargs: Any) -> WindowCapturer:
        kwargs.setdefault("idle_stop_s", 0.05)
        return orig_capturer(hwnd, **kwargs)

    monkeypatch.setattr(capture, "WindowCapturer", _short_idle)
    cap = capture._get_cached_capturer(0x10)
    assert cap is not None
    assert capture._cached_capturer is cap
    deadline = time.monotonic() + 1.5
    while capture._cached_capturer is not None and time.monotonic() < deadline:
        time.sleep(0.01)
    assert capture._cached_capturer is None
    assert not cap.is_alive


def test_capturer_closed_during_start_does_not_schedule_timer(
    fake_wc: FakeWindowsCaptureModule,
) -> None:
    """窗口在 start() 过程中已关闭时，不得再启动空闲定时器。"""
    original = fake_wc.WindowsCapture.start_free_threaded

    def start_and_close(self: Any) -> FakeCaptureControl:
        control: FakeCaptureControl = original(self)
        self.closed_handler()
        return control

    fake_wc.WindowsCapture.start_free_threaded = start_and_close  # type: ignore[method-assign]
    cap = WindowCapturer(0x10, idle_stop_s=10.0)
    cap.start()
    assert not cap.is_alive
    assert cap._idle_timer is None


def test_cache_replacement_can_wait_for_wgc_close_callback(
    fake_wc: FakeWindowsCaptureModule, monkeypatch: pytest.MonkeyPatch
) -> None:
    session = capture._get_cached_capturer(0x10)
    assert session is not None
    ready = threading.Event()
    allow_callback = threading.Event()
    joined: list[bool] = []
    callback = session._on_close
    assert callback is not None

    def delayed_callback(closed: WindowCapturer) -> None:
        ready.set()
        if allow_callback.wait(3):
            callback(closed)

    monkeypatch.setattr(session, "_on_close", delayed_callback)
    close_thread = threading.Thread(target=session._on_closed, daemon=True)

    def stop() -> None:
        allow_callback.set()
        close_thread.join(1)
        joined.append(not close_thread.is_alive())

    monkeypatch.setattr(fake_wc.controls[-1], "stop", stop)
    close_thread.start()
    try:
        assert ready.wait(2)
        assert capture._get_cached_capturer(0x20) is not None
        assert joined == [True]
    finally:
        allow_callback.set()
        close_thread.join(3)
        capture.close_all()


def test_idle_expiry_rejects_reuse_before_native_stop(
    fake_wc: FakeWindowsCaptureModule, monkeypatch: pytest.MonkeyPatch
) -> None:
    from wm import _capture_wgc

    now = 0.0
    cap = WindowCapturer(0x10, idle_stop_s=60, clock=lambda: now)
    cap.start()
    fake_wc.deliver(np.zeros((4, 4, 4), np.uint8))
    deadline_chosen = threading.Event()
    allow_stop = threading.Event()

    def pause_before_stop(*_args: object) -> None:
        deadline_chosen.set()
        allow_stop.wait(3)

    monkeypatch.setattr(_capture_wgc.logger, "debug", pause_before_stop)
    now = 60.0
    timer = threading.Thread(target=cap._on_idle_timer, daemon=True)
    timer.start()
    try:
        assert deadline_chosen.wait(2)
        assert not cap.is_alive
        assert not cap.try_touch()
        assert cap.wait_new_frame(0, 0) is None
    finally:
        allow_stop.set()
        timer.join(3)
        cap.close()
    assert fake_wc.controls[-1].stop_calls == 1


def test_capturer_callback_errors_are_swallowed(fake_wc: FakeWindowsCaptureModule) -> None:
    cap = WindowCapturer(0x10)
    cap.start()

    class BadFrame:
        @property
        def frame_buffer(self) -> Any:
            raise RuntimeError("mapped frame released")

    fake_wc.instances[-1].frame_handler(BadFrame(), FakeInternalControl())
    assert cap.frame_count == 0
    cap.close()


# ---------------------------------------------------------------------------
# _WgcSource：尺寸校验、裁剪、重绘推动
# ---------------------------------------------------------------------------


class FakeCapturer:
    def __init__(self, frames: list[RawFrame]) -> None:
        self.frames = frames
        self.waits: list[tuple[int, float]] = []

    @property
    def frame_count(self) -> int:
        return len(self.frames)

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> RawFrame | None:
        self.waits.append((after_seq, timeout_ms))
        newer = [f for f in self.frames if f.seq > after_seq]
        return newer[-1] if newer else None


def test_wgc_source_validates_and_crops() -> None:
    good = RawFrame(seq=2, timestamp=1.0, bgra=np.zeros((807, 1214, 4), np.uint8))
    stale = RawFrame(seq=1, timestamp=0.5, bgra=np.zeros((900, 1400, 4), np.uint8))
    nudges: list[int] = []
    source = _WgcSource(
        FakeCapturer([stale, good]),  # type: ignore[arg-type]
        0x10,
        rects_fn=lambda hwnd: (OUTER, VISIBLE),
        nudge_fn=nudges.append,
    )
    frame = source.wait_new_frame(0, 0)
    assert frame is not None and frame.seq == 2
    assert frame.image is not None and frame.image.shape == (800, 1200, 3)

    only_stale = _WgcSource(
        FakeCapturer([stale]),  # type: ignore[arg-type]
        0x10,
        rects_fn=lambda hwnd: (OUTER, VISIBLE),
        nudge_fn=nudges.append,
    )
    frame = only_stale.wait_new_frame(0, 0)
    assert frame is not None and frame.image is None
    assert nudges == []


def test_wgc_source_nudges_once_when_no_frames() -> None:
    nudges: list[int] = []
    capturer = FakeCapturer([])
    source = _WgcSource(
        capturer,  # type: ignore[arg-type]
        0x10,
        rects_fn=lambda hwnd: (OUTER, VISIBLE),
        nudge_fn=nudges.append,
    )
    assert source.wait_new_frame(0, 300) is None
    assert nudges == [0x10]
    assert capturer.waits == [(0, capture._NUDGE_AFTER_MS), (0, 300 - capture._NUDGE_AFTER_MS)]
    assert source.wait_new_frame(0, 300) is None
    assert nudges == [0x10]


# ---------------------------------------------------------------------------
# capture_window / wait_for_stable 的后端选择
# ---------------------------------------------------------------------------


@pytest.fixture
def win_stubs(monkeypatch: pytest.MonkeyPatch) -> dict[str, Any]:
    """把所有 Win32 调用换成假实现。"""
    state: dict[str, Any] = {
        "pw_image": _text_like_image(1200, 800),
        "pw_calls": 0,
    }

    def fake_pw(hwnd: int) -> Any:
        state["pw_calls"] += 1
        return state["pw_image"]

    monkeypatch.setattr(capture, "_check_capturable", lambda hwnd: None)
    monkeypatch.setattr(capture, "_get_window_rects", lambda hwnd: (OUTER, VISIBLE))
    monkeypatch.setattr(capture, "_capture_printwindow", fake_pw)
    monkeypatch.setattr(capture, "_nudge_redraw", lambda hwnd: None)
    return state


def _started_capturer(
    fake_wc: FakeWindowsCaptureModule, bgra: np.ndarray[Any, Any] | None
) -> WindowCapturer:
    cap = capture._get_cached_capturer(0x10)
    assert cap is not None
    if bgra is not None:
        fake_wc.deliver(bgra)
    return cap


def test_capture_window_uses_wgc_frame(
    fake_wc: FakeWindowsCaptureModule, win_stubs: dict[str, Any]
) -> None:
    bgra = cv2.cvtColor(_text_like_image(1214, 807), cv2.COLOR_BGR2BGRA)
    _started_capturer(fake_wc, bgra)
    image, backend = capture._capture_with_backend(0x10)
    assert backend == "wgc"
    assert image.shape == (800, 1200, 3)
    assert np.array_equal(image, bgra[0:800, 7:1207, :3])
    assert win_stubs["pw_calls"] == 0
    # 第二次调用复用同一个会话
    assert capture._get_cached_capturer(0x10) is capture._cached_capturer
    assert len(fake_wc.instances) == 1


def test_capture_window_black_wgc_falls_back_to_printwindow(
    fake_wc: FakeWindowsCaptureModule, win_stubs: dict[str, Any]
) -> None:
    _started_capturer(fake_wc, np.zeros((807, 1214, 4), np.uint8))
    image, backend = capture._capture_with_backend(0x10)
    assert backend == "printwindow"
    assert image is win_stubs["pw_image"]


def test_capture_window_both_black_keeps_wgc(
    fake_wc: FakeWindowsCaptureModule, win_stubs: dict[str, Any]
) -> None:
    win_stubs["pw_image"] = np.zeros((800, 1200, 3), np.uint8)
    _started_capturer(fake_wc, np.zeros((807, 1214, 4), np.uint8))
    image, backend = capture._capture_with_backend(0x10)
    assert backend == "wgc"
    assert image.shape == (800, 1200, 3)


def test_capture_window_without_wgc_uses_printwindow(
    monkeypatch: pytest.MonkeyPatch, win_stubs: dict[str, Any]
) -> None:
    monkeypatch.setitem(sys.modules, "windows_capture", None)
    image = capture.capture_window(0x10)
    assert image is win_stubs["pw_image"]
    assert capture._wgc_globally_unavailable  # 之后不再尝试导入


def test_capture_window_no_first_frame_disables_wgc_for_hwnd(
    fake_wc: FakeWindowsCaptureModule,
    win_stubs: dict[str, Any],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(capture, "_FIRST_FRAME_TIMEOUT_MS", 30.0)
    _started_capturer(fake_wc, None)
    image, backend = capture._capture_with_backend(0x10)
    assert backend == "printwindow"
    assert 0x10 in capture._wgc_disabled_hwnds
    assert fake_wc.controls[-1].stop_calls == 1
    # 之后同一窗口直接走 PrintWindow，不再新建会话
    capture._capture_with_backend(0x10)
    assert len(fake_wc.instances) == 1


def test_capture_window_stale_size_only_falls_back(
    fake_wc: FakeWindowsCaptureModule,
    win_stubs: dict[str, Any],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(capture, "_WGC_GIVE_UP_MS", 30.0)
    _started_capturer(fake_wc, np.full((900, 1400, 4), 200, np.uint8))
    image, backend = capture._capture_with_backend(0x10)
    assert backend == "printwindow"
    assert 0x10 not in capture._wgc_disabled_hwnds  # 收到过帧，WGC 本身是好的


def test_cached_capturer_switches_hwnd(
    fake_wc: FakeWindowsCaptureModule, win_stubs: dict[str, Any]
) -> None:
    first = capture._get_cached_capturer(0x10)
    second = capture._get_cached_capturer(0x20)
    assert first is not None and second is not None and first is not second
    assert not first.is_alive
    assert fake_wc.controls[0].stop_calls == 1
    capture.close_all()
    assert not second.is_alive
    assert capture._cached_capturer is None


def test_wait_for_stable_with_wgc(
    fake_wc: FakeWindowsCaptureModule, win_stubs: dict[str, Any]
) -> None:
    bgra = cv2.cvtColor(_text_like_image(1214, 807), cv2.COLOR_BGR2BGRA)
    _started_capturer(fake_wc, bgra)
    image = capture.wait_for_stable(0x10, max_ms=400, settle_ms=20)
    assert image.shape == (800, 1200, 3)
    assert win_stubs["pw_calls"] == 0


def test_wait_for_stable_without_wgc_uses_printwindow(
    monkeypatch: pytest.MonkeyPatch, win_stubs: dict[str, Any]
) -> None:
    monkeypatch.setitem(sys.modules, "windows_capture", None)
    image = capture.wait_for_stable(0x10, max_ms=200, settle_ms=10)
    assert image.shape == (800, 1200, 3)
    assert win_stubs["pw_calls"] == 2


def test_normal_capture_and_wait_never_write_to_disk(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, win_stubs: dict[str, Any]
) -> None:
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    monkeypatch.setitem(sys.modules, "windows_capture", None)
    _ = capture.capture_window(0x10)
    _ = capture.wait_for_stable(0x10, max_ms=200, settle_ms=10)
    assert list(tmp_path.rglob("*")) == []


# ---------------------------------------------------------------------------
# 窗口检查
# ---------------------------------------------------------------------------


class _FakeUser32:
    def __init__(self, valid: bool) -> None:
        self.valid = valid

    def IsWindow(self, hwnd: int) -> int:  # noqa: N802 - 与 Win32 函数同名
        return 1 if self.valid else 0


class _FakeLibs:
    def __init__(self, valid: bool) -> None:
        self.user32 = _FakeUser32(valid)


def _fake_winapi(monkeypatch: pytest.MonkeyPatch, *, valid: bool, minimized: bool) -> None:
    # wm.winapi 在模块顶层用了 ctypes.WINFUNCTYPE，Linux 上无法导入，因此整体替换为假模块
    fake = types.ModuleType("wm.winapi")
    fake._get_libs = lambda: _FakeLibs(valid=valid)  # type: ignore[attr-defined]
    fake.is_window_minimized = lambda hwnd: minimized  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "wm.winapi", fake)


def test_check_capturable_rejects_minimized(monkeypatch: pytest.MonkeyPatch) -> None:
    _fake_winapi(monkeypatch, valid=True, minimized=True)
    with pytest.raises(ValueError, match="最小化"):
        capture._check_capturable(0x10)


def test_check_capturable_rejects_invalid(monkeypatch: pytest.MonkeyPatch) -> None:
    _fake_winapi(monkeypatch, valid=False, minimized=False)
    with pytest.raises(ValueError, match="无效"):
        capture._check_capturable(0x10)
    with pytest.raises(ValueError):
        capture._check_capturable(0)


def test_check_capturable_accepts_normal_window(monkeypatch: pytest.MonkeyPatch) -> None:
    _fake_winapi(monkeypatch, valid=True, minimized=False)
    capture._check_capturable(0x10)


# ---------------------------------------------------------------------------
# WGC 尺寸始终不符：本次改用 PrintWindow，连续 3 次后停用
# ---------------------------------------------------------------------------


class ClockedCapturer:
    """只会送“旧尺寸帧”的假会话，等待时推进假时钟。"""

    def __init__(self, clock: FakeClock) -> None:
        self.clock = clock
        self.frames = [RawFrame(seq=1, timestamp=0.0, bgra=np.zeros((900, 1400, 4), np.uint8))]

    @property
    def frame_count(self) -> int:
        return len(self.frames)

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> RawFrame | None:
        newer = [f for f in self.frames if f.seq > after_seq]
        if newer:
            return newer[-1]
        self.clock.now += max(timeout_ms, 0) / 1000
        return None


def test_hybrid_switches_to_printwindow_when_wgc_size_never_matches() -> None:
    clock = FakeClock()
    nudges: list[int] = []
    wgc = _WgcSource(
        ClockedCapturer(clock),  # type: ignore[arg-type]
        0x10,
        rects_fn=lambda hwnd: (OUTER, VISIBLE),
        nudge_fn=nudges.append,
    )
    pw_image = _text_like_image(1200, 800)
    pw_calls: list[float] = []

    def grab(hwnd: int) -> Any:
        pw_calls.append(clock.now)
        return pw_image

    pw = capture._PrintWindowSource(0x10, grab_fn=grab, clock=clock)
    source = capture._HybridSource(wgc, pw, give_up_ms=capture._WGC_GIVE_UP_MS, clock=clock)
    result = _run(source, clock)
    assert result is pw_image
    assert source.switched
    assert nudges == [0x10]  # 先推过一次重绘
    assert pw_calls[0] == pytest.approx(0.22)  # 推重绘 120 ms + 再等 100 ms 后才切换
    assert clock.now == pytest.approx(0.30)  # 再等一个 settle 确认稳定，仍在 max_ms 内
    assert not wgc.matched_any and wgc.frames_seen >= 1
    assert wgc.last_mismatch is not None and wgc.last_mismatch[:2] == (1400, 900)


def test_hybrid_keeps_wgc_once_matched() -> None:
    clock = FakeClock()
    cap = ClockedCapturer(clock)
    cap.frames = [RawFrame(seq=1, timestamp=0.0, bgra=np.zeros((807, 1214, 4), np.uint8))]
    wgc = _WgcSource(
        cap,  # type: ignore[arg-type]
        0x10,
        rects_fn=lambda hwnd: (OUTER, VISIBLE),
        nudge_fn=lambda hwnd: None,
    )

    def grab(hwnd: int) -> Any:
        raise AssertionError("不应调用 PrintWindow")

    pw = capture._PrintWindowSource(0x10, grab_fn=grab, clock=clock)
    source = capture._HybridSource(wgc, pw, give_up_ms=10, clock=clock)
    result = _run(source, clock)
    assert result is not None and result.shape == (800, 1200, 3)
    assert not source.switched


def _use_fake_wgc_wait_clock(cap: WindowCapturer, monkeypatch: pytest.MonkeyPatch) -> None:
    """保留真实的帧队列；让超时不受 CI 线程调度影响。"""
    clock = FakeClock()
    poll_frame = cap.wait_new_frame

    def wait_frame(after_seq: int, timeout_ms: float) -> RawFrame | None:
        frame = poll_frame(after_seq, 0.0)
        if frame is None:
            clock.sleep(timeout_ms / 1000)
            return None
        return replace(frame, timestamp=clock())

    monkeypatch.setattr(cap, "wait_new_frame", wait_frame)
    monkeypatch.setattr(capture, "time", types.SimpleNamespace(monotonic=clock, sleep=clock.sleep))
    monkeypatch.setattr(capture, "_HybridSource", partial(capture._HybridSource, clock=clock))
    monkeypatch.setattr(
        capture, "_PrintWindowSource", partial(capture._PrintWindowSource, clock=clock)
    )


def test_wait_for_stable_disables_wgc_after_three_mismatched_waits(
    fake_wc: FakeWindowsCaptureModule,
    win_stubs: dict[str, Any],
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    monkeypatch.setattr(capture, "_WGC_GIVE_UP_MS", 20.0)
    cap = _started_capturer(fake_wc, np.full((900, 1400, 4), 200, np.uint8))
    _use_fake_wgc_wait_clock(cap, monkeypatch)

    for attempt in range(1, 4):
        # 每次等待都有新的（尺寸仍不符的）帧到来
        fake_wc.deliver(np.full((900, 1400, 4), 200, np.uint8))
        image = capture.wait_for_stable(0x10, max_ms=200, settle_ms=10)
        assert image is win_stubs["pw_image"]
        disabled = 0x10 in capture._wgc_disabled_hwnds
        assert disabled == (attempt == 3)

    assert "frame=1400x900 outer=1214x807 visible=1200x800" in caplog.text
    assert fake_wc.controls[-1].stop_calls == 1


def test_mismatch_streak_resets_after_a_match(
    fake_wc: FakeWindowsCaptureModule,
    win_stubs: dict[str, Any],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(capture, "_WGC_GIVE_UP_MS", 20.0)
    cap = _started_capturer(fake_wc, np.full((900, 1400, 4), 200, np.uint8))
    _use_fake_wgc_wait_clock(cap, monkeypatch)
    for _ in range(2):
        fake_wc.deliver(np.full((900, 1400, 4), 200, np.uint8))
        capture.wait_for_stable(0x10, max_ms=200, settle_ms=10)
    assert capture._wgc_mismatch_streak[0x10] == 2
    fake_wc.deliver(cv2.cvtColor(_text_like_image(1214, 807), cv2.COLOR_BGR2BGRA))
    capture.wait_for_stable(0x10, max_ms=200, settle_ms=10)
    assert 0x10 not in capture._wgc_mismatch_streak
    assert 0x10 not in capture._wgc_disabled_hwnds


# ---------------------------------------------------------------------------
# PrintWindow：无响应窗口
# ---------------------------------------------------------------------------


class _FakeGdiUser32:
    def __init__(self, hung: bool) -> None:
        self.hung = hung
        self.get_dc_calls = 0

    def IsHungAppWindow(self, hwnd: int) -> int:  # noqa: N802 - 与 Win32 函数同名
        return 1 if self.hung else 0

    def GetDC(self, hwnd: Any) -> int:  # noqa: N802
        self.get_dc_calls += 1
        return 0  # 让后续流程以 CaptureError 结束，无需真实 GDI


class _FakeGdi:
    def __init__(self, hung: bool) -> None:
        self.user32 = _FakeGdiUser32(hung)
        self.gdi32 = object()


def test_printwindow_refuses_hung_window(monkeypatch: pytest.MonkeyPatch) -> None:
    gdi = _FakeGdi(hung=True)
    monkeypatch.setattr(capture, "_get_gdi", lambda: gdi)
    monkeypatch.setattr(capture, "_get_window_rects", lambda hwnd: (OUTER, VISIBLE))
    with pytest.raises(capture.CaptureError, match="无响应"):
        capture._capture_printwindow(0x10)
    assert gdi.user32.get_dc_calls == 0


def test_printwindow_checks_hung_then_proceeds(monkeypatch: pytest.MonkeyPatch) -> None:
    gdi = _FakeGdi(hung=False)
    monkeypatch.setattr(capture, "_get_gdi", lambda: gdi)
    monkeypatch.setattr(capture, "_get_window_rects", lambda hwnd: (OUTER, VISIBLE))
    with pytest.raises(capture.CaptureError, match="GetDC"):
        capture._capture_printwindow(0x10)
    assert gdi.user32.get_dc_calls == 1
