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
    assert not env.settings_path.exists()
    assert env.applied[0].height_style == "full"


def test_failed_hotkey_reset_preserves_settings(env: _Env) -> None:
    from dataclasses import replace

    from wm.settings import save_settings

    old = replace(
        env.backend.get_settings(),
        hotkeys={**env.backend.get_settings().hotkeys, "fit": "Ctrl+Alt+G"},
    )
    env.backend._settings = old
    save_settings(old, env.settings_path)
    assert env.backend.reset_hotkeys(["fit"]) == ["undo"]
    assert env.backend.get_settings().hotkeys == old.hotkeys
    assert load_settings(env.settings_path).hotkeys == old.hotkeys


def test_save_failure_rolls_back_runtime_settings(
    env: _Env, monkeypatch: pytest.MonkeyPatch
) -> None:
    old = env.backend.get_settings()
    applied: list[Settings] = []
    env.backend._apply = lambda value: (applied.append(value), [])[1]

    def fail_save(*_args: Any) -> None:
        raise OSError("disk failure")

    monkeypatch.setattr(app_panel, "save_settings", fail_save)
    with pytest.raises(OSError, match="disk failure"):
        env.backend.apply_settings(Settings(height_style="full"))
    assert applied[-1] is old
    assert env.backend.get_settings() is old


def test_history_and_open(env: _Env) -> None:
    env.history.add(ProbeRecord(1.0, "微信", "ok", (1, 1), (2, 2), 0.5, 3))
    assert env.backend.recent_records()[0].app_name == "微信"
    env.backend.open_log()
    env.backend.open_data_dir()
    assert env.opened[0].name == "awm.log" and env.opened[1] == env.opened[0].parent


def test_hotkey_backend_methods_delegate_and_reset(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """AppPanelBackend 应转发探测/推荐/暂挂恢复，并支持单条或全部重置快捷键。"""
    from wm.hotkey import HotkeyProbe
    from wm.settings import DEFAULT_HOTKEYS

    monkeypatch.setattr(app_panel.autostart, "is_enabled", lambda: False)
    calls: list[str] = []
    applied: list[Settings] = []
    initial = Settings()
    initial.hotkeys["fit"] = "Ctrl+Alt+G"
    initial.hotkeys["undo"] = "Ctrl+Alt+U"

    backend = AppPanelBackend(
        store=ProfileStore(":memory:"),
        history=ProbeHistory(),
        settings=initial,
        db_path="x.db",
        log_path=tmp_path / "awm.log",
        settings_path=tmp_path / "settings.json",
        hotkey_status=lambda: [],
        is_paused=lambda: False,
        is_probing=lambda: False,
        set_paused=lambda _p: None,
        apply_settings=lambda s: (applied.append(s), [])[1],
        list_windows=lambda: [],
        start_reprobe=lambda _w: False,
        probe_combo_fn=lambda c, ignore, draft: (
            calls.append(f"probe:{c}:{ignore}:{bool(draft)}"),
            HotkeyProbe.EXTERNAL,
        )[1],
        suggest_alternatives_fn=lambda c, limit, ignore, draft: (
            calls.append(f"suggest:{c}:{limit}:{ignore}"),
            ["Ctrl+Alt+Shift+F"],
        )[1],
        suspend_for_recording=lambda: calls.append("suspend"),
        resume_after_recording=lambda: (calls.append("resume"), ["undo"])[1],
    )

    assert backend.probe_combo(
        "Ctrl+Alt+W", ignore="fit", draft_hotkeys={"save": "Ctrl+Alt+S"}
    ) is (HotkeyProbe.EXTERNAL)
    assert backend.suggest_alternatives("Ctrl+Alt+W", limit=2, ignore="fit") == ["Ctrl+Alt+Shift+F"]
    backend.suspend_for_recording()
    assert backend.resume_after_recording() == ["undo"]
    assert calls == [
        "probe:Ctrl+Alt+W:fit:True",
        "suggest:Ctrl+Alt+W:2:fit",
        "suspend",
        "resume",
    ]

    # 单条重置只重置 fit，保留 undo
    assert backend.reset_hotkeys(["fit"]) == []
    assert applied[-1].hotkeys["fit"] == DEFAULT_HOTKEYS["fit"]
    assert applied[-1].hotkeys["undo"] == "Ctrl+Alt+U"

    # 全部重置还原全部快捷键并持久化
    assert backend.reset_hotkeys() == []
    assert applied[-1].hotkeys == DEFAULT_HOTKEYS
    assert load_settings(tmp_path / "settings.json").hotkeys == DEFAULT_HOTKEYS


def test_danger_reset_uses_active_context_and_syncs_settings(env: _Env) -> None:
    from wm.settings import save_settings
    from wm.ui.danger import DangerAction

    original = Settings(toast_timeout_s=20)
    env.backend._settings = original
    save_settings(original, env.settings_path)
    env.backend._apply = lambda settings: env.applied.append(settings) or []
    assert env.backend.describe_danger(DangerAction.RESET_SETTINGS).affected_count == 1
    env.backend.execute_danger(DangerAction.RESET_SETTINGS)
    assert env.backend.get_settings() == Settings()
    assert load_settings(env.settings_path) == Settings()
    assert env.applied[-1] == Settings()
    assert env.backend.get_settings() is env.applied[-1]
    env.applied[-1].floating_capsule_edge = "left"
    assert env.backend.get_settings().floating_capsule_edge == "left"


def test_danger_clear_requires_active_learner(env: _Env) -> None:
    from wm.ui.danger import DangerAction, DangerError

    with pytest.raises(DangerError, match="学习器"):
        env.backend.execute_danger(DangerAction.CLEAR_LEARNING)


def test_danger_actions_use_isolated_active_databases(env: _Env, tmp_path: Path) -> None:
    from wm.learn import Learner
    from wm.settings import save_settings
    from wm.ui.danger import DangerAction

    learner = Learner(tmp_path / "learn.db")
    env.backend._get_learner = lambda: learner
    env.backend._apply = lambda settings: env.applied.append(settings) or []
    try:
        env.store.put(_profile(_win()))
        assert env.backend.describe_danger(DangerAction.CLEAR_LEARNING).affected_count == 1
        env.backend.execute_danger(DangerAction.CLEAR_LEARNING)
        assert env.store.list_all() == []
        env.store.put(_profile(_win()))
        env.backend._settings = Settings(toast_timeout_s=20)
        save_settings(env.backend._settings, env.settings_path)
        env.backend.execute_danger(DangerAction.CLEAR_ALL_DATA)
        assert env.store.list_all() == []
        assert env.backend.get_settings() == Settings()
        assert env.backend.get_settings() is env.applied[-1]
        assert load_settings(env.settings_path) == Settings()
    finally:
        learner.close()


def test_danger_failed_reset_tracks_restored_runtime_object(env: _Env) -> None:
    from wm.settings import save_settings
    from wm.ui.danger import DangerAction, DangerError

    original = Settings(toast_timeout_s=20)
    env.backend._settings = original
    save_settings(original, env.settings_path)
    applied = []

    def apply(settings: Settings) -> list[str]:
        if settings == Settings():
            return ["fit"]
        applied.append(settings)
        return []

    env.backend._apply = apply
    with pytest.raises(DangerError):
        env.backend.execute_danger(DangerAction.RESET_SETTINGS)
    assert env.backend.get_settings() is applied[-1]
    applied[-1].floating_capsule_edge = "left"
    assert env.backend.get_settings().floating_capsule_edge == "left"
    assert load_settings(env.settings_path).toast_timeout_s == 20
