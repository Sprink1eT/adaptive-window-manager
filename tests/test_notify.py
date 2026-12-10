"""统一通知核心（队列、定位、水滴时间轴、托盘迁移）的单元测试。"""

from __future__ import annotations

import inspect

import pytest
from PySide6.QtWidgets import QApplication

from wm import tray
from wm.types import Rect
from wm.ui import notify
from wm.ui.edge_capsule_logic import DockState
from wm.ui.notify import Kind, NotifyAction, NotifyManager, Size, droplet_neck_width, layout_bubble

SCREEN = Rect(0, 0, 1920, 1080)
SIZE = Size(320, 80)


def test_kind_members() -> None:
    assert {k.name for k in Kind} == {"SUCCESS", "INFO", "WARNING", "ERROR"}


def test_queue_caps_visible_and_counts_overflow() -> None:
    mgr = NotifyManager()
    for i in range(5):
        mgr.push(Kind.INFO, f"t{i}")
    snap = mgr.snapshot()
    assert [n.title for n in snap.visible] == ["t0", "t1", "t2"]
    assert snap.overflow == 2
    assert snap.overflow_text == "还有 2 条"


def test_no_overflow_text_when_within_limit() -> None:
    mgr = NotifyManager()
    mgr.push(Kind.INFO, "a")
    assert mgr.snapshot().overflow_text == ""


def test_dismiss_promotes_hidden_items() -> None:
    mgr = NotifyManager()
    ids = [mgr.push(Kind.INFO, f"t{i}") for i in range(4)]
    assert mgr.dismiss(ids[0])
    assert not mgr.dismiss(ids[0])
    snap = mgr.snapshot()
    assert [n.title for n in snap.visible] == ["t1", "t2", "t3"]
    assert snap.overflow == 0


def test_tick_expires_and_hover_pauses() -> None:
    mgr = NotifyManager()
    a = mgr.push(Kind.INFO, "a", duration_ms=1000)
    mgr.push(Kind.INFO, "b", duration_ms=1000)
    mgr.set_hovered(a, True)
    mgr.tick(1500)
    assert [n.title for n in mgr.snapshot().visible] == ["a"]
    mgr.set_hovered(a, False)
    mgr.tick(1000)
    assert mgr.snapshot().visible == ()


def test_error_lasts_longer_and_single_action_kept() -> None:
    mgr = NotifyManager()
    acts = [NotifyAction("撤销", lambda: None), NotifyAction("多余", lambda: None)]
    mgr.push(Kind.ERROR, "e", actions=acts)
    item = mgr.snapshot().visible[0]
    assert item.duration_ms > notify.DEFAULT_DURATION_MS
    assert item.action is not None and item.action.label == "撤销"
    assert len(item.actions) == 1


def test_sink_receives_snapshots_and_late_sink_gets_existing() -> None:
    mgr = NotifyManager()
    mgr.push(Kind.SUCCESS, "early")
    seen: list[notify.NotifySnapshot] = []
    mgr.set_sink(seen.append)
    assert [n.title for n in seen[-1].visible] == ["early"]
    mgr.push(Kind.INFO, "later")
    assert len(seen[-1].visible) == 2


def test_show_pushes_to_global_manager() -> None:
    seen: list[notify.NotifySnapshot] = []
    notify.set_sink(seen.append)
    try:
        notify.show(Kind.WARNING, "标题", "正文", NotifyAction("去改快捷键", lambda: None))
        last = seen[-1].visible[-1]
        assert (last.kind, last.title, last.body) == (Kind.WARNING, "标题", "正文")
        assert last.action is not None
    finally:
        notify.set_sink(None)
        notify.manager().tick(10**6)


@pytest.mark.parametrize("edge", ["left", "right"])
@pytest.mark.parametrize("y_ratio", [0.0, 0.05, 0.5, 0.95, 1.0])
@pytest.mark.parametrize("index", [0, 1, 2, 7])
def test_layout_bubble_with_dock_stays_on_screen(edge: str, y_ratio: float, index: int) -> None:
    dock = DockState(edge=edge, y_ratio=y_ratio)  # type: ignore[arg-type]
    r = layout_bubble(dock, SCREEN, SIZE, index)
    assert r.x >= 0 and r.y >= 0
    assert r.x + r.width <= SCREEN.width and r.y + r.height <= SCREEN.height
    if edge == "left":
        assert r.x < SCREEN.width // 2
    else:
        assert r.x > SCREEN.width // 2


def test_layout_bubble_without_dock_is_bottom_right_stack() -> None:
    r0 = layout_bubble(None, SCREEN, SIZE, 0)
    r1 = layout_bubble(None, SCREEN, SIZE, 1)
    assert r0.x + r0.width <= SCREEN.width and r0.y + r0.height <= SCREEN.height
    assert r1.y + r1.height <= r0.y  # 向上堆叠、不重叠
    assert r1.x == r0.x


def test_layout_bubble_offset_screen_and_tiny_screen() -> None:
    screen = Rect(-1920, 200, 1920, 1000)
    r = layout_bubble(DockState("left", 0.99), screen, SIZE, 2)
    assert screen.x <= r.x and r.x + r.width <= screen.x + screen.width
    assert screen.y <= r.y and r.y + r.height <= screen.y + screen.height
    tiny = layout_bubble(None, Rect(0, 0, 100, 50), SIZE, 3)
    assert (tiny.x, tiny.y) == (0, 0)  # 屏幕比气泡小：贴左上，不抛异常


def test_droplet_neck_monotonic_and_breaks() -> None:
    ts = [i / 100 for i in range(101)]
    widths = [droplet_neck_width(t, 30.0, base=10.0) for t in ts]
    assert widths[0] == pytest.approx(10.0)
    assert all(a >= b for a, b in zip(widths, widths[1:], strict=False))
    assert widths[-1] == 0.0
    assert all(0.0 <= w <= 10.0 for w in widths)


