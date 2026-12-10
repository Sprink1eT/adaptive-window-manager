"""wm.app 阶段 1 整合入口与业务控制器单元测试。"""

from __future__ import annotations

import logging
import sys
import uuid
from collections.abc import Iterator
from dataclasses import replace
from pathlib import Path
from typing import Any

import pytest
from PySide6.QtWidgets import QApplication

from wm import app as app_mod
from wm import winapi
from wm._winapi_undo import UndoRestoreError
from wm.app import (
    APP_NAME,
    ERROR_ALREADY_EXISTS,
    MSG_NO_TARGET_WINDOW,
    MSG_RESTORE_BEFORE_SAVE,
    MSG_UNDO_DONE,
    MSG_UNDO_EMPTY,
    AppController,
    SingleInstanceGuard,
    compute_target_rect,
    configure_logging,
)
from wm.hotkey import MOD_SHIFT, HotkeyManager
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
from wm.ui.notify import Kind as NotifyKind
from wm.ui.texts import MSG_CAPTURE_PRIVATE, MSG_PROBE_PAUSED
from wm.winapi import UndoStack, WindowAccessDenied


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    """复用或创建无头 QApplication 实例。"""
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


@pytest.fixture(autouse=True)
def _cleanup_wm_log_handlers() -> Iterator[None]:
    """测试结束后释放由 configure_logging 挂载的日志句柄并恢复 propagate，避免影响 caplog。"""
    yield
    wm_logger = logging.getLogger("wm")
    for handler in list(wm_logger.handlers):
        if getattr(handler, "_awm_managed", False):
            wm_logger.removeHandler(handler)
            handler.close()
    wm_logger.propagate = True


def _make_win(
    *,
    hwnd: int = 0x1234,
    process_name: str = "wechat.exe",
    class_name: str = "WeChatMainWndForPC",
    title: str = "微信",
    rect: Rect | None = None,
    work_area: Rect | None = None,
    resolution: tuple[int, int] = (2560, 1440),
    dpi: int = 120,
) -> WindowInfo:
    """构造测试用 WindowInfo 快照。"""
    resolved_rect = rect if rect is not None else Rect(100, 120, 1280, 860)
    resolved_work = work_area if work_area is not None else Rect(0, 0, 2560, 1392)
    monitor = MonitorInfo(
        handle=0x10001,
        work_area=resolved_work,
        dpi=dpi,
        resolution=resolution,
    )
    return WindowInfo(
        hwnd=hwnd,
        process_name=process_name,
        class_name=class_name,
        title=title,
        rect=resolved_rect,
        monitor=monitor,
        min_size=None,
    )


def _make_profile(
    win: WindowInfo,
    *,
    width: int = 1280,
    height: int = 860,
    anchor: Anchor = Anchor.KEEP,
    source: ProfileSource = ProfileSource.MANUAL,
) -> Profile:
    """构造与窗口匹配的 Profile。"""
    return Profile(
        key=make_key(win),
        width=width,
        height=height,
        anchor=anchor,
        source=source,
        score=None,
        updated_at=1700000000.0,
    )


# ---------------------------------------------------------------------------
# 1. compute_target_rect 纯函数测试
# ---------------------------------------------------------------------------


def test_compute_target_rect_anchors() -> None:
    """验证 KEEP / CENTER / LEFT 三种锚点在非零原点工作区下的定位结果。"""
    win = _make_win(
        rect=Rect(300, 200, 1400, 900),
        work_area=Rect(60, 40, 2500, 1360),
    )

    keep_rect = compute_target_rect(
        win,
        _make_profile(win, width=1000, height=700, anchor=Anchor.KEEP),
    )
    assert keep_rect == Rect(300, 200, 1000, 700)

    center_rect = compute_target_rect(
        win,
        _make_profile(win, width=1000, height=700, anchor=Anchor.CENTER),
    )
    assert center_rect == Rect(
        60 + (2500 - 1000) // 2,
        40 + (1360 - 700) // 2,
        1000,
        700,
    )

    left_rect = compute_target_rect(
        win,
        _make_profile(win, width=1000, height=700, anchor=Anchor.LEFT),
    )
    assert left_rect == Rect(60, 200, 1000, 700)


def test_compute_target_rect_clamps_oversized_and_shifts_out_of_bounds() -> None:
    """目标宽高超出工作区时应钳制；新位置越过四边边界时应平移回工作区内。"""
    work = Rect(0, 40, 2000, 1200)

    # 1) 目标尺寸大于工作区 -> 钳制为工作区宽高并贴合工作区原点
    win_center = _make_win(rect=Rect(500, 300, 1000, 800), work_area=work)
    clamped = compute_target_rect(
        win_center,
        _make_profile(win_center, width=3000, height=1800, anchor=Anchor.KEEP),
    )
    assert clamped == Rect(0, 40, 2000, 1200)

    # 2) 右边与下边越界 -> 向左向上平移回工作区内
    win_br = _make_win(rect=Rect(1600, 900, 800, 600), work_area=work)
    shifted_br = compute_target_rect(
        win_br,
        _make_profile(win_br, width=1000, height=700, anchor=Anchor.KEEP),
    )
    assert shifted_br == Rect(1000, 540, 1000, 700)

    # 3) 左边与上边越界（例如半屏外或被顶栏遮挡）-> 平移回工作区左/上边
    win_tl = _make_win(rect=Rect(-200, -50, 800, 600), work_area=work)
    shifted_tl = compute_target_rect(
        win_tl,
        _make_profile(win_tl, width=900, height=600, anchor=Anchor.KEEP),
    )
    assert shifted_tl == Rect(0, 40, 900, 600)

    # 4) 非正尺寸抛出 ValueError
    with pytest.raises(ValueError):
        compute_target_rect(win_center, _make_profile(win_center, width=0, height=600))


# ---------------------------------------------------------------------------
# 2. AppController 核心流程测试（适配、保存、撤销、提权兜底、信号与暂停联动）
# ---------------------------------------------------------------------------


