"""任务 57 隐私专项测试：只读数据清单、文案常量、日志无窗口标题与定期清理。"""

from __future__ import annotations

import ctypes
import json
import logging
import sys
from pathlib import Path
from typing import Any

if sys.platform != "win32" and not hasattr(ctypes, "WINFUNCTYPE"):
    ctypes.WINFUNCTYPE = ctypes.CFUNCTYPE  # type: ignore[attr-defined]

import pytest  # noqa: E402
from PySide6.QtTest import QSignalSpy  # noqa: E402
from PySide6.QtWidgets import QApplication  # noqa: E402

from wm import winapi  # noqa: E402
from wm.app import (  # noqa: E402
    AppController,
    _friendly_window_name,
    _log_window_id,
    _probe_window_name,
)
from wm.arrange.stack_cycle import StackCycleTarget
from wm.hotkey import HotkeyManager
from wm.learn import Learner
from wm.observe.store import Observation
from wm.privacy import (
    PRIVACY_DETAIL,
    PRIVACY_INSPECT_BTN,
    PRIVACY_INSPECT_TITLE,
    PRIVACY_RETENTION_LABELS,
    PRIVACY_SECTION_TITLE,
    PRIVACY_SUMMARY,
    format_bytes,
    format_retention_label,
    inspect_stored_data,
)
from wm.settings import Settings, save_settings
from wm.store import ProfileStore, make_key
from wm.tray import TrayController
from wm.types import (
    Anchor,
    MonitorInfo,
    Profile,
    ProfileSource,
    Rect,
    WindowInfo,
)
from wm.winapi import UndoStack


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


def _make_win(
    *,
    hwnd: int = 0x5701,
    process_name: str = "",
    class_name: str = "SecretWindowClass",
    title: str = "机密项目-银行账户密码-绝密标题",
) -> WindowInfo:
    mon = MonitorInfo(handle=0x1, work_area=Rect(0, 0, 2560, 1400), dpi=96, resolution=(2560, 1440))
    return WindowInfo(
        hwnd=hwnd,
        process_name=process_name,
        class_name=class_name,
        title=title,
        rect=Rect(100, 100, 1000, 700),
        monitor=mon,
        min_size=None,
    )


def test_privacy_texts_and_formatters() -> None:
    assert PRIVACY_SECTION_TITLE == "隐私"
    assert PRIVACY_SUMMARY == "数据不上传，截图用完即删"
    assert "内存" in PRIVACY_DETAIL
    assert PRIVACY_INSPECT_TITLE == "查看我们存了什么"
    assert PRIVACY_INSPECT_BTN
    assert PRIVACY_RETENTION_LABELS[90].startswith("90 天")
    assert format_retention_label(30) == "30 天"
    assert format_retention_label(0) == "永久保留"
    assert format_retention_label(-1) == PRIVACY_RETENTION_LABELS[90]
    assert format_bytes(0) == "0 B"
    assert format_bytes(512) == "512 B"
    assert format_bytes(2048) == "2.0 KB"
    assert format_bytes(3 * 1024 * 1024) == "3.0 MB"


def test_inspect_stored_data_does_not_create_missing_files(tmp_path: Path) -> None:
    settings_path = tmp_path / "settings.json"
    profiles_path = tmp_path / "profiles.db"
    learn_path = tmp_path / "learn.db"
    log_path = tmp_path / "awm.log"
    debug_dir = tmp_path / "debug"
    survey_path = tmp_path / "survey" / "responses.jsonl"

    items = inspect_stored_data(
        settings_path=settings_path,
        profiles_db_path=profiles_path,
        learn_db_path=learn_path,
        log_path=log_path,
        debug_directory=debug_dir,
        survey_path=survey_path,
    )
    assert len(items) == 6
    assert all(not item.exists and item.count == 0 and item.size_bytes == 0 for item in items)
    assert list(tmp_path.rglob("*")) == []