def test_droplet_farther_breaks_earlier_and_clamps() -> None:
    assert droplet_neck_width(0.3, 200.0, base=8.0) < droplet_neck_width(0.3, 0.0, base=8.0)
    assert droplet_neck_width(5.0, 0.0, base=8.0) == 0.0
    assert droplet_neck_width(-1.0, 10.0, base=8.0) == pytest.approx(8.0)
    assert droplet_neck_width(0.0, 10.0, base=0.0) == 0.0


def test_tray_no_longer_uses_system_balloon() -> None:
    assert "showMessage" not in inspect.getsource(tray)


def test_queued_items_do_not_count_down_until_visible() -> None:
    mgr = NotifyManager()
    for i in range(4):
        mgr.push(Kind.INFO, f"t{i}", duration_ms=1000)
    mgr.tick(900)
    mgr.tick(200)  # 前 3 条到期；第 4 条此前不应被扣时
    snap = mgr.snapshot()
    assert [n.title for n in snap.visible] == ["t3"]
    assert snap.visible[0].remaining_ms == 1000


@pytest.mark.parametrize("edge", ["left", "right"])
@pytest.mark.parametrize("y_ratio", [0.0, 0.5, 0.9, 0.95, 1.0])
def test_dock_stack_never_overlaps(edge: str, y_ratio: float) -> None:
    dock = DockState(edge=edge, y_ratio=y_ratio)  # type: ignore[arg-type]
    rects = [layout_bubble(dock, SCREEN, SIZE, i) for i in range(3)]
    for r in rects:
        assert r.y >= 0 and r.y + r.height <= SCREEN.height
    for a, b in zip(rects, rects[1:], strict=False):
        assert b.y >= a.y + a.height


@pytest.fixture
def qapp() -> QApplication:
    existing = QApplication.instance()
    return existing if isinstance(existing, QApplication) else QApplication([])


def test_fallback_toast_closes_and_dismisses(qapp: QApplication) -> None:
    notify.set_sink(None)
    notify.manager().tick(10**6)
    notify.show(Kind.INFO, "托盘", "提示")
    toast = notify._fallback_toast
    assert toast is not None and toast.mode == "result"
    assert notify.manager().snapshot().visible
    toast.keep_requested.emit(False)  # 用户点“保留”：通知应出队
    assert notify.manager().snapshot().visible == ()
    assert toast.mode == "hidden"


def test_stack_at_bottom_anchor_does_not_overlap_exact_case() -> None:
    # 1920x1080 工作区、320x80 卡片、y_ratio=0.95：整叠夹锚点后 0/1/2 号互不重叠
    dock = DockState("right", 0.95)
    rects = [layout_bubble(dock, SCREEN, SIZE, i) for i in range(3)]
    for a, b in zip(rects, rects[1:], strict=False):
        assert b.y >= a.y + a.height
    assert rects[2].y + rects[2].height <= SCREEN.height


def _reset_fallback() -> None:
    notify.set_sink(None)
    notify.manager().tick(10**6)
    notify.manager().tick(10**6)
    notify.manager().tick(10**6)


def test_fallback_shows_queued_items_one_by_one(qapp: QApplication) -> None:
    _reset_fallback()
    for name in "ABC":
        notify.show(Kind.INFO, name)
    mgr = notify.manager()
    assert [n.title for n in mgr.snapshot().visible] == ["A"]
    mgr.tick(3900)  # A 显示将满时长，B、C 不应被扣时
    assert [n.title for n in mgr.snapshot().visible] == ["A"]
    mgr.tick(200)
    snap = mgr.snapshot()
    assert [n.title for n in snap.visible] == ["B"]
    assert snap.visible[0].remaining_ms == notify.DEFAULT_DURATION_MS
    mgr.tick(notify.DEFAULT_DURATION_MS)
    assert [n.title for n in mgr.snapshot().visible] == ["C"]
    _reset_fallback()


def test_fallback_hover_pauses_countdown(qapp: QApplication) -> None:
    from PySide6.QtCore import QEvent

    _reset_fallback()
    notify.show(Kind.INFO, "悬停")
    toast = notify._fallback_toast
    assert toast is not None
    mgr = notify.manager()
    QApplication.sendEvent(toast, QEvent(QEvent.Type.Enter))
    mgr.tick(10 * notify.DEFAULT_DURATION_MS)
    assert [n.title for n in mgr.snapshot().visible] == ["悬停"]
    QApplication.sendEvent(toast, QEvent(QEvent.Type.Leave))
    mgr.tick(notify.DEFAULT_DURATION_MS)
    assert mgr.snapshot().visible == ()
    _reset_fallback()


def test_fallback_hover_survives_new_arrival_and_card_timer(qapp: QApplication) -> None:
    from PySide6.QtCore import QEvent

    _reset_fallback()
    notify.show(Kind.INFO, "A")
    toast = notify._fallback_toast
    assert toast is not None
    mgr = notify.manager()
    QApplication.sendEvent(toast, QEvent(QEvent.Type.Enter))
    notify.show(Kind.INFO, "B")  # 首条不变，不应重置卡片的悬停状态
    toast.keep_requested.emit(True)  # 卡片自己的计时器到点也不能让 A 消失
    mgr.tick(10 * notify.DEFAULT_DURATION_MS)
    assert [n.title for n in mgr.snapshot().visible] == ["A"]
    assert toast.mode == "result"
    QApplication.sendEvent(toast, QEvent(QEvent.Type.Leave))
    mgr.tick(notify.DEFAULT_DURATION_MS)
    assert [n.title for n in mgr.snapshot().visible] == ["B"]
    _reset_fallback()
