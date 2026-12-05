"""设置面板后端：用假回调验证与应用的对接。"""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest

from wm import app_panel
from wm.app_panel import AppPanelBackend
from wm.settings import Settings, load_settings
from wm.status import HotkeyStatus, ProbeHistory, ProbeRecord
from wm.store import ProfileStore, make_key
from wm.types import Anchor, MonitorInfo, Profile, ProfileSource, Rect, WindowInfo


def _win(proc: str = "weixin.exe", hwnd: int = 1) -> WindowInfo:
    mon = MonitorInfo(
        handle=1,
        work_area=Rect(0, 0, 2560, 1400),
        dpi=96,
        resolution=(2560, 1440),
    )
    return WindowInfo(
        hwnd=hwnd,
        process_name=proc,
        class_name="Cls",
        title="t",
        rect=Rect(0, 0, 800, 600),
        monitor=mon,
        min_size=None,
    )


class _Env:
    def __init__(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(app_panel.autostart, "is_enabled", lambda: True)
        monkeypatch.setattr(app_panel.autostart, "set_enabled", lambda e: e)
        self.store = ProfileStore(":memory:")
        self.history = ProbeHistory()
        self.paused = False
        self.applied: list[Settings] = []
        self.reprobed: list[WindowInfo] = []
        self.opened: list[Path] = []
        self.windows: list[WindowInfo] = []
        self.settings_path = tmp_path / "settings.json"
        self.backend = AppPanelBackend(
            store=self.store,
            history=self.history,
            settings=Settings(),
            db_path="x.db",
            log_path=tmp_path / "awm.log",
            settings_path=self.settings_path,
            hotkey_status=lambda: [HotkeyStatus("fit", "Ctrl+Alt+F", True)],
            is_paused=lambda: self.paused,
            is_probing=lambda: False,
            set_paused=lambda p: setattr(self, "paused", p),
            apply_settings=lambda s: (self.applied.append(s), ["undo"])[1],
            list_windows=lambda: self.windows,
            start_reprobe=lambda w: (self.reprobed.append(w), True)[1],
            opener=self.opened.append,
            clock=lambda: 100.0,
        )


@pytest.fixture
def env(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Any:
    return _Env(tmp_path, monkeypatch)


def _profile(win: WindowInfo) -> Profile:
    return Profile(make_key(win), 900, 700, Anchor.KEEP, ProfileSource.AUTO, 0.5, 1.0)


def test_status_and_pause(env: _Env) -> None:
    st = env.backend.runtime_status()
    assert st.profile_count == 0 and st.autostart_enabled and st.db_path == "x.db"
    env.backend.set_paused(True)
    assert env.backend.runtime_status().paused is True


def test_delete_only_that_source(env: _Env) -> None:
    win = _win()
    auto = _profile(win)
    manual = Profile(auto.key, 1, 1, Anchor.KEEP, ProfileSource.MANUAL, None, 2.0)
    env.store.put(auto)
    env.store.put(manual)
    env.backend.delete_profile(auto)
    assert [p.source for p in env.backend.list_profiles()] == [ProfileSource.MANUAL]


def test_reprobe_finds_matching_open_window(env: _Env) -> None:
    win = _win()
    prof = _profile(win)
    assert env.backend.reprobe_profile(prof) is False  # 没有打开的窗口
    env.windows = [_win("other.exe", 2), win]
    assert env.backend.reprobe_profile(prof) is True
    assert env.reprobed == [win]


def test_apply_settings_saves_and_returns_failures(env: _Env) -> None:
    st = Settings(height_style="full")
    assert env.backend.apply_settings(st) == ["undo"]
    assert load_settings(env.settings_path).height_style == "full"
    assert env.applied[0].height_style == "full"


def test_history_and_open(env: _Env) -> None:
    env.history.add(ProbeRecord(1.0, "微信", "ok", (1, 1), (2, 2), 0.5, 3))
    assert env.backend.recent_records()[0].app_name == "微信"
    env.backend.open_log()
    env.backend.open_data_dir()
    assert env.opened[0].name == "awm.log" and env.opened[1] == env.opened[0].parent
