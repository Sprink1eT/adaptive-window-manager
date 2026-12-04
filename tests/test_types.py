"""共享数据类型与模块接口骨架的最小单元测试。"""

from __future__ import annotations

import importlib
import threading
from dataclasses import FrozenInstanceError

import pytest

from wm import app, capture, hotkey, prober, scorer, store, uia, winapi
from wm.types import (
    Anchor,
    MonitorInfo,
    Profile,
    ProfileKey,
    ProfileSource,
    Rect,
    WindowInfo,
)

ALL_MODULES = [
    "wm",
    "wm.types",
    "wm.winapi",
    "wm.store",
    "wm.hotkey",
    "wm.tray",
    "wm.app",
    "wm.capture",
    "wm.uia",
    "wm.scorer",
    "wm.prober",
]


def _sample_window() -> WindowInfo:
    """构造用于测试的样例 WindowInfo 对象。"""
    work_area = Rect(x=0, y=0, width=2560, height=1392)
    monitor = MonitorInfo(
        handle=1,
        work_area=work_area,
        dpi=120,
        resolution=(2560, 1440),
    )
    return WindowInfo(
        hwnd=1001,
        process_name="msedge.exe",
        class_name="Chrome_WidgetWin_1",
        title="Example - Edge",
        rect=Rect(x=100, y=100, width=1280, height=860),
        monitor=monitor,
        min_size=(500, 400),
    )


def _sample_profile() -> Profile:
    """构造用于测试的样例 Profile 对象。"""
    key = ProfileKey(
        process_name="msedge.exe",
        class_name="Chrome_WidgetWin_1",
        title_rule="bilibili.com",
        resolution=(2560, 1440),
        dpi=120,
    )
    return Profile(
        key=key,
        width=1280,
        height=860,
        anchor=Anchor.KEEP,
        source=ProfileSource.AUTO,
        score=92.5,
        updated_at=1_700_000_000.0,
    )


@pytest.mark.parametrize("module_name", ALL_MODULES)
def test_all_wm_modules_importable(module_name: str) -> None:
    """验证所有声明的 wm.* 模块均可正常导入。"""
    mod = importlib.import_module(module_name)
    assert mod is not None


def test_enums_and_dataclasses_constructible() -> None:
    """验证共享枚举、数据类及各模块输入输出数据类可正常构造。"""
    assert ProfileSource.AUTO.value == "auto"
    assert ProfileSource.MANUAL.value == "manual"
    assert Anchor.KEEP.value == "keep"
    assert Anchor.CENTER.value == "center"
    assert Anchor.LEFT.value == "left"

    win = _sample_window()
    prof = _sample_profile()
    signals = uia.UiaSignals(
        has_h_scrollbar=False,
        h_view_pct=100.0,
        v_view_pct=45.0,
        truncated_text_count=0,
        element_count=42,
    )
    score_inp = scorer.ScoreInput(
        rect=win.rect,
        uia=signals,
        image=None,
        prev_image=None,
    )

    assert win.process_name == "msedge.exe"
    assert prof.width == 1280
    assert signals.element_count == 42
    assert score_inp.rect == win.rect

    # Profile 为可变数据类，支持就地更新字段
    prof.score = 95.0
    assert prof.score == 95.0


def test_frozen_types_immutable_and_hashable() -> None:
    """验证 Rect、MonitorInfo、WindowInfo、ProfileKey 冻结不可变且可哈希。"""
    win = _sample_window()
    rect = win.rect
    monitor = win.monitor
    key = _sample_profile().key

    # 可哈希，可作为字典键或集合元素
    assert len({rect, rect}) == 1
    assert len({monitor, monitor}) == 1
    assert len({win, win}) == 1
    assert len({key, key}) == 1
    cache: dict[ProfileKey, int] = {key: 1}
    assert cache[key] == 1

    # 冻结不可变，修改属性必须抛出 FrozenInstanceError
    with pytest.raises(FrozenInstanceError):
        rect.width = 800  # type: ignore[misc]
    with pytest.raises(FrozenInstanceError):
        monitor.dpi = 96  # type: ignore[misc]
    with pytest.raises(FrozenInstanceError):
        win.title = "changed"  # type: ignore[misc]
    with pytest.raises(FrozenInstanceError):
        key.dpi = 96  # type: ignore[misc]


def test_interface_stubs_raise_not_implemented() -> None:
    """验证所有接口桩函数与方法均按约定抛出 NotImplementedError。"""
    win = _sample_window()
    prof = _sample_profile()
    key = prof.key

    # wm.app
    with pytest.raises(NotImplementedError):
        app.main()

    # wm.winapi
    with pytest.raises(NotImplementedError):
        winapi.enable_dpi_awareness()
    with pytest.raises(NotImplementedError):
        winapi.get_foreground_window()
    with pytest.raises(NotImplementedError):
        winapi.get_window_info(win.hwnd)
    with pytest.raises(NotImplementedError):
        winapi.list_visible_windows()
    with pytest.raises(NotImplementedError):
        winapi.set_window_rect(win.hwnd, win.rect)
    with pytest.raises(NotImplementedError):
        winapi.get_monitor_for_window(win.hwnd)

    undo_stack = winapi.UndoStack()
    with pytest.raises(NotImplementedError):
        undo_stack.push([win])
    with pytest.raises(NotImplementedError):
        undo_stack.pop_and_restore()

    # wm.store
    with pytest.raises(NotImplementedError):
        store.ProfileStore(":memory:")
    with pytest.raises(NotImplementedError):
        store.make_key(win)

    profile_store = store.ProfileStore.__new__(store.ProfileStore)
    with pytest.raises(NotImplementedError):
        profile_store.get(key)
    with pytest.raises(NotImplementedError):
        profile_store.put(prof)
    with pytest.raises(NotImplementedError):
        profile_store.delete(key)
    with pytest.raises(NotImplementedError):
        profile_store.list_all()
    with pytest.raises(NotImplementedError):
        profile_store.export_json("out.json")
    with pytest.raises(NotImplementedError):
        profile_store.import_json("in.json")

    # wm.hotkey
    hotkey_mgr = hotkey.HotkeyManager()
    with pytest.raises(NotImplementedError):
        hotkey_mgr.register("fit", "Ctrl+Alt+F", lambda: None)
    with pytest.raises(NotImplementedError):
        hotkey_mgr.unregister_all()

    # wm.capture
    with pytest.raises(NotImplementedError):
        capture.capture_window(win.hwnd)

    # wm.uia
    with pytest.raises(NotImplementedError):
        uia.read_signals(win.hwnd)

    # wm.scorer
    score_inp = scorer.ScoreInput(rect=win.rect, uia=None, image=None, prev_image=None)
    with pytest.raises(NotImplementedError):
        scorer.score(score_inp)

    # wm.prober
    with pytest.raises(NotImplementedError):
        prober.Prober().probe(win, threading.Event())
