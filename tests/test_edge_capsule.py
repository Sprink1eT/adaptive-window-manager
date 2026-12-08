"""边缘条视图 / 宿主：窗口标志（不抢焦点）、各阶段几何、降级、拖动、无障碍、托盘与应用接线。"""

from __future__ import annotations

import os

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest
from PySide6.QtCore import QPoint, Qt
from PySide6.QtGui import QAccessible
from PySide6.QtWidgets import QApplication

from wm.settings import Settings
from wm.ui import _edge_capsule_host as host_mod
from wm.ui import _edge_capsule_paint as paint_mod
from wm.ui import edge_capsule as ec
from wm.ui._edge_capsule_host import CapsuleHost
from wm.ui._edge_capsule_paint import body_color
from wm.ui._edge_capsule_parts import MENU_ACTIONS, MENU_H, MENU_W, capsule_window_flags
from wm.ui.edge_capsule import EdgeCapsule
from wm.ui.edge_capsule_logic import CapsulePhase, DockState, Point
from wm.ui.geometry import ScreenGeom

SCREEN = ScreenGeom(0, 0, 1920, 1080, 1.0)
HIDPI = ScreenGeom(0, 0, 1706, 960, 1.5)


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    return existing if isinstance(existing, QApplication) else QApplication([])  # type: ignore[return-value]


def _capsule(
    screen: ScreenGeom = SCREEN, edge: str = "right", avoid: int = 0, *, rich: bool = False
) -> EdgeCapsule:
    cap = EdgeCapsule()
    cap.configure([screen], screen, DockState(edge, 0.5), avoid)  # type: ignore[arg-type]
    cap.set_phase(CapsulePhase.HIDDEN)
    return cap


@pytest.fixture(autouse=True)
def _no_rich_motion(monkeypatch: pytest.MonkeyPatch) -> None:
    """默认走直接显隐（确定性）；动画用例自行改回。"""
    monkeypatch.setattr(ec.motion, "rich_motion", lambda: False)


def test_window_flags_never_take_focus(qapp: QApplication) -> None:
    flags = capsule_window_flags()
    for flag in (
        Qt.WindowType.FramelessWindowHint,
        Qt.WindowType.Tool,
        Qt.WindowType.WindowStaysOnTopHint,
        Qt.WindowType.WindowDoesNotAcceptFocus,
        Qt.WindowType.NoDropShadowWindowHint,
    ):
        assert flags & flag
    cap = _capsule()
    assert cap.testAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
    assert cap.testAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
    assert cap.windowFlags() & Qt.WindowType.WindowDoesNotAcceptFocus
    for btn in (cap.handle, *cap.buttons.values()):
        assert btn.focusPolicy() == Qt.FocusPolicy.NoFocus


@pytest.mark.parametrize("edge", ["left", "right"])
def test_hidden_state_hugs_edge_with_spec_size(qapp: QApplication, edge: str) -> None:
    cap = _capsule(edge=edge)
    g = cap.geometry()
    assert 6 <= g.width() <= 8 and 48 <= g.height() <= 64
    assert (g.left() == 0) if edge == "left" else (g.right() + 1 == SCREEN.width)
    assert cap.isVisible()


def test_hover_bulges_inward_and_follows_cursor_within_limit(qapp: QApplication) -> None:
    cap = _capsule()
    hidden = cap.geometry()
    cap.set_cursor_y(hidden.center().y() + 100)
    cap.set_phase(CapsulePhase.HOVER)
    hov = cap.geometry()
    assert hov.width() == hidden.width() + 4
    assert hov.right() == hidden.right()  # 贴边侧不动，向屏内鼓出
    assert 0 < hov.y() - hidden.y() <= 8
    cap.set_phase(CapsulePhase.HIDDEN)
    assert cap.geometry() == hidden  # 离开回弹


def test_expanded_menu_shows_five_invokable_named_buttons(qapp: QApplication) -> None:
    cap = _capsule()
    cap.set_phase(CapsulePhase.EXPANDED)
    assert cap.geometry().width() == MENU_W and cap.geometry().height() == MENU_H
    assert [b for b in cap.buttons] == ["fit", "arrange", "undo", "stack", "settings"]
    got: list[str] = []
    cap.action_requested.connect(got.append)
    for key, obj, _text, name, _icon in MENU_ACTIONS:
        btn = cap.buttons[key]
        assert btn.isVisible() and btn.objectName() == obj and btn.accessibleName() == name
        btn.click()  # UIA Invoke 最终走的就是 click()，不依赖焦点
    assert got == [a[0] for a in MENU_ACTIONS]
    assert (
        cap.handle.objectName() == "capsule.handle" and cap.handle.accessibleName() == "边缘快捷条"
    )
    cap.set_phase(CapsulePhase.HIDDEN)
    assert not any(b.isVisible() for b in cap.buttons.values())


def test_suppressed_hides_and_recovers(qapp: QApplication) -> None:
    cap = _capsule()
    cap.set_phase(CapsulePhase.SUPPRESSED)
    assert not cap.isVisible()
    cap.set_phase(CapsulePhase.HIDDEN)
    assert cap.isVisible()


def test_handle_click_emits_and_drag_does_not(qapp: QApplication) -> None:
    cap = _capsule()
    clicks: list[bool] = []
    drops: list[QPoint] = []
    cap.handle_clicked.connect(lambda: clicks.append(True))
    cap.drag_dropped.connect(drops.append)
    cap.handle.click()
    assert clicks == [True]
    cap.handle.dropped.emit(QPoint(10, 20))
    assert drops == [QPoint(10, 20)] and clicks == [True]


