"""叠放切换坞：纯几何 / 滚轮累计 / 窗口约束，以及 StackCycler 的 peek 与直接跳转。"""

from __future__ import annotations

import os

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication

from wm.arrange.stack_cycle import StackCycler
from wm.types import MonitorInfo, Rect, WindowInfo
from wm.ui.stack_dock import (
    StackDock,
    WheelStepper,
    badge_color,
    dock_window_flags,
    make_item,
    place_dock,
)

WORK = Rect(0, 0, 2560, 1400)


def _win(hwnd: int, rect: Rect) -> WindowInfo:
    mon = MonitorInfo(handle=1, work_area=WORK, dpi=96, resolution=(2560, 1440))
    return WindowInfo(hwnd, f"app{hwnd}.exe", "Cls", f"t{hwnd}", rect, mon, None)


def test_place_dock_centered_below_group() -> None:
    rects = [Rect(400, 100, 800, 600), Rect(432, 132, 800, 600)]
    r = place_dock(rects, WORK, 400, 48, 8)
    assert r.y == 732 + 8
    assert r.x + r.width // 2 == (400 + 1232) // 2


def test_place_dock_falls_back_inside_work_area_and_clamps_x() -> None:
    rects = [Rect(0, 100, 2560, 1300)]  # 窗口贴满底部，下面放不下
    r = place_dock(rects, WORK, 400, 48, 8)
    assert r.y + r.height <= WORK.height
    left = place_dock([Rect(0, 0, 100, 100)], WORK, 400, 48, 8)
    assert left.x >= WORK.x


def test_wheel_stepper_accumulates_notches() -> None:
    w = WheelStepper()
    assert w.feed(-120) == 1  # 向下一格 = 下一个
    assert w.feed(120) == -1
    assert w.feed(-40) == 0 and w.feed(-40) == 0 and w.feed(-40) == 1  # 触控板碎片累计


def test_badge_color_is_stable() -> None:
    assert badge_color("msedge.exe") == badge_color("msedge.exe")
    assert make_item(1, "Edge", "msedge.exe").badge == "E"
    assert make_item(1, "  ", "x").badge == "?"


def test_dock_window_flags_do_not_steal_focus() -> None:
    flags = dock_window_flags()
    assert flags & Qt.WindowType.WindowDoesNotAcceptFocus
    assert flags & Qt.WindowType.Tool
    assert not flags & Qt.WindowType.WindowTransparentForInput  # 要接收滚轮和点击


def test_stack_dock_picks_on_click_and_wheel() -> None:
    QApplication.instance() or QApplication([])
    picked: list[int] = []
    dock = StackDock(picked.append)
    items = [make_item(i, f"App{i}", f"p{i}") for i in (1, 2, 3)]
    dock.set_items(items, 2)
    assert dock.current_hwnd() == 2
    rect = dock._chip_rect(2)  # noqa: SLF001
    assert dock.chip_at(rect.center().x(), rect.center().y()) == 2
    assert dock.chip_at(-5, -5) == -1
    assert dock._wheel.feed(-120) == 1  # noqa: SLF001


def test_cycler_peek_and_resolve_hwnd() -> None:
    wins = [
        _win(1, Rect(400, 100, 800, 600)),
        _win(2, Rect(432, 132, 800, 600)),
        _win(3, Rect(464, 164, 800, 600)),
        _win(9, Rect(1800, 900, 300, 300)),
    ]
    c = StackCycler()
    group, idx = c.peek_group(2, wins)
    assert group == (1, 2, 3) and idx == 1
    assert c.peek_group(9, wins) == ((), -1)
    t = c.resolve_hwnd(3, 2, wins)
    assert t is not None and t.hwnd == 3 and t.index == 2
    assert c.resolve_hwnd(9, 2, wins) is None
