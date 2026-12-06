"""视频黑边提示：只在持续黑边时提示一次，隐私应用 / 最大化 / 关闭开关都不截图。"""

from __future__ import annotations

from typing import Any

import numpy as np
import pytest

from wm.types import MonitorInfo, Rect, WindowInfo
from wm.videofit.hint import COOLDOWN_S, VideoHint, VideoHintWatcher, looks_like_video

W, H = 960, 600


def _frames(letterbox: bool, n: int = 7) -> list[Any]:
    vh = round(W * 9 / 16) if letterbox else H
    top = (H - vh) // 2
    out = []
    for i in range(n):
        rng = np.random.default_rng(i)
        f = np.zeros((H, W, 3), np.uint8)
        f[top : top + vh] = rng.integers(0, 240, (vh, W, 3), dtype=np.uint16).astype(np.uint8)
        out.append(f)
    return out


def _win(proc: str = "msedge.exe", title: str = "视频 - 哔哩哔哩", hwnd: int = 7) -> WindowInfo:
    mon = MonitorInfo(1, Rect(0, 0, 2560, 1400), 96, (2560, 1440))
    return WindowInfo(hwnd, proc, "Chrome_WidgetWin_1", title, Rect(100, 100, W, H), mon, None)


class Env:
    def __init__(self, win: WindowInfo | None = None, letterbox: bool = True) -> None:
        self.win = win or _win()
        self.now = 0.0
        self.enabled = True
        self.maximized = False
        self.hints: list[VideoHint] = []
        self.captures = 0
        self.letterbox = letterbox
        self.local_only: frozenset[str] = frozenset()
        self._frames: list[Any] = []

    def capture(self, _hwnd: int) -> Any:
        if not self._frames:
            self._frames = _frames(self.letterbox)
        self.captures += 1
        return self._frames.pop(0)

    def watcher(self) -> VideoHintWatcher:
        return VideoHintWatcher(
            capture_fn=self.capture,
            get_foreground_fn=lambda: self.win,
            is_maximized_fn=lambda _h: self.maximized,
            on_hint=self.hints.append,
            enabled_getter=lambda: self.enabled,
            local_only_getter=lambda: self.local_only,
            clock=lambda: self.now,
            sleep_fn=lambda _s: None,
        )


def test_looks_like_video() -> None:
    assert looks_like_video(_win("msedge.exe", "某视频 - 哔哩哔哩"))
    assert looks_like_video(_win("vlc.exe", "a.mkv"))
    assert not looks_like_video(_win("msedge.exe", "GitHub"))
    assert not looks_like_video(_win("notepad.exe", "视频.txt"))


def test_hint_needs_two_consecutive_hits_then_cools_down() -> None:
    env = Env()
    w = env.watcher()
    assert w.tick() is None and not env.hints  # 第一次只记一次命中
    hint = w.tick()
    assert hint is not None and env.hints == [hint]
    assert hint.rect.height < H and hint.saving > 0.05
    env.captures = 0
    assert w.tick() is None and env.captures == 0  # 冷却期内不再截图
    env.now = COOLDOWN_S + 1
    w.tick()
    assert w.tick() is not None  # 冷却结束后可再次提示


def test_no_bars_resets_hits() -> None:
    env = Env()
    w = env.watcher()
    w.tick()
    env.letterbox = False
    env._frames = []
    assert w.tick() is None
    env.letterbox = True
    env._frames = []
    assert w.tick() is None  # 命中数被清零，又要重新连续两次
    assert not env.hints


@pytest.mark.parametrize("case", ["disabled", "maximized", "private", "not_video"])
def test_skips_without_capturing(case: str) -> None:
    env = Env()
    if case == "disabled":
        env.enabled = False
    elif case == "maximized":
        env.maximized = True
    elif case == "private":
        env.local_only = frozenset({"msedge.exe"})
    else:
        env.win = _win(title="GitHub")
    w = env.watcher()
    assert w.tick() is None and w.tick() is None
    assert env.captures == 0 and not env.hints


def test_suppress_starts_cooldown() -> None:
    env = Env()
    w = env.watcher()
    w.suppress(env.win.hwnd)
    assert w.tick() is None and env.captures == 0


def test_skip_reason_is_logged_once_per_minute(caplog: pytest.LogCaptureFixture) -> None:
    env = Env(letterbox=False)
    watcher = env.watcher()
    with caplog.at_level("INFO", logger="wm.videofit.hint"):
        watcher.tick()
        env.now += 10
        watcher.tick()
        assert sum("未触发" in r.message for r in caplog.records) == 1
        env.now += 61
        watcher.tick()
        assert sum("未触发" in r.message for r in caplog.records) == 2