def test_inspect_stored_data_counts_sizes_and_omits_titles(tmp_path: Path) -> None:
    settings_path = tmp_path / "settings.json"
    save_settings(Settings(learning_retention_days=30), settings_path)

    profiles_path = tmp_path / "profiles.db"
    store = ProfileStore(str(profiles_path))
    win = _make_win(process_name="notepad.exe", title="个人日记-私密内容")
    store.put(
        Profile(
            key=make_key(win),
            width=900,
            height=700,
            anchor=Anchor.KEEP,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=1000.0,
        )
    )
    store.close()

    learn_path = tmp_path / "learn.db"
    lr = Learner(learn_path, clock=lambda: 1000.0)
    lr.record_observation(
        Observation(
            1000.0, "h1", "from_scratch", 1.0, {"adjacency": 0.2}, [{"adjacency": 0.8}], ()
        ),
        now=1000.0,
    )
    lr.record_scene(["notepad.exe"], Rect(0, 0, 100, 100), 96, {"notepad.exe": Rect(0, 0, 50, 50)})
    lr.record_side("notepad.exe", "left", now=1000.0)
    lr.close()

    log_path = tmp_path / "awm.log"
    log_path.write_text("2026-12-07 [INFO] wm.app: started\n", encoding="utf-8")
    (tmp_path / "awm-hang.log").write_text("stack\n", encoding="utf-8")

    debug_dir = tmp_path / "debug"
    debug_dir.mkdir()
    (debug_dir / "shot.png").write_bytes(b"PNGDATA")

    survey_dir = tmp_path / "survey"
    survey_dir.mkdir()
    survey_path = survey_dir / "responses.jsonl"
    survey_path.write_text(json.dumps({"scenario": "s1"}) + "\n\n", encoding="utf-8")
    (survey_dir / "participant.txt").write_text("uuid-1", encoding="utf-8")

    items = {
        item.key: item
        for item in inspect_stored_data(
            settings_path=settings_path,
            profiles_db_path=profiles_path,
            learn_db_path=learn_path,
            log_path=log_path,
            debug_directory=debug_dir,
            survey_path=survey_path,
        )
    }
    assert items["settings"].exists and items["settings"].count == 1
    assert items["profiles"].exists and items["profiles"].count == 1
    assert items["learning"].exists and items["learning"].count == 4
    assert "30 天" in items["learning"].retention
    assert items["logs"].exists and items["logs"].count == 2
    assert items["debug_images"].exists and items["debug_images"].count == 1
    assert items["debug_images"].size_bytes == 7
    assert items["survey"].exists and items["survey"].count == 1
    assert all(item.size_bytes > 0 for item in items.values())

    # 任何字段均不得包含窗口标题或敏感正文
    serialized = repr(items)
    assert "个人日记" not in serialized
    assert "私密内容" not in serialized


def test_inspect_stored_data_handles_special_uri_chars_in_path(tmp_path: Path) -> None:
    # # 和 % 需要 URI 转义且在 Windows 中可用；Windows 文件名不能含 ?。
    special_dir = tmp_path / "目录 #1%20"
    special_dir.mkdir()
    profiles_path = special_dir / "profiles.db"
    store = ProfileStore(str(profiles_path))
    win = _make_win(process_name="notepad.exe", title="t")
    store.put(
        Profile(
            key=make_key(win),
            width=800,
            height=600,
            anchor=Anchor.KEEP,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=1000.0,
        )
    )
    store.close()

    items = {
        item.key: item
        for item in inspect_stored_data(
            settings_path=special_dir / "settings.json",
            profiles_db_path=profiles_path,
            learn_db_path=special_dir / "learn.db",
            log_path=special_dir / "awm.log",
            debug_directory=special_dir / "debug",
            survey_path=special_dir / "survey" / "responses.jsonl",
        )
    }
    assert items["profiles"].exists and items["profiles"].count == 1


