"""引导窗口（任务 54b）：纯函数时间轴、翻页与按键、动画订阅生命周期、无障碍、离屏渲染。"""

from __future__ import annotations

from collections.abc import Iterator
from dataclasses import fields, is_dataclass
from typing import Any

import pytest
import shiboken6
from PySide6.QtCore import Qt
from PySide6.QtGui import QAccessible
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication

from wm.settings import DEFAULT_HOTKEYS
from wm.ui import motion
from wm.ui.onboarding import OnboardingWindow, gallery_screens
from wm.ui.onboarding import content as ct
from wm.ui.onboarding import timeline as tl
from wm.ui.onboarding.demos import DemoCanvas
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import SPRING_BOUNCY, SPRING_EFFECTS


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    return existing if isinstance(existing, QApplication) else QApplication([])


@pytest.fixture
def rich(monkeypatch: pytest.MonkeyPatch) -> None:
    """强制“允许位移动画”，避免依赖执行机器的系统动画开关。"""
    monkeypatch.setattr(motion, "rich_motion", lambda: True)


@pytest.fixture
def reduced(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(motion, "rich_motion", lambda: False)


_BASELINE: list[int] = []


def _new_subs() -> int:
    """本测试新增的帧时钟订阅数（排除别的测试模块遗留的）。"""
    return len(set(motion.FrameClock.shared()._subs) - set(_BASELINE))


@pytest.fixture(autouse=True)
def _clean_clock() -> Iterator[None]:
    """每个测试结束时不许留下新的帧时钟订阅（别的测试模块遗留的订阅不归我们管）。"""
    _BASELINE[:] = list(motion.FrameClock.shared()._subs)
    yield
    assert _new_subs() == 0, "测试结束时仍有未退订的帧时钟订阅（动画空转）"


def _window(**kwargs: Any) -> OnboardingWindow:
    return OnboardingWindow(lambda: DEFAULT_HOTKEYS, **kwargs)


def _show_active(win: OnboardingWindow) -> None:
    """窗口级快捷键只在窗口处于活动状态时生效，测试里要先把窗口激活。"""
    win.show()
    win.activateWindow()
    assert QTest.qWaitForWindowActive(win)


def _flatten(obj: object) -> list[float]:
    """把帧数据递归摊平成数字列表，便于整体比较。"""
    if is_dataclass(obj):
        return [x for f in fields(obj) for x in _flatten(getattr(obj, f.name))]
    if isinstance(obj, tuple | list):
        return [x for item in obj for x in _flatten(item)]
    return [float(obj)]  # type: ignore[arg-type]


# --------------------------------------------------------------------------- 时间轴


def test_cycle_length_is_three_to_four_seconds() -> None:
    assert 3.0 <= tl.CYCLE_SECONDS <= 4.0
    assert set(tl.FRAME_FUNCS) == set(tl.STATIC_T) == {"fit", "arrange", "stack", "edge"}


@pytest.mark.parametrize("kind", sorted(tl.FRAME_FUNCS))
def test_frames_clamp_out_of_range_progress(kind: str) -> None:
    fn = tl.FRAME_FUNCS[kind]
    assert _flatten(fn(-5.0)) == _flatten(fn(0.0))
    assert _flatten(fn(7.0)) == _flatten(fn(1.0))


def test_spring_progress_boundaries_and_overshoot() -> None:
    for params in (SPRING_BOUNCY["soft"], SPRING_BOUNCY["strong"], SPRING_EFFECTS["fast"]):
        assert tl.spring_progress(0.0, params) == pytest.approx(0.0, abs=1e-9)
        assert tl.spring_progress(1.0, params) == 1.0
        assert tl.spring_progress(2.0, params) == 1.0
    samples = [tl.spring_progress(i / 100, SPRING_BOUNCY["strong"]) for i in range(101)]
    assert max(samples) > 1.0  # 弹性：越过终点再回落
    critical = [tl.spring_progress(i / 100, SPRING_EFFECTS["fast"]) for i in range(101)]
    assert max(critical) <= 1.0 and critical == sorted(critical)  # 阻尼比 1：单调不过冲


def test_segment_and_pulse_edges() -> None:
    assert tl.segment(0.2, 0.5, 0.5) == 0.0 and tl.segment(0.6, 0.5, 0.5) == 1.0
    assert tl.segment(-1, 0, 1) == 0.0 and tl.segment(2, 0, 1) == 1.0
    assert tl.pulse(0.0, 0.2, 0.4) == pytest.approx(0.0, abs=1e-12)
    assert tl.pulse(0.3, 0.2, 0.4) == pytest.approx(1.0)
    assert tl.pulse(0.9, 0.2, 0.4) == pytest.approx(0.0, abs=1e-12)


def test_fit_timeline_keyframes() -> None:
    start, fitted, end = tl.fit_frame(0.0), tl.fit_frame(0.55), tl.fit_frame(1.0)
    assert start.window == tl.FIT_BIG and start.toast_alpha == 0.0
    assert fitted.window == tl.FIT_FITTED and fitted.toast_alpha > 0.0
    assert tl.fit_frame(0.62).toast_alpha == pytest.approx(1.0)
    assert tl.fit_frame(0.62).toast_dy == pytest.approx(0.0)
    assert end.window == tl.FIT_BIG and end.toast_alpha == 0.0  # 循环接缝一致
    assert fitted.window.w < start.window.w and fitted.window.h < start.window.h
    assert tl.fit_frame(0.15).key_press > 0.0 and tl.fit_frame(0.0).key_press == 0.0


def test_arrange_timeline_messy_to_grid_and_back() -> None:
    assert tl.arrange_frame(0.0).windows == tl.ARRANGE_MESSY
    settled = tl.arrange_frame(0.80)
    assert settled.windows == tl.ARRANGE_GRID and settled.guide_alpha > 0.9
    assert tl.arrange_frame(1.0).windows == tl.ARRANGE_MESSY
    assert tl.arrange_frame(1.0).guide_alpha == 0.0
    # 错峰：同一时刻前面的窗口比后面的更接近目标
    mid = tl.arrange_frame(0.30).windows
    assert mid[0] != tl.ARRANGE_MESSY[0]
    # 田字格互不重叠
    for i, a in enumerate(tl.ARRANGE_GRID):
        for b in tl.ARRANGE_GRID[i + 1 :]:
            assert a.x + a.w <= b.x or b.x + b.w <= a.x or a.y + a.h <= b.y or b.y + b.h <= a.y


def test_stack_timeline_cycles_and_closes_loop() -> None:
    first, last = tl.stack_frame(0.0), tl.stack_frame(1.0)
    assert _flatten(first) == pytest.approx(_flatten(last), abs=1e-9)
    for t in (0.0, 0.1, 0.3, 0.37, 0.6, 0.99, 1.0):
        frame = tl.stack_frame(t)
        assert sorted(c.index for c in frame.cards) == [0, 1, 2, 3]
        assert all(0.0 <= c.slot <= tl.STACK_CARD_COUNT - 1 for c in frame.cards)
        assert all(0.0 <= c.alpha <= 1.0 for c in frame.cards)
        assert frame.cards[-1].slot == min(c.slot for c in frame.cards)  # 最前面最后画
    assert tl.stack_frame(0.0).active == 0
    assert tl.stack_frame(0.30).active == 1  # 第二步停稳后，第二个窗口在最前
    assert {tl.stack_frame(i / 40).active for i in range(40)} == {0, 1, 2, 3}


def test_edge_timeline_sequence() -> None:
    idle = tl.edge_frame(0.0)
    assert idle.window == tl.EDGE_WIN_SMALL and idle.menu_alpha == 0.0
    assert 0.0 < tl.edge_frame(0.30).shine < 1.0 and tl.edge_frame(0.10).shine == 0.0
    opened = tl.edge_frame(0.50)
    assert opened.menu > 0.9 and opened.menu_alpha == pytest.approx(1.0)
    assert tl.edge_frame(0.62).hot_item == tl.EDGE_UNDO_ITEM and tl.edge_frame(0.10).hot_item == -1
    assert tl.edge_frame(0.85).window == tl.EDGE_WIN_BIG  # 撤销后找回原来的大小
    assert tl.edge_frame(0.85).badge > 0.5
    end = tl.edge_frame(1.0)
    assert end.window == tl.EDGE_WIN_SMALL and end.menu_alpha == 0.0
    assert end.cursor_alpha == 0.0 == idle.cursor_alpha and end.badge == 0.0


def test_static_keyframes_show_the_point_of_each_card() -> None:
    assert tl.fit_frame(tl.STATIC_T["fit"]).toast_alpha > 0.9
    assert tl.arrange_frame(tl.STATIC_T["arrange"]).windows == tl.ARRANGE_GRID
    assert tl.edge_frame(tl.STATIC_T["edge"]).menu_alpha > 0.9


# --------------------------------------------------------------------------- 窗口交互


def test_cards_have_plain_chinese_content() -> None:
    assert ct.CARD_COUNT == 4
    for card in ct.CARDS:
        assert card.kind in tl.FRAME_FUNCS
        assert card.title and card.description and card.demo_name and card.demo_description
        assert all(name in DEFAULT_HOTKEYS for name, _ in card.keys)


def test_paging_by_buttons_and_last_page_starts(qapp: QApplication, reduced: None) -> None:
    win = _window()
    done: list[bool] = []
    win.completed.connect(lambda: done.append(True))
    win.show()
    assert win.page == 0 and not win._back_btn.isEnabled()
    for i, card in enumerate(ct.CARDS):
        assert win.page == i
        assert win._title.text() == card.title and win._desc.text() == card.description
        assert win._next_btn.text() == (ct.BTN_START if i == 3 else ct.BTN_NEXT)
        assert win.canvas.kind == card.kind
        if i < 3:
            win._next_btn.click()
    assert done == []
    win._next_btn.click()  # “开始使用”
    assert done == [True] and not win.isVisible()


def test_keyboard_and_dots_navigation(qapp: QApplication, reduced: None) -> None:
    win = _window()
    _show_active(win)
    QTest.keyClick(win, Qt.Key.Key_Right)
    assert win.page == 1
    QTest.keyClick(win, Qt.Key.Key_Right)
    QTest.keyClick(win, Qt.Key.Key_Left)
    assert win.page == 1
    win._dots.dots[3].click()
    assert win.page == 3 and win._dots.dots[3].isChecked()
    assert [d.isChecked() for d in win._dots.dots] == [False, False, False, True]
    win._back_btn.click()
    assert win.page == 2
    QTest.keyClick(win, Qt.Key.Key_Left, delay=0)
    QTest.keyClick(win, Qt.Key.Key_Left)
    QTest.keyClick(win, Qt.Key.Key_Left)  # 第一页再往左：不越界
    assert win.page == 0
    win.shutdown()


@pytest.mark.parametrize("how", ["esc", "skip_button", "close_button"])
def test_skip_paths_emit_completed_once(qapp: QApplication, reduced: None, how: str) -> None:
    win = _window()
    done: list[bool] = []
    win.completed.connect(lambda: done.append(True))
    _show_active(win)
    if how == "esc":
        QTest.keyClick(win, Qt.Key.Key_Escape)
    elif how == "skip_button":
        win._skip_btn.click()
    else:
        win.close()
    assert done == [True] and not win.isVisible()
    win.skip()  # 重复结束不会重复发信号
    assert done == [True]


def test_shutdown_is_silent(qapp: QApplication, rich: None) -> None:
    win = _window()
    done: list[bool] = []
    win.completed.connect(lambda: done.append(True))
    win.show()
    win.shutdown()
    assert done == [] and not win.canvas.running


def test_hotkeys_are_read_dynamically(qapp: QApplication, reduced: None) -> None:
    bound = dict(DEFAULT_HOTKEYS)
    win = OnboardingWindow(lambda: bound)
    win.show()
    assert win._key_rows[0].combo == bound["fit"]
    bound["fit"] = "Ctrl+Shift+9"
    win.refresh_hotkeys()
    assert win._key_rows[0].combo == "Ctrl+Shift+9"
    win.set_page(2)
    assert [r.combo for r in win._key_rows if r.isVisible()] == [
        bound["cycle_stack"],
        bound["cycle_stack_back"],
    ]
    bound["cycle_stack_back"] = ""  # 没绑定的键不显示空键帽
    win.refresh_hotkeys()
    assert [r.combo for r in win._key_rows if r.isVisible()] == [bound["cycle_stack"]]
    win.shutdown()


# --------------------------------------------------------------------------- 动画订阅生命周期


def test_reduced_motion_shows_static_keyframe_without_subscribing(
    qapp: QApplication, reduced: None
) -> None:
    win = _window()
    win.show()
    canvas = win.canvas
    assert canvas.static and not canvas.running
    assert canvas.progress == tl.STATIC_T[canvas.kind]
    assert not canvas.running
    for i in range(ct.CARD_COUNT):
        win.set_page(i)
        assert not canvas.running and canvas.progress == tl.STATIC_T[ct.CARDS[i].kind]
    win.shutdown()


def test_animated_false_never_subscribes(qapp: QApplication, rich: None) -> None:
    win = _window(animated=False)
    win.show()
    assert win.canvas.static and not win.canvas.running
    win.shutdown()


def test_animation_follows_visibility_pause_and_close(qapp: QApplication, rich: None) -> None:
    clock = motion.FrameClock.shared()
    win = _window()
    canvas = win.canvas
    assert not canvas.running  # 没显示就不订阅
    win.show()
    assert canvas.running and _new_subs() == 1
    clock._tick()
    assert 0.0 <= canvas.progress < 1.0

    win.set_page(1)  # 切页：仍然只有一个订阅，且从头开始
    assert _new_subs() == 1 and canvas.kind == "arrange"
    canvas.set_paused(True)
    assert not canvas.running and _new_subs() == 0
    canvas.set_paused(False)
    assert canvas.running

    win.hide()
    assert not canvas.running and _new_subs() == 0
    win.show()
    assert canvas.running
    win.finish()
    assert not canvas.running and _new_subs() == 0


def test_progress_wraps_around_one_cycle(qapp: QApplication, rich: None) -> None:
    canvas = DemoCanvas("stack")
    canvas.show()
    canvas._advance(tl.CYCLE_SECONDS * 1.25)
    assert canvas.progress == pytest.approx(0.25)
    canvas.stop()
    canvas.close()


def test_destroy_unsubscribes_and_late_tick_is_safe(qapp: QApplication, rich: None) -> None:
    clock = motion.FrameClock.shared()
    canvas = DemoCanvas("fit")
    canvas.show()
    callback = canvas._advance
    assert _new_subs() == 1
    shiboken6.delete(canvas)  # 模拟 C++ 对象先于 Python 对象销毁
    assert _new_subs() == 0  # 销毁信号已退订
    callback(0.016)  # 迟到的帧回调：吞掉 RuntimeError，不抛出
    clock._tick()


def test_mid_run_degrade_falls_back_to_static(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    state = {"rich": True}
    monkeypatch.setattr(motion, "rich_motion", lambda: state["rich"])
    canvas = DemoCanvas("edge")
    canvas.show()
    assert canvas.running
    state["rich"] = False
    motion.FrameClock.shared().degraded = True
    try:
        motion.FrameClock.shared()._tick()
        assert not canvas.running
    finally:
        motion.FrameClock.shared().degraded = False
        canvas.stop()


# --------------------------------------------------------------------------- 无障碍与渲染


def test_accessibility_names_and_descriptions(qapp: QApplication, reduced: None) -> None:
    win = _window()
    win.show()
    for i, card in enumerate(ct.CARDS):
        win.set_page(i)
        assert win._title.text() == card.title  # QLabel 的无障碍名称就是文字
        assert win.canvas.accessibleName() == card.demo_name
        desc = win.canvas.accessibleDescription()
        assert desc == card.demo_description and len(desc) >= 20
    assert win._next_btn.text() and win._back_btn.text() and win._skip_btn.text() == ct.BTN_SKIP
    assert [d.accessibleName() for d in win._dots.dots] == [
        ct.dot_name(i) for i in range(ct.CARD_COUNT)
    ]
    assert all(d.focusPolicy() == Qt.FocusPolicy.TabFocus for d in win._dots.dots)
    win.set_page(0)
    assert win._key_rows[0].accessibleName().endswith(DEFAULT_HOTKEYS["fit"])
    win.shutdown()


def test_page_change_raises_accessibility_events(
    qapp: QApplication, reduced: None, monkeypatch: pytest.MonkeyPatch
) -> None:
    events: list[tuple[object, object]] = []
    monkeypatch.setattr(
        QAccessible, "updateAccessibility", lambda ev: events.append((ev.object(), ev.type()))
    )
    win = _window()
    win.show()
    events.clear()
    win.go_next()
    kinds = {kind for _obj, kind in events}
    assert QAccessible.Event.NameChanged in kinds
    assert QAccessible.Event.DescriptionChanged in kinds
    assert QAccessible.Event.StateChanged in kinds  # 圆点选中态变化
    win.shutdown()


@pytest.mark.parametrize("dark", [False, True])
def test_gallery_cards_render_offscreen_in_both_themes(qapp: QApplication, dark: bool) -> None:
    manager = theme_manager()
    manager.set_override(dark=dark)
    try:
        screens = gallery_screens()
        assert sorted(screens) == [f"onboarding-card-{i}" for i in range(1, 5)]
        for build in screens.values():
            widget = build()
            widget.show()
            image = widget.grab()
            assert not image.isNull() and image.width() > 0
            assert not widget.canvas.running  # type: ignore[attr-defined]
            widget.close()
    finally:
        manager.set_override(dark=None)


@pytest.mark.parametrize("kind", sorted(tl.FRAME_FUNCS))
def test_every_demo_paints_at_many_progress_values(
    qapp: QApplication, rich: None, kind: str
) -> None:
    canvas = DemoCanvas(kind, animated=True)
    canvas.resize(520, 240)
    canvas.show()
    for i in range(0, 21):
        canvas._t = i / 20
        assert not canvas.grab().isNull()
    canvas.stop()
    canvas.close()


def test_system_animation_switched_off_mid_run_unsubscribes(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """运行中系统关了动画（并非掉帧）：下一帧就退订，不再空转重绘。"""
    state = {"rich": True}
    monkeypatch.setattr(motion, "rich_motion", lambda: state["rich"])
    canvas = DemoCanvas("fit")
    canvas.show()
    assert canvas.running
    state["rich"] = False
    motion.FrameClock.shared()._tick()
    assert not canvas.running and canvas.static
    canvas.close()


def test_window_fits_small_screens(qapp: QApplication, reduced: None) -> None:
    win = _window()
    screen = QApplication.primaryScreen()
    assert screen is not None
    avail = screen.availableGeometry()
    assert win.minimumWidth() <= 560 and win.minimumHeight() <= 540
    assert win.height() <= max(win.minimumHeight(), avail.height())
    win.shutdown()


def test_clicking_current_dot_keeps_it_selected(qapp: QApplication, reduced: None) -> None:
    win = _window()
    win.show()
    win.set_page(1)
    win._dots.dots[1].click()
    assert win.page == 1
    assert [d.isChecked() for d in win._dots.dots] == [False, True, False, False]
    win.shutdown()


def test_right_key_on_last_page_stays(qapp: QApplication, reduced: None) -> None:
    win = _window()
    done: list[bool] = []
    win.completed.connect(lambda: done.append(True))
    _show_active(win)
    win.set_page(3)
    QTest.keyClick(win, Qt.Key.Key_Right)
    assert win.page == 3 and win.isVisible() and done == []
    win._next_btn.click()  # 只有“开始使用”才结束
    assert done == [True]