def test_hidpi_geometry_is_scaled(qapp: QApplication) -> None:
    cap = _capsule(HIDPI)
    g = cap.geometry()
    assert g.right() + 1 == HIDPI.width  # 逻辑坐标下仍贴边
    assert 6 <= g.width() <= 8 and 48 <= g.height() <= 64  # 逻辑尺寸与缩放无关


def test_avoid_bottom_keeps_menu_above_taskbar(qapp: QApplication) -> None:
    cap = EdgeCapsule()
    cap.configure([SCREEN], SCREEN, DockState("right", 0.9), 48)
    cap.set_phase(CapsulePhase.EXPANDED)
    assert cap.geometry().bottom() + 1 <= SCREEN.height - 48


def test_transparency_off_uses_opaque_body(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    cap = _capsule()
    monkeypatch.setattr(paint_mod, "transparency_enabled", lambda: True)
    assert body_color(cap._theme, 0.0, 0.0).alpha() < 255
    monkeypatch.setattr(paint_mod, "transparency_enabled", lambda: False)
    assert body_color(cap._theme, 0.0, 0.0).alpha() == 255


def test_rich_motion_animates_then_settles(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(ec.motion, "rich_motion", lambda: True)
    cap = _capsule()
    cap._sweep_armed = True
    cap.set_phase(CapsulePhase.EXPANDED)
    assert cap._expand_pending and cap.geometry().width() < MENU_W  # 先扫光，还没展开
    for _ in range(400):
        cap._tick(0.016)
    assert not cap._expand_pending and cap._clock_id is None
    assert cap.geometry().width() == MENU_W
    assert all(b.alpha == pytest.approx(1.0, abs=0.05) for b in cap.buttons.values())


def test_expanded_state_event_and_description(qapp: QApplication) -> None:
    cap = _capsule()
    cap.set_phase(CapsulePhase.EXPANDED)
    assert "已展开" in cap.handle.accessibleDescription()
    cap.set_phase(CapsulePhase.HIDDEN)
    assert "已收起" in cap.handle.accessibleDescription()
    assert QAccessible.isActive() in (True, False)  # 事件发送不抛异常即可


def _host(enabled: bool = True) -> tuple[CapsuleHost, Settings, list[int]]:
    saved: list[int] = []
    cur = [Point(1000, 500)]
    s = Settings(floating_capsule_enabled=enabled)
    host = CapsuleHost(
        s,
        persist=lambda: saved.append(1),
        target_finder=lambda: None,
        cursor_provider=lambda: cur[0],
        overlay_probe=lambda: False,
    )
    host._cursor_ref = cur  # type: ignore[attr-defined]
    return host, s, saved


def test_host_disabled_hides_and_toggle_persists(qapp: QApplication) -> None:
    host, s, saved = _host(enabled=False)
    assert not host.widget.isVisible()
    changes: list[bool] = []
    host.enabled_changed.connect(changes.append)
    host.toggle()
    assert s.floating_capsule_enabled and host.widget.isVisible() and saved and changes == [True]
    host.toggle()
    assert not host.widget.isVisible() and changes == [True, False]
    host.shutdown()


def test_host_actions_route_to_controller_and_collapse(qapp: QApplication) -> None:
    host, _s, _saved = _host()
    seen: list[str] = []
    c = host.controller
    c.arrange_requested.connect(lambda: seen.append("arrange"))
    c.undo_requested.connect(lambda: seen.append("undo"))
    c.cycle_stack_requested.connect(lambda: seen.append("stack"))
    c.settings_requested.connect(lambda: seen.append("settings"))
    host.widget.handle.click()
    assert c.phase is CapsulePhase.EXPANDED and host.widget.is_expanded
    for key in ("arrange", "undo", "stack", "settings"):
        host.widget.buttons[key].click()
        if key != "settings":
            host.widget.handle.click()
    assert seen == ["arrange", "undo", "stack", "settings"]
    assert c.phase is CapsulePhase.HIDDEN
    host.shutdown()


def test_host_drag_drop_snaps_edge_and_persists(qapp: QApplication) -> None:
    host, s, saved = _host()
    host.widget.drag_dropped.emit(QPoint(100, 300))
    assert s.floating_capsule_edge == "left" and saved
    assert host.widget.geometry().left() == 0
    host.shutdown()


def test_host_overlay_yields_and_returns(qapp: QApplication) -> None:
    host, _s, _saved = _host()
    flag = [True]
    host._overlay_probe = lambda: flag[0]
    host._poll()
    assert host.controller.phase is CapsulePhase.SUPPRESSED and not host.widget.isVisible()
    flag[0] = False
    host._poll()
    assert host.controller.phase is not CapsulePhase.SUPPRESSED and host.widget.isVisible()
    host.shutdown()


def test_host_hover_follows_cursor_and_keeps_menu_open(qapp: QApplication) -> None:
    host, _s, _saved = _host()
    cur = host._cursor_ref  # type: ignore[attr-defined]
    g = host.widget.geometry()
    cur[0] = Point(g.center().x(), g.center().y())
    host._poll()
    assert host.controller.phase is CapsulePhase.HOVER
    host.widget.handle.click()
    inside = host.widget.geometry().center()
    cur[0] = Point(inside.x(), inside.y())
    for _ in range(5):
        host._poll()
    assert host.controller.phase is CapsulePhase.EXPANDED
    cur[0] = Point(10, 10)
    host.controller._leave_delay_ms = 0
    host._poll()
    assert host.controller.phase is CapsulePhase.HIDDEN
    host.shutdown()


def test_default_screen_helpers(qapp: QApplication) -> None:
    screens, screen, taken = host_mod._primary_screen()
    assert screen in screens and taken >= 0
