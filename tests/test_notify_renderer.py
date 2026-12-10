"""通知渲染器：卡片栈位置、悬停暂停、按钮回调、托盘改走统一通知与系统气泡回退。"""

from __future__ import annotations

import os
from collections.abc import Iterator

import pytest
from PySide6.QtCore import Qt
from PySide6.QtGui import QGuiApplication
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from wm.types import Rect  # noqa: E402
from wm.ui import motion, notify
from wm.ui.edge_capsule_logic import DockState
from wm.ui.notify import Kind, NotifyAction, NotifyManager
from wm.ui.notify_card import CARD_WIDTH, NotifyCard, card_window_flags
from wm.ui.notify_layout import card_rects, uniform_height
from wm.ui.notify_renderer import NotifyRenderer


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    return existing if isinstance(existing, QApplication) else QApplication([])


SCREEN = Rect(0, 0, 1920, 1080)
WORK = Rect(0, 0, 1920, 1040)  # 底部任务栏 40 px


# -- 纯逻辑 ---------------------------------------------------------------------


def _inside(r: Rect, work: Rect) -> bool:
    return (
        r.x >= work.x
        and r.y >= work.y
        and r.x + r.width <= work.x + work.width
        and r.y + r.height <= work.y + work.height
    )


def _overlap(a: Rect, b: Rect) -> bool:
    return (
        a.x < b.x + b.width
        and b.x < a.x + a.width
        and a.y < b.y + b.height
        and b.y < a.y + a.height
    )


def test_stack_rects_stay_inside_work_area_and_stack_upwards() -> None:
    rects = card_rects(3, CARD_WIDTH, 90, SCREEN, WORK, None)
    assert all(_inside(r, WORK) for r in rects)
    assert rects[0].y > rects[1].y > rects[2].y
    assert rects[0].y - rects[1].y >= 90  # 不重叠