class _FakeProbeFlow:
    """记录调用的假探测流程：不起工作线程、不建窗口（真实流程见 tests/test_ui_probe.py）。"""

    def __init__(self) -> None:
        self.started: list[tuple[int, bool]] = []
        self.calls: list[str] = []
        self.busy = False
        self.has_pending = False

    def start(self, win: WindowInfo, *, reprobe: bool) -> bool:
        self.started.append((win.hwnd, reprobe))
        return True

    def finalize_pending(self) -> None:
        self.calls.append("finalize")

    def undo_pending(self) -> bool:
        self.calls.append("undo")
        return True

    def on_paused(self) -> None:
        self.calls.append("paused")

    def shutdown(self) -> None:
        self.calls.append("shutdown")


def _build_controller(
    qapp: QApplication,
    *,
    register_results: dict[str, bool] | None = None,
) -> tuple[
    AppController,
    ProfileStore,
    UndoStack,
    TrayController,
    HotkeyManager,
    list[tuple[str, str]],
    list[bool],
]:
    """构造使用内存 SQLite 与可观测 mock 托盘气泡/热键的 AppController。"""
    store = ProfileStore(":memory:")
    undo_stack = UndoStack()
    tray = TrayController(target_window_finder=lambda: 0x1234)
    messages: list[tuple[str, str]] = []
    quit_called: list[bool] = []

    kinds: list[NotifyKind] = []

    def _capture_message(
        title: str,
        message: str,
        duration_ms: int = 3000,
        *,
        kind: NotifyKind = NotifyKind.INFO,
    ) -> None:
        del duration_ms
        messages.append((title, message))
        kinds.append(kind)

    tray.show_message = _capture_message  # type: ignore[method-assign]
    tray.captured_kinds = kinds  # type: ignore[attr-defined]

    results = register_results or {}
    registered_names: dict[int, str] = {}

    def _fake_register(_hwnd: int, hotkey_id: int, _mods: int, _vk: int) -> bool:
        # 从 results 中按热键顺序或默认成功返回
        if not results:
            return True
        idx = len(registered_names)
        order = ("fit", "save", "undo", "reprobe")
        name = order[idx] if idx < len(order) else f"hk_{idx}"
        registered_names[hotkey_id] = name
        return results.get(name, True)

    hotkeys = HotkeyManager(
        qapp,
        register_fn=_fake_register,
        unregister_fn=lambda _h, _i: True,
    )
    controller = AppController(
        store=store,
        undo_stack=undo_stack,
        tray=tray,
        hotkeys=hotkeys,
        quit_callback=lambda: quit_called.append(True),
        probe_flow=_FakeProbeFlow(),  # type: ignore[arg-type]
    )
    return controller, store, undo_stack, tray, hotkeys, messages, quit_called