def test_log_window_id_and_app_logs_never_contain_window_title(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    secret_title = "机密项目-银行账户密码-绝密标题"
    no_proc_win = _make_win(process_name="", class_name="CustomClass", title=secret_title)
    no_info_win = _make_win(process_name="", class_name="", title=secret_title)

    assert secret_title not in _log_window_id(no_proc_win)
    assert "CustomClass#" in _log_window_id(no_proc_win)
    assert "unknown#" in _log_window_id(no_info_win)
    assert secret_title not in _probe_window_name(no_proc_win)
    assert secret_title not in _probe_window_name(no_info_win)
    # 界面展示仍保留友好名回退能力
    assert _friendly_window_name(no_proc_win) == secret_title

    store = ProfileStore(":memory:")
    undo_stack = UndoStack()
    tray = TrayController(target_window_finder=lambda: no_proc_win.hwnd)
    messages: list[tuple[str, str]] = []
    tray.show_message = lambda t, m, _d=3000, **_kw: messages.append((t, m))  # type: ignore[method-assign]
    hotkeys = HotkeyManager(
        qapp,
        register_fn=lambda *_a: True,
        unregister_fn=lambda *_a: True,
    )

    class _FakeProbeFlow:
        busy = False
        has_pending = False

        def start(self, _win: WindowInfo, *, reprobe: bool) -> bool:
            del reprobe
            return True

        def finalize_pending(self) -> None:
            return None

        def on_paused(self) -> None:
            return None

        def shutdown(self) -> None:
            return None

    class _FakeArrangeRunner:
        busy = False

        def shutdown(self) -> None:
            return None

    controller = AppController(
        store=store,
        undo_stack=undo_stack,
        tray=tray,
        hotkeys=hotkeys,
        quit_callback=lambda: None,
        probe_flow=_FakeProbeFlow(),  # type: ignore[arg-type]
        arrange_runner=_FakeArrangeRunner(),  # type: ignore[arg-type]
    )
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: no_proc_win)
    monkeypatch.setattr(winapi, "is_window_maximized", lambda _h: False)
    monkeypatch.setattr(winapi, "is_window_minimized", lambda _h: False)
    monkeypatch.setattr(winapi, "set_window_rect", lambda *_a: None)
    monkeypatch.setattr(winapi, "activate_window", lambda *_a: None)
    monkeypatch.setattr(undo_stack, "push", lambda *_a: None)

    try:
        with caplog.at_level(logging.INFO, logger="wm"):
            # 1) 保存手动配置、命中适配、未命中适配、重新探测、叠放提交
            controller.save_foreground()
            controller.fit_foreground()
            controller.reprobe_foreground()
            controller.reprobe_window(no_proc_win)
            target = StackCycleTarget(
                hwnd=no_proc_win.hwnd,
                rect=Rect(120, 120, 800, 600),
                group=(no_proc_win.hwnd,),
                index=0,
            )
            controller._commit_stack_target(target, {no_proc_win.hwnd: no_proc_win})

        for record in caplog.records:
            msg = record.getMessage()
            assert "机密项目" not in msg
            assert "银行账户密码" not in msg
            assert "绝密标题" not in msg
    finally:
        controller.shutdown()