def test_dock_bubbles_follow_edge_and_avoid_taskbar() -> None:
    for edge in ("left", "right"):
        dock = DockState(edge, 0.95)  # 贴底的条体
        rects = card_rects(3, CARD_WIDTH, 90, SCREEN, WORK, dock)
        assert all(_inside(r, WORK) for r in rects)
        if edge == "left":
            assert all(r.x < SCREEN.width // 2 for r in rects)
        else:
            assert all(r.x + r.width > SCREEN.width // 2 for r in rects)


def test_top_taskbar_bubbles_stay_below_it() -> None:
    work = Rect(0, 40, 1920, 1040)  # 任务栏在顶部
    for ratio in (0.05, 0.1):
        rects = card_rects(3, CARD_WIDTH, 90, SCREEN, work, DockState("left", ratio))
        assert all(r.y >= 40 for r in rects)
        assert all(_inside(r, work) for r in rects)


def test_left_taskbar_bubbles_stay_right_of_it() -> None:
    work = Rect(60, 0, 1860, 1080)  # 任务栏在左侧
    rects = card_rects(2, CARD_WIDTH, 90, SCREEN, work, DockState("left", 0.5))
    assert all(r.x >= 60 for r in rects)
    stack = card_rects(2, CARD_WIDTH, 90, SCREEN, work, None)
    assert all(_inside(r, work) for r in stack)


def test_single_bubble_center_matches_capsule_center() -> None:
    # 工作区比屏幕短时，比例仍相对完整屏幕高度（未夹紧的情形下中心应对齐）
    work = Rect(0, 0, 1920, 1040)
    for ratio in (0.3, 0.5, 0.6):
        (r,) = card_rects(1, CARD_WIDTH, 90, SCREEN, work, DockState("right", ratio))
        assert abs((r.y + r.height / 2) - SCREEN.height * ratio) <= 1


def test_cards_never_leave_a_tiny_screen() -> None:
    tiny = Rect(0, 0, 200, 150)
    for r in card_rects(3, CARD_WIDTH, 90, tiny, tiny, None):
        assert _inside(r, tiny)


def test_uniform_height() -> None:
    assert uniform_height([60, 90, 70]) == 90
    assert uniform_height([]) == 0


def test_hover_pauses_countdown_in_queue() -> None:
    mgr = NotifyManager(sink=lambda _s: None)
    nid = mgr.push(Kind.INFO, "a", duration_ms=1000)
    mgr.set_hovered(nid, True)
    mgr.tick(900)
    mgr.tick(900)
    assert mgr.snapshot().visible[0].remaining_ms == 1000
    mgr.set_hovered(nid, False)
    mgr.tick(900)
    assert mgr.snapshot().visible[0].remaining_ms == 100


# -- Qt 渲染 --------------------------------------------------------------------


@pytest.fixture
def renderer(qapp: QApplication, monkeypatch: pytest.MonkeyPatch) -> Iterator[NotifyRenderer]:
    monkeypatch.setattr(motion, "rich_motion", lambda: False)  # 直接显隐，测试里不等动画
    mgr = NotifyManager()
    monkeypatch.setattr(notify, "_manager", mgr)
    r = NotifyRenderer(lambda: None, set_hovered=mgr.set_hovered, dismiss=mgr.dismiss)
    r.install()
    yield r
    r.uninstall()


def test_card_flags_and_no_activate(renderer: NotifyRenderer) -> None:
    notify.show(Kind.INFO, "标题", "正文")
    card = renderer.card(1)
    assert card is not None and card.isVisible()
    flags = card.windowFlags()
    assert flags & Qt.WindowType.WindowDoesNotAcceptFocus
    assert flags & Qt.WindowType.Tool
    assert card.testAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
    assert card_window_flags() & Qt.WindowType.WindowStaysOnTopHint
    assert card.accessibleName() == "标题 正文"


def test_card_inside_primary_work_area(renderer: NotifyRenderer) -> None:
    for i in range(3):
        notify.show(Kind.INFO, f"t{i}", "x")
    work = QGuiApplication.primaryScreen().availableGeometry()
    for i in (1, 2, 3):
        card = renderer.card(i)
        assert card is not None
        body = card.surface_rect().translated(card.x(), card.y())
        assert work.contains(body.toAlignedRect())


def test_max_three_cards_and_overflow_text(renderer: NotifyRenderer) -> None:
    for i in range(5):
        notify.show(Kind.INFO, f"t{i}")
    assert [renderer.card(i) is not None for i in (1, 2, 3, 4, 5)] == [True] * 3 + [False] * 2
    last = renderer.card(3)
    first = renderer.card(1)
    assert last is not None and first is not None
    assert last.more_text == "还有 2 条"
    assert first.more_text == ""


def test_hover_forwards_to_queue(renderer: NotifyRenderer) -> None:
    notify.show(Kind.INFO, "a")
    card = renderer.card(1)
    assert card is not None
    card.hover_changed.emit(1, True)
    assert notify.manager().snapshot().visible[0].hovered
    notify.manager().tick(10_000)
    assert notify.manager().snapshot().visible  # 悬停中不会过期
    card.hover_changed.emit(1, False)
    assert not notify.manager().snapshot().visible[0].hovered


def test_action_button_click_runs_callback_and_dismisses(renderer: NotifyRenderer) -> None:
    hits: list[int] = []
    notify.show(Kind.WARNING, "t", "b", NotifyAction("撤销", lambda: hits.append(1)))
    card = renderer.card(1)
    assert card is not None and card.action_button is not None
    assert card.action_button.text() == "撤销"
    card.action_button.click()
    assert hits == [1]
    assert renderer.card(1) is None
    assert not notify.manager().snapshot().visible


def test_action_button_runs_only_once(renderer: NotifyRenderer) -> None:
    hits: list[int] = []
    notify.show(Kind.INFO, "t", "", NotifyAction("撤销", lambda: hits.append(1)))
    card = renderer.card(1)
    assert card is not None and card.action_button is not None
    button = card.action_button
    button.click()
    button.click()
    card.action_invoked.emit(1)
    assert hits == [1]
    assert not button.isEnabled()


def test_action_button_does_not_take_focus(renderer: NotifyRenderer) -> None:
    """设计取舍：卡片不抢焦点，所以按钮 Tab 不可达；操作只能点击或由 UIA Invoke。"""
    notify.show(Kind.INFO, "t", "", NotifyAction("去设置", lambda: None))
    card = renderer.card(1)
    assert card is not None and card.action_button is not None
    assert card.action_button.focusPolicy() == Qt.FocusPolicy.NoFocus


def test_no_button_without_action(renderer: NotifyRenderer) -> None:
    notify.show(Kind.SUCCESS, "t")
    card = renderer.card(1)
    assert card is not None and card.action_button is None


def test_expired_card_disappears(renderer: NotifyRenderer) -> None:
    notify.show(Kind.ERROR, "t")
    card = renderer.card(1)
    assert card is not None
    notify.manager().tick(60_000)
    assert renderer.card(1) is None
    assert not card.isVisible()


def test_fade_only_no_position_change(qapp: QApplication, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(motion, "rich_motion", lambda: True)
    mgr = NotifyManager()
    note = mgr.push(Kind.INFO, "t")
    card = NotifyCard(mgr.snapshot().visible[0])
    card.move(100, 100)
    card.fade_in()
    card._on_fade(0.3)  # noqa: SLF001 - 模拟动画中途
    assert (card.x(), card.y()) == (100, 100)
    assert note == card.note_id
    card.hide()
    card.deleteLater()


# -- 托盘改走统一通知 -----------------------------------------------------------


class _FakeIcon:
    def __init__(self) -> None:
        self.messages: list[tuple[str, str]] = []

    def showMessage(self, title: str, msg: str, *_a: object) -> None:  # noqa: N802
        self.messages.append((title, msg))


def _tray_with_fake_icon() -> tuple[object, _FakeIcon]:
    from wm.tray import TrayController

    tray = TrayController.__new__(TrayController)  # 不创建真实系统托盘
    fake = _FakeIcon()
    tray._tray_icon = fake  # type: ignore[attr-defined]  # noqa: SLF001
    return tray, fake


def test_tray_routes_through_notify_when_sink_registered(renderer: NotifyRenderer) -> None:
    tray, fake = _tray_with_fake_icon()
    tray.show_message("应用", "已撤销")  # type: ignore[attr-defined]
    assert fake.messages == []
    card = renderer.card(1)
    assert card is not None
    assert card.title_text == "应用" and card.body_text == "已撤销"


def test_tray_falls_back_to_system_balloon_without_sink(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(notify, "_manager", NotifyManager())  # 干净队列：没有 sink
    tray, fake = _tray_with_fake_icon()
    tray.show_message("应用", "已撤销")  # type: ignore[attr-defined]
    assert fake.messages == [("应用", "已撤销")]


# -- 淡出占位 / 长文本 ------------------------------------------------------------


def _live_cards(renderer: NotifyRenderer) -> list[NotifyCard]:
    return [
        c for c in QApplication.topLevelWidgets() if isinstance(c, NotifyCard) and c.isVisible()
    ]


def _card_rect(card: NotifyCard) -> Rect:
    s = card.surface_rect().translated(card.x(), card.y())
    return Rect(round(s.x()), round(s.y()), round(s.width()), round(s.height()))


def test_fading_card_keeps_its_slot_until_finished(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch, enable_animations: None
) -> None:
    monkeypatch.setattr(motion, "rich_motion", lambda: True)
    mgr = NotifyManager()
    monkeypatch.setattr(notify, "_manager", mgr)
    r = NotifyRenderer(lambda: None, set_hovered=mgr.set_hovered, dismiss=mgr.dismiss)
    r.install()
    try:
        for i in range(4):
            notify.show(Kind.INFO, f"t{i}", "x")
        for i in (2, 3):
            mgr.set_hovered(i, True)  # 只让第 1 条到期
        mgr.tick(10_000)
        assert r.card(4) is None  # 旧卡还在淡出，新卡不能补位
        assert len(_live_cards(r)) <= 3
        deadline = 0
        while r.card(4) is None and deadline < 100:
            QTest.qWait(20)
            deadline += 1
            shown = _live_cards(r)
            assert len(shown) <= 3
            rects = [_card_rect(c) for c in shown]
            assert not any(_overlap(a, b) for i, a in enumerate(rects) for b in rects[i + 1 :])
        assert r.card(4) is not None
    finally:
        r.uninstall()


def test_long_text_is_elided_and_cards_do_not_overlap(
    renderer: NotifyRenderer, monkeypatch: pytest.MonkeyPatch
) -> None:
    work = Rect(100, 100, 420, 300)
    monkeypatch.setattr(renderer, "_screen_rects", lambda: (work, work))
    long_body = "很长的正文" * 80
    for _ in range(3):
        notify.show(Kind.WARNING, "很长的标题" * 20, long_body)
    cards = [renderer.card(i) for i in (1, 2, 3)]
    assert all(c is not None for c in cards)
    first = cards[0]
    assert first is not None and first.body_text.endswith("…")
    rects = [_card_rect(c) for c in cards if c is not None]
    assert all(_inside(r, work) for r in rects)
    assert not any(_overlap(a, b) for i, a in enumerate(rects) for b in rects[i + 1 :])