def test_apply_hotkey_failure_rolls_back_all_bindings(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    controller, store, _, _, hotkeys, _, _ = _build_controller(qapp)
    monkeypatch.setattr(controller._probe, "set_toast_timeout_ms", lambda _ms: None, raising=False)
    monkeypatch.setattr(controller, "sync_observer", lambda: None)
    active: dict[int, tuple[int, int]] = {}
    blocked: set[int] = set()

    def register(_h: int, hid: int, mods: int, vk: int) -> bool:
        if vk in blocked or (mods, vk) in active.values():
            return False
        active[hid] = (mods, vk)
        return True

    hotkeys._register_fn = register
    hotkeys._unregister_fn = lambda _h, hid: active.pop(hid, None) is not None
    assert controller.register_default_hotkeys() == []
    old = controller.settings
    changed = replace(old, hotkeys={**old.hotkeys, "fit": "Ctrl+Alt+G", "save": "Ctrl+Alt+H"})
    blocked.add(ord("G"))
    assert controller.apply_settings(changed) == ["fit"]
    assert controller.settings is old
    assert hotkeys._by_name["fit"].combo == old.hotkeys["fit"]
    assert hotkeys._by_name["save"].combo == old.hotkeys["save"]
    blocked.clear()
    swapped = replace(
        old, hotkeys={**old.hotkeys, "fit": old.hotkeys["save"], "save": old.hotkeys["fit"]}
    )
    assert controller.apply_settings(swapped) == []
    assert hotkeys._by_name["fit"].combo == old.hotkeys["save"]
    assert hotkeys._by_name["save"].combo == old.hotkeys["fit"]
    duplicate = replace(swapped, hotkeys={**swapped.hotkeys, "fit": "alt+ctrl+f"})
    assert set(controller.apply_settings(duplicate)) == {"fit", "save"}
    assert controller.settings is swapped
    hotkeys.unregister_all()
    store.close()


def test_retention_cleanup_waits_for_settings_commit(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    controller, store, _, _, hotkeys, _, _ = _build_controller(qapp)
    monkeypatch.setattr(controller._probe, "set_toast_timeout_ms", lambda _ms: None, raising=False)
    monkeypatch.setattr(controller, "sync_observer", lambda: None)
    scheduled: list[Any] = []
    cleaned: list[int] = []
    monkeypatch.setattr(app_mod.QTimer, "singleShot", lambda _ms, fn: scheduled.append(fn))
    monkeypatch.setattr(controller, "_schedule_privacy_cleanup", lambda: cleaned.append(1))
    old = controller.settings
    assert controller.apply_settings(replace(old, learning_retention_days=1)) == []
    assert cleaned == []
    assert controller.apply_settings(old) == []
    for callback in scheduled:
        callback()
    assert cleaned == [1]
    hotkeys.unregister_all()
    store.close()


@pytest.mark.parametrize("fit_unavailable_at_start", [False, True])
def test_save_failure_restores_available_old_hotkeys_and_never_cleans_uncommitted(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    fit_unavailable_at_start: bool,
) -> None:
    from wm import app_panel
    from wm.app_panel import AppPanelBackend
    from wm.settings import load_settings, save_settings

    controller, store, _, _, hotkeys, _, _ = _build_controller(qapp)
    monkeypatch.setattr(controller._probe, "set_toast_timeout_ms", lambda _ms: None, raising=False)
    monkeypatch.setattr(controller, "sync_observer", lambda: None)
    active: dict[int, tuple[int, int]] = {}
    blocked: set[int] = set()

    def register(_h: int, hid: int, mods: int, vk: int) -> bool:
        if (vk in blocked and not mods & MOD_SHIFT) or (mods, vk) in active.values():
            return False
        active[hid] = (mods, vk)
        return True

    hotkeys._register_fn = register
    hotkeys._unregister_fn = lambda _h, hid: active.pop(hid, None) is not None
    if fit_unavailable_at_start:
        blocked.add(ord("F"))
    assert controller.register_default_hotkeys() == (["fit"] if fit_unavailable_at_start else [])
    old = controller.settings
    path = tmp_path / "settings.json"
    save_settings(old, path)
    backend = AppPanelBackend(
        store=store,
        history=controller.history,
        settings=old,
        db_path=":memory:",
        log_path=tmp_path / "log",
        settings_path=path,
        hotkey_status=controller.hotkey_status,
        is_paused=lambda: False,
        is_probing=lambda: False,
        set_paused=lambda _p: None,
        apply_settings=controller.apply_settings,
        list_windows=lambda: [],
        apply_transaction=controller._apply_settings_transaction,
        start_reprobe=lambda _w: False,
    )
    cleaned: list[int] = []
    monkeypatch.setattr(
        controller, "_prune_expired_data", lambda _learner, days: cleaned.append(days)
    )
    controller._privacy_cleanup_settings = old

    def fail_save(*_args: Any) -> None:
        blocked.add(ord("F"))
        qapp.processEvents()
        controller._flush_settings_cleanup()
        assert controller.wait_privacy_cleanup()
        controller._schedule_privacy_cleanup()
        assert controller.wait_privacy_cleanup()
        assert 30 not in cleaned
        raise OSError("disk failure")

    monkeypatch.setattr(app_panel, "save_settings", fail_save)
    changed = replace(
        old,
        hotkeys={**old.hotkeys, "fit": "Ctrl+Alt+G", "save": "Ctrl+Alt+H"},
        learning_retention_days=30,
    )
    error = OSError if fit_unavailable_at_start else RuntimeError
    with pytest.raises(error, match="disk failure|fit"):
        backend.apply_settings(changed)
    qapp.processEvents()
    assert controller.settings is old
    assert backend.get_settings() is old
    assert load_settings(path).hotkeys == old.hotkeys
    assert load_settings(path).learning_retention_days == 90
    assert "fit" not in hotkeys._by_name
    assert controller._hotkey_state["fit"] == ("Ctrl+Alt+F", False)
    assert controller._hotkey_state["save"] == ("Ctrl+Alt+S", True)
    assert hotkeys._by_name["save"].combo == "Ctrl+Alt+S"
    assert all(
        entry.combo not in ("Ctrl+Alt+G", "Ctrl+Alt+H") for entry in hotkeys._by_name.values()
    )
    assert cleaned == [90, 90]
    hotkeys.unregister_all()
    store.close()


def test_transaction_cleanup_is_queued_only_after_save(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    controller, store, _, _, hotkeys, _, _ = _build_controller(qapp)
    monkeypatch.setattr(controller._probe, "set_toast_timeout_ms", lambda _ms: None, raising=False)
    monkeypatch.setattr(controller, "sync_observer", lambda: None)
    cleaned: list[int] = []
    monkeypatch.setattr(
        controller,
        "_schedule_privacy_cleanup",
        lambda: cleaned.append(controller.settings.learning_retention_days),
    )

    def save() -> None:
        qapp.processEvents()
        assert cleaned == []

    assert (
        controller._apply_settings_transaction(
            replace(controller.settings, learning_retention_days=30), save
        )
        == []
    )
    qapp.processEvents()
    assert cleaned == [30]
    hotkeys.unregister_all()
    store.close()


def test_fit_hit_pushes_undo_before_set_window_rect_and_logs_ms(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    """一键适配命中缓存时，必须先 push 撤销栈再调 set_window_rect，并记录毫秒耗时。"""
    controller, store, undo_stack, _tray, _hotkeys, messages, _quit = _build_controller(qapp)
    win = _make_win(hwnd=0x2201, rect=Rect(150, 120, 1800, 1100))
    store.put(_make_profile(win, width=1280, height=860, anchor=Anchor.KEEP))

    events: list[tuple[str, Any]] = []

    def _fake_push(windows: list[WindowInfo]) -> None:
        events.append(("push", [w.hwnd for w in windows]))

    def _fake_set_rect(hwnd: int, rect: Rect) -> None:
        events.append(("set_window_rect", (hwnd, rect)))

    monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
    monkeypatch.setattr(undo_stack, "push", _fake_push)
    monkeypatch.setattr(winapi, "set_window_rect", _fake_set_rect)

    with caplog.at_level(logging.INFO, logger="wm.app"):
        ok = controller.fit_foreground()

    assert ok is True
    assert events == [
        ("push", [0x2201]),
        ("set_window_rect", (0x2201, Rect(150, 120, 1280, 860))),
    ]
    assert messages == []
    assert any("一键适配完成" in rec.message and "ms" in rec.message for rec in caplog.records)
    controller.shutdown()


def test_fit_miss_starts_auto_probe(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """缓存未命中时启动自动探测（交给探测流程），控制器自己不移动窗口也不弹气泡。"""
    controller, _store, undo_stack, _tray, _hotkeys, messages, _quit = _build_controller(qapp)
    flow = controller.probe_flow
    win = _make_win(hwnd=0x2202, process_name="notepad.exe")
    set_called: list[int] = []

    monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
    monkeypatch.setattr(winapi, "set_window_rect", lambda hwnd, _r: set_called.append(hwnd))

    assert controller.fit_foreground() is True
    assert flow.started == [(0x2202, False)]  # type: ignore[attr-defined]
    assert set_called == []
    assert len(undo_stack) == 0
    assert messages == []

    # 探测进行中再按 Ctrl+Alt+F：忽略（只记日志）
    flow.busy = True  # type: ignore[misc]
    assert controller.fit_foreground() is False
    assert flow.started == [(0x2202, False)]  # type: ignore[attr-defined]
    controller.shutdown()
    assert flow.calls[-1] == "shutdown"  # type: ignore[attr-defined]


@pytest.mark.parametrize("process_name", [" WeChat.EXE ", "Weixin.Exe", " player.exe ", ""])
def test_private_window_blocks_image_actions_but_allows_saved_geometry(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch, process_name: str
) -> None:
    controller, store, undo_stack, _tray, _hotkeys, messages, _quit = _build_controller(qapp)
    controller.settings.local_only_apps = [" Player.EXE "]
    win = _make_win(process_name=process_name)
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
    monkeypatch.setattr(winapi, "get_window_info", lambda _hwnd: win)
    moved: list[int] = []
    monkeypatch.setattr(winapi, "set_window_rect", lambda hwnd, _rect: moved.append(hwnd))

    def unexpected_video(*_args: object) -> bool:
        pytest.fail("隐私窗口不应启动视频截图")

    monkeypatch.setattr(controller._video_fit, "start", unexpected_video)
    try:
        assert not controller.fit_foreground()
        assert not controller.reprobe_foreground()
        assert not controller.reprobe_window(win)
        assert not controller.video_fit_foreground()
        controller._hinted_win = win
        controller._fit_hinted_video()
        assert controller.probe_flow.started == []  # type: ignore[attr-defined]
        assert moved == [] and len(undo_stack) == 0
        assert len(messages) == 5
        assert all(message == MSG_CAPTURE_PRIVATE for _, message in messages)

        store.put(_make_profile(win, width=1000, height=700))
        assert controller.fit_foreground()
        assert moved == [win.hwnd]
        assert controller.probe_flow.started == []  # type: ignore[attr-defined]
    finally:
        controller.shutdown()


def test_fit_handles_elevated_window_access_denied(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """管理员提权窗口触发 WindowAccessDenied 时不崩溃，弹出友好气泡提示。"""
    controller, store, undo_stack, _tray, _hotkeys, messages, _quit = _build_controller(qapp)
    win = _make_win(hwnd=0x2203, process_name="msedge.exe", title="Edge")
    store.put(_make_profile(win, width=1200, height=800))

    monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
    monkeypatch.setattr(undo_stack, "push", lambda _wins: None)

    def _raise_denied(hwnd: int, _rect: Rect) -> None:
        raise WindowAccessDenied(hwnd)

    monkeypatch.setattr(winapi, "set_window_rect", _raise_denied)

    assert controller.fit_foreground() is False
    assert len(messages) == 1
    assert messages[0][0] == APP_NAME
    assert "管理员权限" in messages[0][1]
    assert "Edge" in messages[0][1]
    controller.shutdown()


def test_save_foreground_writes_manual_profile_and_shows_bubble(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Ctrl+Alt+S 将当前窗口保存为 MANUAL / KEEP Profile，并弹出友好气泡提示。"""
    controller, store, _undo, _tray, _hotkeys, messages, _quit = _build_controller(qapp)
    wechat = _make_win(
        hwnd=0x2301,
        process_name="WeChat.exe",
        class_name="WeChatMainWndForPC",
        title="微信",
        rect=Rect(200, 150, 1280, 860),
    )
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: wechat)
    monkeypatch.setattr(winapi, "is_window_maximized", lambda _hwnd: False)
    monkeypatch.setattr(winapi, "is_window_minimized", lambda _hwnd: False)

    assert controller.save_foreground() is True

    saved = store.get(make_key(wechat))
    assert saved is not None
    assert saved.source is ProfileSource.MANUAL
    assert saved.anchor is Anchor.KEEP
    assert saved.width == 1280
    assert saved.height == 860
    assert saved.score is None
    assert messages == [(APP_NAME, "已记住 微信 1280×860")]

    # 未在内置映射表中的应用名应自动去掉 .exe 后缀
    custom_app = _make_win(
        hwnd=0x2302,
        process_name="CustomTool.exe",
        class_name="CustomWnd",
        title="自定义工具",
        rect=Rect(50, 50, 960, 720),
    )
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: custom_app)
    assert controller.save_foreground() is True
    assert messages[-1] == (APP_NAME, "已记住 customtool 960×720")
    controller.shutdown()


def test_save_foreground_rejects_maximized_window(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """目标窗口最大化时按 Ctrl+Alt+S 仅提示“请先还原窗口再保存”，不写入 store。"""
    controller, store, _undo, _tray, _hotkeys, messages, _quit = _build_controller(qapp)
    edge = _make_win(
        hwnd=0x2311,
        process_name="msedge.exe",
        class_name="Chrome_WidgetWin_1",
        title="Edge",
        rect=Rect(0, 0, 2560, 1392),
    )
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: edge)
    monkeypatch.setattr(winapi, "is_window_maximized", lambda hwnd: hwnd == 0x2311)
    monkeypatch.setattr(winapi, "is_window_minimized", lambda _hwnd: False)

    assert controller.save_foreground() is False
    assert store.get(make_key(edge)) is None
    assert messages == [(APP_NAME, MSG_RESTORE_BEFORE_SAVE)]
    controller.shutdown()


def test_save_foreground_rejects_minimized_window_before_size_check(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """目标窗口最小化时按 Ctrl+Alt+S 先于尺寸校验提示“请先还原窗口再保存”，不写入 store。"""
    controller, store, _undo, _tray, _hotkeys, messages, _quit = _build_controller(qapp)
    minimized = _make_win(
        hwnd=0x2312,
        process_name="msedge.exe",
        class_name="Chrome_WidgetWin_1",
        title="Edge",
        # 故意给非正宽高，验证最小化检查在尺寸 <= 0 校验之前执行
        rect=Rect(-32000, -32000, 0, 0),
    )
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: minimized)
    monkeypatch.setattr(winapi, "is_window_maximized", lambda _hwnd: False)
    monkeypatch.setattr(winapi, "is_window_minimized", lambda hwnd: hwnd == 0x2312)

    assert controller.save_foreground() is False
    assert store.get(make_key(minimized)) is None
    assert messages == [(APP_NAME, MSG_RESTORE_BEFORE_SAVE)]
    controller.shutdown()


@pytest.mark.parametrize(
    "exc_factory",
    [
        lambda: ValueError("无效的窗口句柄"),
        lambda: OSError("窗口读取失败"),
    ],
    ids=["ValueError", "OSError"],
)
def test_fit_window_by_hwnd_falls_back_to_foreground_on_stale_handle(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
    exc_factory: Any,
) -> None:
    """托盘锁存句柄失效（抛 ValueError / OSError）时回退当前前台窗口并成功适配、不报错。"""
    controller, store, undo_stack, _tray, _hotkeys, messages, _quit = _build_controller(qapp)
    fg_win = _make_win(
        hwnd=0x2320,
        process_name="msedge.exe",
        class_name="Chrome_WidgetWin_1",
        title="Edge",
        rect=Rect(100, 100, 1600, 1000),
    )
    store.put(_make_profile(fg_win, width=1200, height=820))

    resized: list[tuple[int, Rect]] = []

    def _raise_stale(_hwnd: int) -> WindowInfo:
        raise exc_factory()

    monkeypatch.setattr(winapi, "get_window_info", _raise_stale)
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: fg_win)
    monkeypatch.setattr(undo_stack, "push", lambda _wins: None)
    monkeypatch.setattr(winapi, "set_window_rect", lambda hwnd, r: resized.append((hwnd, r)))

    assert controller.fit_window_by_hwnd(0xDEAD) is True
    assert resized == [(0x2320, Rect(100, 100, 1200, 820))]
    assert messages == []

    # 回退读取当前前台窗口仍返回 None 时，才提示 MSG_NO_TARGET_WINDOW 并返回 False
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: None)
    assert controller.fit_window_by_hwnd(0xDEAD) is False
    assert messages == [(APP_NAME, MSG_NO_TARGET_WINDOW)]
    controller.shutdown()


def test_undo_last_with_and_without_history_and_access_denied(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """验证撤销在空栈、有记录以及遇到权限拒绝时的返回值与气泡文案。"""
    controller, _store, undo_stack, tray, _hotkeys, messages, _quit = _build_controller(qapp)

    # 1) 空撤销栈
    monkeypatch.setattr(undo_stack, "pop_and_restore", lambda: False)
    assert controller.undo_last() is False
    assert messages[-1] == (APP_NAME, MSG_UNDO_EMPTY)

    # 2) 有记录并成功恢复
    monkeypatch.setattr(undo_stack, "pop_and_restore", lambda: True)
    assert controller.undo_last() is True
    assert messages[-1] == (APP_NAME, MSG_UNDO_DONE)
    assert tray.captured_kinds[-1] is NotifyKind.SUCCESS  # type: ignore[attr-defined]

    # 3) 恢复时遇到提权窗口拒绝，不崩溃并提示
    def _raise_denied() -> bool:
        raise WindowAccessDenied(0x2401)

    monkeypatch.setattr(undo_stack, "pop_and_restore", _raise_denied)
    assert controller.undo_last() is False
    assert "管理员权限" in messages[-1][1]
    assert tray.captured_kinds[-1] is NotifyKind.ERROR  # type: ignore[attr-defined]
    controller.shutdown()


def test_probe_paused_message_is_warning(qapp: QApplication) -> None:
    """暂停时按视频适配热键：提示“已暂停”，严重程度为 WARNING（需注意但非失败）。"""
    controller, _store, _undo, tray, hotkeys, messages, _quit = _build_controller(qapp)
    hotkeys.set_paused(True)
    assert controller.video_fit_foreground() is False
    assert messages[-1][1] == MSG_PROBE_PAUSED
    assert tray.captured_kinds[-1] is NotifyKind.WARNING  # type: ignore[attr-defined]
    controller.shutdown()


def test_undo_last_reports_partial_restore_failure(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    """部分窗口还原被拒、其余成功时，撤销热键不抛异常，弹出失败提示并写日志。"""
    controller, _store, undo_stack, _tray, _hotkeys, messages, _quit = _build_controller(qapp)

    def _raise_partial() -> bool:
        raise UndoRestoreError("撤销窗口失败", [RuntimeError("窗口 1 恢复失败")])

    monkeypatch.setattr(undo_stack, "pop_and_restore", _raise_partial)
    with caplog.at_level(logging.WARNING):
        assert controller.undo_last() is False
    assert messages[-1] == (APP_NAME, "撤销失败，请查看日志")
    assert _tray.captured_kinds[-1] is NotifyKind.ERROR  # type: ignore[attr-defined]
    assert "窗口 1 恢复失败" in caplog.text
    controller.shutdown()


def test_tray_signals_pause_fit_quit_and_hotkey_dispatch(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """验证托盘信号、暂停联动、热键经 QTimer.singleShot(0) 异步派发与安全退出清理。"""
    controller, store, undo_stack, tray, hotkeys, messages, quit_called = _build_controller(
        qapp,
        register_results={"fit": True, "save": True, "undo": False, "reprobe": True},
    )
    controller.wire_signals()

    # 部分快捷键注册失败时应通过气泡提示用户
    failed = controller.register_default_hotkeys()
    assert failed == ["undo"]
    assert len(messages) == 1
    assert "Ctrl+Alt+Z" in messages[0][1]

    # 触发 reprobe 热键：原生事件回调内仅排入 QTimer.singleShot(0)，不立即同步执行
    flow = controller.probe_flow
    fg_win = _make_win(hwnd=0x2501, process_name="notepad.exe")
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: fg_win)
    reprobe_id = hotkeys._by_name["reprobe"].hotkey_id
    messages.clear()
    assert hotkeys._handle_hotkey_id(reprobe_id) is True
    assert flow.started == []  # type: ignore[attr-defined]
    qapp.processEvents()
    # 重新探测忽略缓存，直接交给探测流程（reprobe=True）
    assert flow.started == [(0x2501, True)]  # type: ignore[attr-defined]
    assert messages == []

    # 托盘点击“暂停” -> 热键暂停（并取消探测 / 收尾结果），触发热键不再排入回调
    tray.pause_action.trigger()
    assert hotkeys.paused is True
    assert "paused" in flow.calls  # type: ignore[attr-defined]
    assert hotkeys._handle_hotkey_id(reprobe_id) is True
    qapp.processEvents()
    assert flow.started == [(0x2501, True)]  # type: ignore[attr-defined]
    assert messages == []

    # 恢复后重新生效
    tray.pause_action.trigger()
    assert hotkeys.paused is False

    # 托盘“一键适配”信号按捕获的 hwnd 调用 get_window_info 并恢复尺寸
    win = _make_win(hwnd=0x1234, rect=Rect(100, 100, 1600, 1000))
    store.put(_make_profile(win, width=1100, height=750))
    resized: list[tuple[int, Rect]] = []
    monkeypatch.setattr(winapi, "get_window_info", lambda hwnd: win if hwnd == 0x1234 else None)
    monkeypatch.setattr(undo_stack, "push", lambda _wins: None)
    monkeypatch.setattr(winapi, "set_window_rect", lambda hwnd, r: resized.append((hwnd, r)))

    tray.menu.aboutToShow.emit()
    tray.fit_action.trigger()
    assert resized == [(0x1234, Rect(100, 100, 1100, 750))]

    # 托盘“退出”信号：注销热键、隐藏托盘、关闭数据库并调用 quit_callback
    unregister_called: list[bool] = []
    orig_unregister_all = hotkeys.unregister_all
    monkeypatch.setattr(
        hotkeys,
        "unregister_all",
        lambda: (unregister_called.append(True), orig_unregister_all())[1],
    )
    tray.quit_action.trigger()
    assert unregister_called == [True]
    assert quit_called == [True]
    # 重复调用 shutdown 应幂等不抛错
    controller.shutdown()


# ---------------------------------------------------------------------------
# 3. SingleInstanceGuard、日志初始化与 main() 启动顺序测试
# ---------------------------------------------------------------------------


def test_single_instance_guard_second_launch_exits_and_closes_handle() -> None:
    """mock CreateMutexW 返回 ERROR_ALREADY_EXISTS 时应关闭重复句柄并返回 False。"""
    closed: list[int] = []
    calls = 0

    def _fake_create(_name: str) -> tuple[int, int]:
        nonlocal calls
        calls += 1
        if calls == 1:
            return (1001, 0)
        return (1002, ERROR_ALREADY_EXISTS)

    def _fake_close(handle: int) -> bool:
        closed.append(handle)
        return True

    first = SingleInstanceGuard(
        "Local\\TestGuardMock",
        create_mutex_fn=_fake_create,
        close_handle_fn=_fake_close,
    )
    second = SingleInstanceGuard(
        "Local\\TestGuardMock",
        create_mutex_fn=_fake_create,
        close_handle_fn=_fake_close,
    )

    assert first.acquire() is True
    assert first.acquired is True

    # 第二次启动检测到 ERROR_ALREADY_EXISTS，立刻释放 1002 并返回 False
    assert second.acquire() is False
    assert second.acquired is False
    assert closed == [1002]

    # 首个实例退出时释放 1001（幂等）
    first.release()
    first.release()
    assert first.acquired is False
    assert closed == [1002, 1001]


@pytest.mark.skipif(sys.platform != "win32", reason="仅在 Windows 上测试真实命名互斥量")
def test_single_instance_guard_real_win32_mutex() -> None:
    """在真实 Windows 环境下验证同名命名互斥量阻止双开、释放后可再次获取。"""
    mutex_name = f"Local\\AdaptiveWM_Test_{uuid.uuid4().hex}"
    g1 = SingleInstanceGuard(mutex_name)
    g2 = SingleInstanceGuard(mutex_name)
    try:
        assert g1.acquire() is True
        assert g2.acquire() is False
    finally:
        g1.release()
        g2.release()

    g3 = SingleInstanceGuard(mutex_name)
    try:
        assert g3.acquire() is True
    finally:
        g3.release()


def test_main_startup_order_and_exits_early_when_already_running(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    """验证 main() 先调用 enable_dpi_awareness -> 日志 -> 单实例检查，双开时不建 QApplication。"""
    order: list[str] = []
    qapp_created: list[bool] = []

    monkeypatch.setattr(winapi, "enable_dpi_awareness", lambda: order.append("dpi"))

    def _fake_configure_logging() -> Path:
        order.append("logging")
        return configure_logging(tmp_path / "awm.log")

    class _BusyGuard:
        def acquire(self) -> bool:
            order.append("guard_acquire")
            return False

        def release(self) -> None:
            order.append("guard_release")

    def _fail_if_qapp(*_args: Any, **_kwargs: Any) -> Any:
        qapp_created.append(True)
        raise AssertionError("双开退出时不应创建 QApplication")

    monkeypatch.setattr(app_mod, "configure_logging", _fake_configure_logging)
    monkeypatch.setattr(app_mod, "SingleInstanceGuard", _BusyGuard)
    monkeypatch.setattr(app_mod, "QApplication", _fail_if_qapp)
    notified: list[bool] = []
    # 不能真的去通知开发机上正在运行的实例
    monkeypatch.setattr(app_mod, "notify_running_instance", lambda: notified.append(True) or False)

    app_mod.main()
    assert notified == [True]

    assert order == ["dpi", "logging", "guard_acquire"]
    assert qapp_created == []
    assert (tmp_path / "awm.log").exists()


def test_main_full_startup_sequence_and_finally_cleanup(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    """验证 main() 完整启动顺序及异常退出时 finally 兜底清理全部资源。"""
    order: list[str] = []

    monkeypatch.setattr(winapi, "enable_dpi_awareness", lambda: order.append("dpi"))
    monkeypatch.setattr(
        app_mod,
        "configure_logging",
        lambda: (order.append("logging"), configure_logging(tmp_path / "awm_full.log"))[1],
    )

    class _FakeGuard:
        def acquire(self) -> bool:
            order.append("guard_acquire")
            return True

        def release(self) -> None:
            order.append("guard_release")

    class _FakeQApp:
        def __init__(self, _argv: list[str]) -> None:
            order.append("qapp_init")

        def setQuitOnLastWindowClosed(self, flag: bool) -> None:
            order.append(f"quit_on_last={flag}")

        def setWindowIcon(self, _icon: Any) -> None:
            return None

        def quit(self) -> None:
            order.append("qapp_quit")

        def exec(self) -> int:
            order.append("qapp_exec")
            return 0

    class _FakeStore:
        def __init__(self) -> None:
            order.append("store_init")

        def close(self) -> None:
            order.append("store_close")

    class _FakeSignal:
        def connect(self, _cb: Any) -> None:
            return None

    class _FakeTray:
        def __init__(self) -> None:
            self.fit_requested = _FakeSignal()
            self.arrange_requested = _FakeSignal()
            self.pause_toggled = _FakeSignal()
            self.quit_requested = _FakeSignal()
            self.undo_requested = _FakeSignal()
            self.settings_requested = _FakeSignal()
            self.onboarding_requested = _FakeSignal()
            self.capsule_toggled = _FakeSignal()
            order.append("tray_init")

        def show(self) -> None:
            order.append("tray_show")

        def hide(self) -> None:
            order.append("tray_hide")

        def set_arrange_enabled(self, _enabled: bool) -> None:
            return None

        def set_capsule_visible(self, _visible: bool) -> None:
            return None

        def show_message(self, _t: str, _m: str, _d: int = 3000, **_kw: object) -> None:
            return None

    class _FakeHotkeys:
        def __init__(self, _app: Any) -> None:
            order.append("hotkeys_init")

        def register(self, name: str, _combo: str, _cb: Any) -> bool:
            order.append(f"register:{name}")
            return True

        def set_paused(self, _paused: bool) -> None:
            return None

        def unregister_all(self) -> None:
            order.append("hotkeys_unregister_all")

    monkeypatch.setattr(app_mod, "SingleInstanceGuard", _FakeGuard)
    monkeypatch.setattr(app_mod, "QApplication", _FakeQApp)
    monkeypatch.setattr(app_mod, "start_launch_splash", lambda: None)
    monkeypatch.setattr(app_mod, "save_settings", lambda _settings: None)
    monkeypatch.setattr(app_mod, "ProfileStore", _FakeStore)
    monkeypatch.setattr(app_mod, "TrayController", _FakeTray)
    monkeypatch.setattr(app_mod, "HotkeyManager", _FakeHotkeys)

    class _FakeWindow:
        def __init__(self, _backend: Any) -> None:
            pass

        def show_and_raise(self) -> None:
            return None

    class _FakeInstanceServer:
        activated = _FakeSignal()
        quit_requested = _FakeSignal()

        def __init__(self, _parent: Any) -> None:
            pass

        def listen(self) -> bool:
            return True

        def close(self) -> None:
            order.append("instance_close")

    monkeypatch.setattr(app_mod, "SettingsWindow", _FakeWindow)
    monkeypatch.setattr(app_mod, "InstanceServer", _FakeInstanceServer)
    monkeypatch.setattr(app_mod, "load_settings", lambda: app_mod.Settings())
    # 假 QApplication 没有 setStyle / setFont 等；主题安装另有 test_theme 覆盖，这里桩掉
    monkeypatch.setattr(app_mod, "ensure_installed", lambda _app: None)
    from wm import uia

    monkeypatch.setattr(uia, "prewarm", lambda: order.append("uia_prewarm"))

    app_mod.main()

    # 关键启动顺序断言
    assert order[:5] == [
        "dpi",
        "logging",
        "guard_acquire",
        "qapp_init",
        "quit_on_last=False",
    ]
    assert order.index("tray_show") < order.index("qapp_exec")
    assert order.index("register:fit") < order.index("qapp_exec")
    assert order.index("register:save") < order.index("qapp_exec")
    assert order.index("register:undo") < order.index("qapp_exec")
    assert order.index("register:reprobe") < order.index("qapp_exec")
    assert order.index("register:arrange") < order.index("qapp_exec")
    # 托盘显示后、进入事件循环前预热 UIA
    assert order.index("tray_show") < order.index("uia_prewarm") < order.index("qapp_exec")
    # 退出后兜底释放顺序
    assert order[-4:] == [
        "hotkeys_unregister_all",
        "tray_hide",
        "store_close",
        "guard_release",
    ]
    assert app_mod._hang_timer_holder == []
    assert app_mod._hang_log_file is None


def test_hang_watchdog_install_and_uninstall_cleans_up(
    qapp: QApplication,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    """验证卡死看门狗安装与卸载：退出后必须停止 QTimer、取消 faulthandler 并关闭日志文件。"""
    del qapp
    import faulthandler

    dump_calls: list[tuple[float, bool, Any]] = []
    cancel_calls: list[bool] = []
    monkeypatch.setattr(
        faulthandler,
        "dump_traceback_later",
        lambda sec, repeat=False, file=None: dump_calls.append((sec, repeat, file)),
    )
    monkeypatch.setattr(
        faulthandler,
        "cancel_dump_traceback_later",
        lambda: cancel_calls.append(True),
    )

    app_mod._install_hang_watchdog(tmp_path / "hang.log")
    try:
        assert len(app_mod._hang_timer_holder) == 1
        timer = app_mod._hang_timer_holder[0]
        log_file = app_mod._hang_log_file
        assert timer.isActive()
        assert log_file is not None and not log_file.closed
        assert len(dump_calls) == 1

        cancels_before = len(cancel_calls)
        app_mod._uninstall_hang_watchdog()
        assert len(cancel_calls) == cancels_before + 1
        assert app_mod._hang_timer_holder == []
        assert not timer.isActive()
        assert log_file.closed
        assert app_mod._hang_log_file is None

        # 重复卸载保持幂等
        app_mod._uninstall_hang_watchdog()
    finally:
        app_mod._uninstall_hang_watchdog()


def test_tray_undo_action_triggers_controller_undo(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """托盘“撤销上一步”不能是死按钮：点击后要走到 undo_last。"""
    controller, _store, _undo, tray, _hk, _msgs, _quit = _build_controller(qapp)
    calls: list[bool] = []
    # 先替换再 wire_signals：信号连接的是 wire_signals 时刻的 undo_last
    monkeypatch.setattr(controller, "undo_last", lambda: calls.append(True) or True)
    controller.wire_signals()
    tray.undo_action.trigger()
    assert calls == [True]
    controller.shutdown()


def _onboarding_controller(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> tuple[AppController, TrayController, list[int]]:
    controller, _store, _undo, tray, _hk, _msgs, _quit = _build_controller(qapp)
    saves: list[int] = []
    monkeypatch.setattr(app_mod, "save_settings", lambda _s: saves.append(1))
    return controller, tray, saves


def test_tray_onboarding_opens_real_window_without_duplicates(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """托盘“重新查看引导”弹出真实引导窗口；已打开时再点只置前，不会开第二个。"""
    controller, tray, _saves = _onboarding_controller(qapp, monkeypatch)
    controller.wire_signals()

    tray.onboarding_action.trigger()
    first = controller._onboarding
    assert first is not None and first.isVisible()
    tray.onboarding_action.trigger()
    assert controller.show_onboarding() is True
    assert controller._onboarding is first
    controller.shutdown()
    assert controller._onboarding is None


def test_onboarding_skip_and_start_persist_done(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """跳过 / 开始使用都把 onboarding_done 写回设置并落盘；之后可再次打开。"""
    controller, _tray, saves = _onboarding_controller(qapp, monkeypatch)
    assert controller.settings.onboarding_done is False

    controller.show_onboarding()
    window = controller._onboarding
    assert window is not None
    window.skip()
    assert controller.settings.onboarding_done is True
    assert saves == [1]

    # 从托盘重新查看：窗口从头开始，走到最后一页“开始使用”也不会重复写盘
    controller.show_onboarding()
    again = controller._onboarding
    assert again is not None and again is not window
    assert again.page == 0
    for _ in range(3):
        again.go_next()
    again.go_next()
    assert saves == [1]
    controller.shutdown()


def test_onboarding_minimized_window_is_restored(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """引导被最小化后再点“重新查看引导”：要还原并置前，而不是原地不动。"""
    controller, _tray, _saves = _onboarding_controller(qapp, monkeypatch)
    controller.show_onboarding()
    window = controller._onboarding
    assert window is not None
    window.showMinimized()
    assert window.isMinimized()
    controller.show_onboarding()
    assert controller._onboarding is window and not window.isMinimized()
    controller.shutdown()


def test_apply_settings_never_resets_onboarding_done(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """设置页在引导完成前打开、完成后才点“应用”：表单里的旧 False 不能覆盖已完成。"""
    controller, _tray, _saves = _onboarding_controller(qapp, monkeypatch)
    monkeypatch.setattr(controller._probe, "set_toast_timeout_ms", lambda _ms: None, raising=False)
    monkeypatch.setattr(controller, "sync_observer", lambda: None)
    stale = replace(controller.settings, onboarding_done=False)
    controller.settings.onboarding_done = True
    saved: list[bool] = []
    assert (
        controller._apply_settings_transaction(stale, lambda: saved.append(stale.onboarding_done))
        == []
    )
    assert saved == [True] and controller.settings.onboarding_done is True
    controller.shutdown()


def test_apply_runtime_settings_refreshes_open_onboarding_keycaps(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    controller, _tray, _saves = _onboarding_controller(qapp, monkeypatch)
    monkeypatch.setattr(controller._probe, "set_toast_timeout_ms", lambda _ms: None, raising=False)
    monkeypatch.setattr(controller, "sync_observer", lambda: None)
    controller.show_onboarding()
    window = controller._onboarding
    assert window is not None
    new = replace(controller.settings, hotkeys={**controller.settings.hotkeys, "fit": "Ctrl+Alt+G"})
    controller.settings = new
    controller._apply_runtime_settings(new)
    assert window._key_rows[0].combo == "Ctrl+Alt+G"
    controller.shutdown()


def test_onboarding_auto_shows_only_when_not_done(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """首次启动自动弹出；已完成后不再自动弹出；退出时静默关闭且不记为完成。"""
    controller, _tray, saves = _onboarding_controller(qapp, monkeypatch)
    controller.start_onboarding()
    assert controller._onboarding is not None
    controller.shutdown()
    assert controller.settings.onboarding_done is False and saves == []

    done, _tray2, _saves2 = _onboarding_controller(qapp, monkeypatch)
    done.settings.onboarding_done = True
    done.start_onboarding()
    assert done._onboarding is None
    done.shutdown()


def _capsule_controller(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> tuple[AppController, TrayController, list[int]]:
    controller, _store, _undo, tray, _hk, _msgs, _quit = _build_controller(qapp)
    saves: list[int] = []
    monkeypatch.setattr(app_mod, "save_settings", lambda _s: saves.append(1))
    return controller, tray, saves


def test_capsule_toggle_creates_host_syncs_tray_and_cleans_up(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    controller, tray, saves = _capsule_controller(qapp, monkeypatch)
    controller.wire_signals()
    assert controller._capsule is None  # 默认关闭，不创建窗口
    tray.capsule_action.trigger()  # 托盘菜单 → 显示
    assert controller._capsule is not None and controller.settings.floating_capsule_enabled
    assert controller._capsule.widget.isVisible() and saves
    assert tray.capsule_action.text() == "隐藏边缘条"
    assert controller.toggle_capsule() is True  # 全局快捷键 → 隐藏
    assert not controller.settings.floating_capsule_enabled
    assert not controller._capsule.widget.isVisible()
    assert tray.capsule_action.text() == "显示边缘条"
    host = controller._capsule
    controller.shutdown()
    assert controller._capsule is None and not host.widget.isVisible()


def test_capsule_actions_route_to_controller_slots(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    controller, _tray, _saves = _capsule_controller(qapp, monkeypatch)
    calls: list[str] = []
    monkeypatch.setattr(controller, "arrange_desktop", lambda: calls.append("arrange"))
    monkeypatch.setattr(controller, "undo_last", lambda: calls.append("undo"))
    monkeypatch.setattr(controller, "cycle_stack", lambda: calls.append("stack"))
    monkeypatch.setattr(controller, "open_settings", lambda: calls.append("settings"))
    monkeypatch.setattr(controller, "fit_window_by_hwnd", lambda h: calls.append(f"fit:{h}"))
    ctl = controller._ensure_capsule().controller
    ctl.arrange_requested.emit()
    ctl.undo_requested.emit()
    ctl.cycle_stack_requested.emit()
    ctl.settings_requested.emit()
    ctl.fit_requested.emit(7)
    assert calls == ["arrange", "undo", "stack", "settings", "fit:7"]
    controller.shutdown()


def test_start_capsule_and_apply_settings_follow_enabled_flag(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    controller, tray, _saves = _capsule_controller(qapp, monkeypatch)
    controller.start_capsule()
    assert controller._capsule is None and tray.capsule_action.text() == "显示边缘条"
    monkeypatch.setattr(controller, "sync_observer", lambda: None)
    monkeypatch.setattr(controller._probe, "set_toast_timeout_ms", lambda _ms: None, raising=False)
    controller._apply_runtime_settings(replace(controller.settings, floating_capsule_enabled=True))
    assert controller._capsule is not None and controller._capsule.widget.isVisible()
    assert tray.capsule_action.text() == "隐藏边缘条"
    controller.shutdown()