def test_retention_cleanup_runs_at_startup_and_during_an_idle_session(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    import os
    import threading

    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    debug_dir = tmp_path / "AdaptiveWM" / "debug"
    debug_dir.mkdir(parents=True)
    old_png = debug_dir / "old.png"
    old_png.write_bytes(b"old")
    os.utime(old_png, (1.0, 1.0))

    pruned_days: list[int] = []
    worker_threads: list[threading.Thread] = []

    class _FakeLearner:
        observe_enabled = True

        def prune_expired(self, retention_days: int) -> int:
            pruned_days.append(retention_days)
            worker_threads.append(threading.current_thread())
            return 2

    class _FakeArrangeRunner:
        busy = False
        learner = _FakeLearner()

        def set_apply_state_handler(self, _handler: Any) -> None:
            return None

        def shutdown(self) -> None:
            return None

    class _FakeProbeFlow:
        busy = False
        has_pending = False

        def set_toast_timeout_ms(self, _timeout_ms: int) -> None:
            return None

        def finalize_pending(self) -> None:
            return None

        def shutdown(self) -> None:
            return None

    store = ProfileStore(":memory:")
    tray = TrayController(target_window_finder=lambda: 0)
    hotkeys = HotkeyManager(qapp, register_fn=lambda *_a: True, unregister_fn=lambda *_a: True)
    controller = AppController(
        store=store,
        undo_stack=UndoStack(),
        tray=tray,
        hotkeys=hotkeys,
        quit_callback=lambda: None,
        probe_flow=_FakeProbeFlow(),  # type: ignore[arg-type]
        arrange_runner=_FakeArrangeRunner(),  # type: ignore[arg-type]
        settings=Settings(arrange_enabled=False, learning_retention_days=90),
    )
    try:
        # 不打开观察功能、不修改设置；启动和常驻清理都必须生效。
        timer = controller._privacy_cleanup_timer
        assert timer.interval() > 0
        assert not timer.isActive()
        timer.setInterval(10)
        ticks = QSignalSpy(timer.timeout)
        controller.start_privacy_cleanup()
        assert controller.wait_privacy_cleanup()
        assert not old_png.exists()
        assert pruned_days == [90]
        assert timer.isActive()
        assert not timer.isSingleShot()

        # 模拟启动后才过期的图片，同时确认新图片不会被误删。
        late_png = debug_dir / "expired_after_startup.png"
        late_png.write_bytes(b"old")
        os.utime(late_png, (1.0, 1.0))
        fresh_png = debug_dir / "fresh.png"
        fresh_png.write_bytes(b"fresh")
        assert ticks.wait(2000)
        assert controller.wait_privacy_cleanup()
        assert not late_png.exists()
        assert fresh_png.exists()
        assert pruned_days == [90, 90]
        assert ticks.wait(2000)
        assert controller.wait_privacy_cleanup()
        assert pruned_days == [90, 90, 90]

        changed = Settings(arrange_enabled=False, learning_retention_days=30)
        assert controller.apply_settings(changed) == []
        assert controller.wait_privacy_cleanup()
        assert pruned_days == [90, 90, 90, 30]
        assert timer.isActive()
        assert all(t is not threading.main_thread() for t in worker_threads)
    finally:
        controller.shutdown()
    assert not timer.isActive()


def test_retention_cleanup_off_ui_thread_and_coordinates_shutdown(qapp: QApplication) -> None:
    """清理过程阻塞时不得卡住 Qt 事件循环，且 shutdown 须等待清理完成后再关库。"""
    import threading

    from PySide6.QtCore import QTimer

    started = threading.Event()
    release = threading.Event()
    events: list[str] = []

    class _SlowLearner:
        observe_enabled = True

        def prune_expired(self, retention_days: int) -> int:
            del retention_days
            assert threading.current_thread() is not threading.main_thread()
            started.set()
            assert release.wait(timeout=3.0)
            events.append("prune_done")
            return 0

    class _FakeArrangeRunner:
        busy = False
        learner = _SlowLearner()

        def set_apply_state_handler(self, _handler: Any) -> None:
            return None

        def shutdown(self) -> None:
            events.append("arrange_shutdown")

    class _FakeProbeFlow:
        busy = False
        has_pending = False

        def set_toast_timeout_ms(self, _timeout_ms: int) -> None:
            return None

        def finalize_pending(self) -> None:
            return None

        def shutdown(self) -> None:
            return None

    store = ProfileStore(":memory:")
    tray = TrayController(target_window_finder=lambda: 0)
    hotkeys = HotkeyManager(qapp, register_fn=lambda *_a: True, unregister_fn=lambda *_a: True)
    controller = AppController(
        store=store,
        undo_stack=UndoStack(),
        tray=tray,
        hotkeys=hotkeys,
        quit_callback=lambda: None,
        probe_flow=_FakeProbeFlow(),  # type: ignore[arg-type]
        arrange_runner=_FakeArrangeRunner(),  # type: ignore[arg-type]
        settings=Settings(arrange_enabled=False, learning_retention_days=90),
    )
    try:
        controller.start_privacy_cleanup()
        assert started.wait(2.0)

        # 清理线程仍在等待时，主线程事件循环必须立即可响应
        ui_ticked = False

        def _mark_ui() -> None:
            nonlocal ui_ticked
            ui_ticked = True

        QTimer.singleShot(0, _mark_ui)
        qapp.processEvents()
        assert ui_ticked is True

        releaser = threading.Timer(0.05, release.set)
        releaser.start()
        try:
            controller.shutdown()
        finally:
            releaser.join(timeout=2.0)
        assert events == ["prune_done", "arrange_shutdown"]
    finally:
        release.set()
        controller.shutdown()
