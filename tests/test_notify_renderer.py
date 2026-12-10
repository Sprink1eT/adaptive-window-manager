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
from wm.ui.notify_layout import bubble_area, card_rects, uniform_height
from wm.ui.notify_renderer import NotifyRenderer


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    return existing if isinstance(existing, QApplication) else QApplication([])


SCREEN = Rect(0, 0, 1920, 1080)
WORK = Rect(0, 0, 1920, 1040)  # 底部任务栏 40 px


# -- 纯逻辑 ---------------------------------------------------------------------


def test_stack_rects_stay_inside_work_area_and_stack_upwards() -> None:
    rects = card_rects(3, CARD_WIDTH, 90, bubble_area(SCREEN, WORK, None), None)
    assert all(r.y + r.height <= WORK.height for r in rects)
    assert all(r.x + r.width <= WORK.width for r in rects)
    assert rects[0].y > rects[1].y > rects[2].y
    assert rects[0].y - rects[1].y >= 90  # 不重叠


def test_dock_bubbles_follow_edge_and_avoid_taskbar() -> None:
    for edge in ("left", "right"):
        area = bubble_area(SCREEN, WORK, DockState(edge, 0.95))  # 贴底的条体
        rects = card_rects(3, CARD_WIDTH, 90, area, DockState(edge, 0.95))
        assert all(r.y + r.height <= WORK.height for r in rects)
        assert all(r.y >= 0 for r in rects)
        if edge == "left":
            assert all(r.x < SCREEN.width // 2 for r in rects)
        else:
            assert all(r.x + r.width > SCREEN.width // 2 for r in rects)


def test_cards_never_leave_a_tiny_screen() -> None:
    tiny = Rect(0, 0, 200, 150)
    for r in card_rects(3, CARD_WIDTH, 90, tiny, None):
        assert r.x >= 0 and r.x + r.width <= 200
        assert r.y >= 0 and r.y + r.height <= 150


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


def test_action_button_keyboard_trigger(renderer: NotifyRenderer) -> None:
    hits: list[int] = []
    notify.show(Kind.INFO, "t", "", NotifyAction("去设置", lambda: hits.append(1)))
    card = renderer.card(1)
    assert card is not None and card.action_button is not None
    QTest.keyClick(card.action_button, Qt.Key.Key_Space)
    assert hits == [1]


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
