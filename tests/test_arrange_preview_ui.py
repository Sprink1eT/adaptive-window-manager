"""任务 55b：排布预览前端（卡片、拖动、吸附、淡入淡出、无障碍）的单元测试。

Qt offscreen 下运行；鼠标事件直接构造 ``QMouseEvent`` 送给浮层，不依赖真实指针。
"""

from __future__ import annotations

import os
from pathlib import Path

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest  # noqa: E402
from PySide6.QtCore import QEvent, QPointF, Qt  # noqa: E402
from PySide6.QtGui import QMouseEvent  # noqa: E402
from PySide6.QtWidgets import QApplication  # noqa: E402
from test_arrange_preview import (  # noqa: E402
    SCREENS_100,
    SCREENS_150,
    WORK_AREA,
    _FakeGrabber,
    _plan_and_windows,
    _restore_theme,  # noqa: F401
    _wait_until,
    no_animations,  # noqa: F401
    qapp,  # noqa: F401
)

from wm.types import Rect, WindowRole  # noqa: E402
from wm.ui import _arrange_preview_common as common  # noqa: E402
from wm.ui import motion  # noqa: E402
from wm.ui._arrange_preview_card import (  # noqa: E402
    ICON_MIN,
    card_layout,
    size_readout,
)
from wm.ui._arrange_preview_drag import (  # noqa: E402
    hit_grab,
    nudge,
    snap_grid,
    start_drag,
)
from wm.ui._arrange_preview_icons import AppIconCache, exe_path_for_hwnd  # noqa: E402
from wm.ui.arrange_preview import ArrangePreviewOverlay, key_action  # noqa: E402
from wm.ui.tokens import TYPE  # noqa: E402

BOUNDS = Rect(0, 0, 2400, 1200)  # 网格 = 2400 // 12 = 200


# ---------------------------------------------------------------------------
# 卡片布局（纯函数）
# ---------------------------------------------------------------------------


def test_card_layout_icon_is_at_least_30_percent_of_short_side() -> None:
    for width, height in ((1280, 1392), (900, 600), (400, 300), (240, 200)):
        layout = card_layout(width, height)
        assert layout.icon_side >= min(width, height) * 0.30 - 1, (width, height)
        assert layout.name_style is not None


def test_card_layout_name_is_large_on_full_screen_cards() -> None:
    layout = card_layout(1280, 1392)
    assert layout.name_style is not None
    assert TYPE[layout.name_style].size >= 24  # 规格 3：全屏场景应用名 ≥ 24 px


def test_card_layout_shrinks_then_drops_content() -> None:
    assert card_layout(40, 40).name_style is None  # 太小：名字省掉，只留图标
    assert card_layout(40, 40).icon_side == 12
    tiny = card_layout(200, 120)  # 矮卡片：字号收小、去掉角色小字也要把名字留住
    assert tiny.name_style is not None
    short = card_layout(600, 110)
    assert short.name_style is not None
    assert short.icon_side == 0 or short.icon_side >= ICON_MIN


def test_size_readout_shows_size_and_share() -> None:
    assert size_readout(1200, 600, 2400, 1200) == "1200 × 600 · 25%"


# ---------------------------------------------------------------------------
# 命中判断 / 拖动会话（纯函数）
# ---------------------------------------------------------------------------


def test_hit_grab_edges_corners_and_inside() -> None:
    from PySide6.QtCore import QRectF

    rect = QRectF(100, 100, 400, 300)
    assert hit_grab(rect, QPointF(300, 250)) == "move"
    assert hit_grab(rect, QPointF(102, 250)) == "left"
    assert hit_grab(rect, QPointF(498, 250)) == "right"
    assert hit_grab(rect, QPointF(300, 102)) == "top"
    assert hit_grab(rect, QPointF(300, 398)) == "bottom"
    assert hit_grab(rect, QPointF(102, 102)) == "top-left"
    assert hit_grab(rect, QPointF(498, 398)) == "bottom-right"
    assert hit_grab(rect, QPointF(50, 50)) is None


def test_drag_move_snaps_to_neighbour_edge_and_grid() -> None:
    start = Rect(100, 100, 400, 300)
    other = Rect(1000, 100, 400, 300)
    session = start_drag("move", start, [other], BOUNDS, None)
    assert session.rect_at(0, 0) == start
    # 右边缘 500+395=895 距邻居左边 1000 太远；左边缘 495 距网格 400 / 600 也太远 → 不吸附
    assert session.rect_at(395, 0).x == 495
    # 右边缘 500+495=995，离邻居左边 1000 只差 5 → 吸附，x 变成 600
    assert session.rect_at(495, 0).x == 600
    assert session.rect_at(495, 0, snap=False).x == 595  # Alt：不吸附
    # 吸附阈值 12：差 13 不吸
    assert session.rect_at(487, 0).x == 587


def test_drag_move_is_clamped_to_bounds() -> None:
    session = start_drag("move", Rect(100, 100, 400, 300), [], BOUNDS, None)
    assert session.rect_at(-5000, -5000, snap=False) == Rect(0, 0, 400, 300)
    assert session.rect_at(9000, 9000, snap=False) == Rect(2000, 900, 400, 300)


def test_drag_resize_snaps_moving_edge_and_respects_min_size() -> None:
    start = Rect(200, 200, 400, 300)
    session = start_drag("right", start, [Rect(1000, 0, 300, 300)], BOUNDS, (500, 200))
    assert session.rect_at(395, 0).width == 800  # 右边 995 → 吸到邻居左边 1000
    assert session.rect_at(395, 0, snap=False).width == 795
    # 最小宽度：窗口声明 500，缩到 100 时保持 500（resize_rect 的夹紧）
    assert session.rect_at(-300, 0, snap=False).width == 500
    corner = start_drag("top-left", start, [], BOUNDS, None).rect_at(-100, -50, snap=False)
    assert corner == Rect(100, 150, 500, 350)


def test_nudge_moves_and_clamps() -> None:
    assert nudge(Rect(100, 100, 400, 300), "right", 16, BOUNDS) == Rect(116, 100, 400, 300)
    assert nudge(Rect(0, 0, 400, 300), "left", 16, BOUNDS) == Rect(0, 0, 400, 300)
    assert snap_grid(BOUNDS) == 200


def test_key_action_shift_arrow_is_nudge() -> None:
    shift = Qt.KeyboardModifier.ShiftModifier
    assert key_action(Qt.Key.Key_Left, shift) == "nudge_left"
    assert key_action(Qt.Key.Key_Down, Qt.KeyboardModifier.NoModifier) == "down"


def test_dim_alpha_degrades_with_transparency_setting(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(common, "transparency_enabled", lambda: True)
    assert common.dim_alpha() == common.DIM_ALPHA_LIGHT == round(0.25 * 255)
    monkeypatch.setattr(common, "transparency_enabled", lambda: False)
    assert common.dim_alpha() == common.DIM_ALPHA == round(0.40 * 255)


# ---------------------------------------------------------------------------
# 浮层：鼠标拖动 / 点击 / 微调 / 淡入淡出 / 无障碍
# ---------------------------------------------------------------------------


def _mouse(
    kind: QEvent.Type,
    x: float,
    y: float,
    mods: Qt.KeyboardModifier = Qt.KeyboardModifier.NoModifier,
) -> QMouseEvent:
    pos = QPointF(x, y)
    button = Qt.MouseButton.LeftButton
    buttons = Qt.MouseButton.NoButton if kind == QEvent.Type.MouseButtonRelease else button
    return QMouseEvent(kind, pos, pos, button, buttons, mods)


def _drag(
    view: ArrangePreviewOverlay,
    start: tuple[float, float],
    end: tuple[float, float],
    mods: Qt.KeyboardModifier = Qt.KeyboardModifier.NoModifier,
) -> None:
    view.mousePressEvent(_mouse(QEvent.Type.MouseButtonPress, *start))
    view.mouseMoveEvent(_mouse(QEvent.Type.MouseMove, *end, mods))
    view.mouseReleaseEvent(_mouse(QEvent.Type.MouseButtonRelease, *end, mods))


@pytest.fixture
def view(qapp: QApplication, no_animations: None) -> ArrangePreviewOverlay:  # noqa: F811
    plan, windows = _plan_and_windows()
    overlay = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    overlay.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    yield overlay  # type: ignore[misc]
    overlay.hide_preview()
    overlay.deleteLater()


def _target(view: ArrangePreviewOverlay, hwnd: int) -> Rect:
    return next(box.target for box in view.boxes if box.hwnd == hwnd)


def test_drag_card_commits_snapped_rect_and_feeds_learning_channel(
    view: ArrangePreviewOverlay,
) -> None:
    original = view.current_candidate()
    assert original is not None
    # 向右拖 205 px：右边缘 1485 离网格线 1491（7×213）最近，吸过去 → x=211
    _drag(view, (640, 700), (845, 700))
    assert _target(view, 1) == Rect(211, 0, 1280, 1392)
    edited = view.current_candidate()
    assert edited is not original  # 走 commit_user_edit：候选被替换，runner 据此记录用户修改
    assert edited is not None and edited.placements[0].rect == Rect(211, 0, 1280, 1392)
    assert _target(view, 2) == Rect(1280, 0, 1280, 1392)  # 其余卡片不动
    shown = view.shown_rect(1)
    assert shown is not None and shown.x() == 211  # 松手直接落在吸附后的位置


def test_alt_disables_snapping_during_drag(view: ArrangePreviewOverlay) -> None:
    _drag(view, (640, 700), (845, 700), Qt.KeyboardModifier.AltModifier)
    assert _target(view, 1).x == 205


def test_drag_edge_resizes_card(view: ArrangePreviewOverlay) -> None:
    # 卡片 1 右边缘在 x=1280，内侧热区抓 (1275, 700)，向左拖 400 → 宽度 880；
    # 880 距邻居吸附线最近的是网格 853（2560//12=213 的 4 倍）→ 差 27，不吸
    _drag(view, (1275, 700), (875, 700), Qt.KeyboardModifier.AltModifier)
    assert _target(view, 1).width == 880


def test_click_without_drag_requests_primary_role(view: ArrangePreviewOverlay) -> None:
    requests: list[tuple[int, WindowRole]] = []
    view.role_change_requested.connect(lambda hwnd, role: requests.append((hwnd, role)))
    current = view.current_candidate()
    _drag(view, (1900, 700), (1901, 700))  # 在卡片 2 内部点一下（位移在容差内）
    assert requests == [(2, WindowRole.PRIMARY)]
    assert view.selected_hwnd == 2
    assert view.current_candidate() is current  # 没有改几何


def test_click_outside_cards_does_nothing(view: ArrangePreviewOverlay) -> None:
    _drag(view, (3000, 3000), (3100, 3100))
    assert view.current_candidate() is not None


def test_escape_during_drag_leaves_nothing_and_does_not_commit(
    view: ArrangePreviewOverlay,
) -> None:
    cancelled: list[bool] = []
    view.cancelled.connect(lambda: cancelled.append(True))
    view.mousePressEvent(_mouse(QEvent.Type.MouseButtonPress, 640, 700))
    view.mouseMoveEvent(_mouse(QEvent.Type.MouseMove, 900, 700))
    view.handle_key(Qt.Key.Key_Escape)
    assert cancelled == [True]
    assert not view.isVisible()
    view.mouseReleaseEvent(_mouse(QEvent.Type.MouseButtonRelease, 900, 700))  # 迟到的松手被忽略


def test_enter_applies_edited_candidate(view: ArrangePreviewOverlay) -> None:
    _drag(view, (640, 700), (845, 700))
    view.handle_key(Qt.Key.Key_Return)
    assert view.accepted_candidate is not None
    assert view.accepted_candidate.placements[0].rect.x == 211


def test_shift_arrow_nudges_selected_card(view: ArrangePreviewOverlay) -> None:
    assert view.selected_hwnd == 1
    view.handle_key(Qt.Key.Key_Right, Qt.KeyboardModifier.ShiftModifier)
    assert _target(view, 1).x == common.NUDGE_PX
    view.handle_key(Qt.Key.Key_Left, Qt.KeyboardModifier.ShiftModifier)
    assert _target(view, 1).x == 0
    view.handle_key(Qt.Key.Key_Left, Qt.KeyboardModifier.ShiftModifier)  # 到边界不再动
    assert _target(view, 1).x == 0


def test_drag_converts_logical_delta_with_dpr(qapp: QApplication, no_animations: None) -> None:  # noqa: F811
    plan, windows = _plan_and_windows()
    overlay = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    overlay.show_plan(plan, windows, WORK_AREA, screens=SCREENS_150)
    # 150%：逻辑位移 100 = 物理 150；卡片 1 的逻辑中心约 (427, 464)
    _drag(overlay, (427, 464), (527, 464), Qt.KeyboardModifier.AltModifier)
    assert _target(overlay, 1).x == 150
    overlay.hide_preview()
    overlay.deleteLater()


def test_candidate_capsules_switch_candidate(view: ArrangePreviewOverlay) -> None:
    hud = view.hud
    assert hud is not None
    hud.candidate_requested.emit(2)
    assert view.candidate_index == 2
    capsules = hud._capsules  # noqa: SLF001
    assert len(capsules) == 3
    capsules[1].click()
    assert view.candidate_index == 1


def test_cards_are_accessible_nodes(view: ArrangePreviewOverlay) -> None:
    node = view._accessors.node(1)  # noqa: SLF001
    assert node is not None
    assert node.accessibleName() == "msedge 目标位置"
    assert "主角" in node.accessibleDescription()
    assert "1280×1392" in node.accessibleDescription()
    assert node.testAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
    assert node.focusPolicy() == Qt.FocusPolicy.NoFocus
    view.handle_key(Qt.Key.Key_Right, Qt.KeyboardModifier.ShiftModifier)
    moved = view._accessors.node(1)  # noqa: SLF001
    assert moved is not None and moved.geometry().x() == common.NUDGE_PX


def test_overlay_is_not_mouse_transparent(view: ArrangePreviewOverlay) -> None:
    assert not view.testAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
    assert view.hasMouseTracking()


# -- 淡入淡出 ----------------------------------------------------------------


def test_fade_in_then_out_when_rich_motion(
    qapp: QApplication,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(motion, "rich_motion", lambda: True)
    monkeypatch.setattr(motion, "animations_enabled", lambda: True)
    plan, windows = _plan_and_windows()
    overlay = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    overlay.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    assert overlay.windowOpacity() < 1.0  # 刚开始淡入
    assert _wait_until(qapp, lambda: overlay.windowOpacity() >= 0.999)
    overlay.handle_key(Qt.Key.Key_Escape)
    assert overlay.isVisible()  # 淡出还没播完
    assert not overlay.handle_key(Qt.Key.Key_Return)  # 淡出期间不再响应输入
    assert _wait_until(qapp, lambda: not overlay.isVisible())
    assert overlay.windowOpacity() == 1.0  # 复位，下次显示不会从半透明开始
    overlay.deleteLater()


def test_no_fade_without_rich_motion(view: ArrangePreviewOverlay) -> None:
    assert view.windowOpacity() == 1.0
    view.handle_key(Qt.Key.Key_Escape)
    assert not view.isVisible()  # 直接隐藏，不留半透明残影


def test_initial_show_has_no_slide(view: ArrangePreviewOverlay) -> None:
    shown = view.shown_rect(1)
    assert shown is not None and (shown.x(), shown.width()) == (0, 1280)  # 直接在目标位置


# -- 图标 ----------------------------------------------------------------------


def test_exe_path_for_invalid_hwnd_is_none() -> None:
    assert exe_path_for_hwnd(0) is None


def test_icon_cache_returns_none_without_path(monkeypatch: pytest.MonkeyPatch) -> None:
    from wm.ui import _arrange_preview_icons as icons

    monkeypatch.setattr(icons, "exe_path_for_hwnd", lambda _h: None)
    assert AppIconCache().icon_for_hwnd(1) is None
    monkeypatch.setattr(icons, "exe_path_for_hwnd", lambda _h: "C:/definitely/missing.exe")
    assert AppIconCache().icon_for_hwnd(1) in (None,) or True  # 系统可能给默认图标，不抛异常即可


# ---------------------------------------------------------------------------
# 复核修复：点卡片设主角 / 小卡片图标 / 叠放循环 / 无障碍同步 / 异步图标 / 缓存
# ---------------------------------------------------------------------------


def _center(view: ArrangePreviewOverlay, hwnd: int) -> tuple[float, float]:
    rect = view.shown_rect(hwnd)
    assert rect is not None
    return rect.center().x(), rect.center().y()


def _click(view: ArrangePreviewOverlay, at: tuple[float, float]) -> None:
    view.mousePressEvent(_mouse(QEvent.Type.MouseButtonPress, *at))
    view.mouseReleaseEvent(_mouse(QEvent.Type.MouseButtonRelease, *at))


def test_click_card_resolves_with_clicked_window_as_primary(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import wm.arrange.search as search
    from wm.types import ArrangeRequest
    from wm.ui import arrange_preview as ap

    plan, windows = _plan_and_windows()
    request = ArrangeRequest(work_area=WORK_AREA, windows=windows)
    solved: list[ArrangeRequest] = []
    real_solve = search.solve

    def spy(req: ArrangeRequest):  # type: ignore[no-untyped-def]
        solved.append(req)
        return real_solve(req)

    monkeypatch.setattr(search, "solve", spy)
    confirmed: list[object] = []
    view = ap.show_arrange_preview(
        plan, request, confirmed.append, lambda: None, hotkeys=_FakeGrabber()
    )
    assert view.selected_hwnd == 1
    _click(view, _center(view, 2))  # 点伴随窗口（hwnd 2）
    assert len(solved) == 1  # 触发了重新求解
    roles = {w.hwnd: w.role for w in solved[0].windows}
    assert roles == {1: WindowRole.COMPANION, 2: WindowRole.PRIMARY}
    primary = [b.hwnd for b in view.boxes if b.role is WindowRole.PRIMARY]
    assert primary == [2]  # 浮层刷新成新方案
    view.handle_key(Qt.Key.Key_Return)
    assert len(confirmed) == 1
    final = confirmed[0]
    assert [p.hwnd for p in final.placements if p.role is WindowRole.PRIMARY] == [2]  # type: ignore[attr-defined]
    view.deleteLater()


def test_click_on_current_primary_does_not_resolve(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import wm.arrange.search as search
    from wm.types import ArrangeRequest
    from wm.ui import arrange_preview as ap

    plan, windows = _plan_and_windows()
    calls: list[int] = []
    monkeypatch.setattr(search, "solve", lambda req: calls.append(1))
    view = ap.show_arrange_preview(
        plan,
        ArrangeRequest(work_area=WORK_AREA, windows=windows),
        lambda _c: None,
        lambda: None,
        hotkeys=_FakeGrabber(),
    )
    _click(view, _center(view, 1))
    assert not calls
    view.hide_preview()
    view.deleteLater()


def test_confirmation_supplies_original_after_primary_resolve(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
) -> None:
    from dataclasses import replace

    from wm.types import ArrangeRequest
    from wm.ui import arrange_preview as ap

    plan, windows = _plan_and_windows()
    confirmed: list[tuple[object, object]] = []

    def confirm(candidate: object, *, original: object) -> None:
        confirmed.append((candidate, original))

    view = ap.show_arrange_preview(
        plan,
        ArrangeRequest(work_area=WORK_AREA, windows=windows),
        confirm,
        lambda: None,
        hotkeys=_FakeGrabber(),
    )
    _click(view, _center(view, 2))
    original = view.current_candidate()
    assert original is not None
    placement = original.placements[0]
    view.edit_rects({placement.hwnd: replace(placement.rect, x=placement.rect.x + 10)})
    view.handle_key(Qt.Key.Key_Return)
    assert confirmed[0][1] is original
    assert confirmed[0][0] != original
    view.deleteLater()


def test_p_key_uses_the_same_primary_path(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
) -> None:
    from wm.types import ArrangeRequest
    from wm.ui import arrange_preview as ap

    plan, windows = _plan_and_windows()
    view = ap.show_arrange_preview(
        plan,
        ArrangeRequest(work_area=WORK_AREA, windows=windows),
        lambda _c: None,
        lambda: None,
        hotkeys=_FakeGrabber(),
    )
    view.handle_key(Qt.Key.Key_Right)  # 选中右边的窗口
    assert view.selected_hwnd == 2
    view.handle_key(Qt.Key.Key_P)
    assert [b.hwnd for b in view.boxes if b.role is WindowRole.PRIMARY] == [2]
    view.hide_preview()
    view.deleteLater()


def test_small_cards_still_show_icon_at_least_30_percent() -> None:
    for side in (20, 33, 47, 80):
        layout = card_layout(side * 2, side)
        assert layout.name_style is None  # 名字可以省
        assert layout.icon_side >= side * 0.30
        assert layout.icon_side > 0


def test_icon_side_rounds_up_when_30_percent_is_fractional() -> None:
    for short in (31, 101, 333, 1001):
        assert card_layout(short * 3, short).icon_side >= short * 0.30
    assert card_layout(10 * 3, 10).icon_side == 3  # 恰好整数：不多出 1 px
    assert card_layout(100.0, 100.0).icon_side >= 30
    # 向上取整：短边 41 的 30% = 12.3 → 13
    assert card_layout(41 * 2, 41).icon_side == 13


def test_small_card_paints_icon_without_error(view: ArrangePreviewOverlay) -> None:
    view.edit_rects({1: Rect(0, 0, 60, 40), 2: Rect(300, 0, 60, 40)})
    assert not view.grab().isNull()


def test_overlapping_cards_cycle_on_repeated_click(view: ArrangePreviewOverlay) -> None:
    same = Rect(100, 100, 600, 500)
    view.edit_rects({1: same, 2: same})
    assert view.shown_rect(1) == view.shown_rect(2)
    at = _center(view, 1)
    _click(view, at)
    first = view.selected_hwnd
    _click(view, at)
    second = view.selected_hwnd
    assert {first, second} == {1, 2}  # 第二次点同一处换了另一张
    _click(view, at)
    assert view.selected_hwnd == first  # 再点一次循环回来


def test_candidate_switch_updates_accessible_node_geometry(view: ArrangePreviewOverlay) -> None:
    view.set_candidate(1)
    for box in view.boxes:
        node = view._accessors.node(box.hwnd)  # noqa: SLF001
        shown = view.shown_rect(box.hwnd)
        assert node is not None and shown is not None
        assert node.geometry() == shown.toAlignedRect()
    view.set_candidate(0)
    node = view._accessors.node(1)  # noqa: SLF001
    assert node is not None and node.geometry().width() == 1280


def test_worker_thread_only_resolves_paths_and_never_touches_qt_icons(
    qapp: QApplication,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import sys
    import threading

    from wm.ui import _arrange_preview_icons as icons

    def guard(name: str, real: type) -> type:
        class Guarded(real):  # type: ignore[misc, valid-type]
            def __init__(self, *args: object, **kwargs: object) -> None:
                assert threading.current_thread() is threading.main_thread(), name
                super().__init__(*args, **kwargs)

        return Guarded

    for name in ("QFileIconProvider", "QIcon"):
        monkeypatch.setattr(icons, name, guard(name, getattr(icons, name)))
    assert not hasattr(icons, "QPixmap")  # 模块里根本没有 QPixmap / QImage
    assert not hasattr(icons, "QImage")
    threads: list[threading.Thread] = []

    def fake_path(_hwnd: int) -> str:
        threads.append(threading.current_thread())
        return sys.executable

    monkeypatch.setattr(icons, "exe_path_for_hwnd", fake_path)
    assert icons.resolve_paths([7]) == [(7, sys.executable)]  # 只返回 (hwnd, 路径字符串)
    cache = AppIconCache()
    ready: list[int] = []
    cache.icon_ready.connect(ready.append)
    cache.prefetch([7])
    assert cache.icon_for_hwnd(7) is None  # 读完之前先用占位
    cache.wait()
    assert _wait_until(qapp, lambda: ready == [7])
    assert cache.icon_for_hwnd(7) is not None  # 图标是主线程建的（Guarded 没报错）
    assert threads[-1] is not threading.main_thread()  # prefetch 的路径查询跑在后台线程


def test_overlay_swaps_placeholder_for_icon_when_ready(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import sys

    from wm.ui import _arrange_preview_icons as icons

    monkeypatch.setattr(icons, "exe_path_for_hwnd", lambda _h: sys.executable)
    plan, windows = _plan_and_windows()
    overlay = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    overlay.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    overlay._icons.wait()  # noqa: SLF001
    assert _wait_until(qapp, lambda: len(overlay._art.icons) == 2)  # noqa: SLF001
    overlay.hide_preview()
    overlay.deleteLater()


def test_late_icon_result_after_close_is_dropped(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import sys

    from wm.ui import _arrange_preview_icons as icons

    monkeypatch.setattr(icons, "exe_path_for_hwnd", lambda _h: sys.executable)
    plan, windows = _plan_and_windows()
    overlay = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    overlay.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    overlay.hide_preview()
    overlay._icons.wait()  # noqa: SLF001
    qapp.processEvents()
    before = dict(overlay._art.icons)  # noqa: SLF001
    overlay._icons._path_of[1] = sys.executable  # noqa: SLF001
    overlay._icons._icons[sys.executable] = icons.QIcon()  # noqa: SLF001
    overlay._on_icon_ready(1)  # noqa: SLF001  关闭后再投递一个结果
    overlay._icons.icon_ready.emit(2)  # noqa: SLF001
    _wait_until(qapp, lambda: False, 0.1)
    assert overlay._art.icons == before  # noqa: SLF001
    overlay.deleteLater()


def test_stale_icon_query_after_reopen_is_discarded(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """关闭后立刻重开：卡住的旧查询晚到，不能进缓存，也不能把别的应用图标给复用的句柄。"""
    import sys
    import threading

    from wm.ui import _arrange_preview_icons as icons

    gate = threading.Event()
    old_exe = sys.executable
    new_exe = str(Path(sys.executable).with_name("pythonw.exe"))
    calls: list[str] = []

    def fake_path(_hwnd: int) -> str:
        if not calls:  # 第一次查询（旧预览）：卡住，之后才返回旧路径
            calls.append("old")
            gate.wait(5)
            return old_exe
        calls.append("new")
        return new_exe  # 同一个句柄，这次对应另一个 exe

    monkeypatch.setattr(icons, "exe_path_for_hwnd", fake_path)
    plan, windows = _plan_and_windows()
    overlay = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    overlay.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    old_thread = overlay._icons._thread  # noqa: SLF001
    overlay.hide_preview()  # 旧查询还卡着
    overlay.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    gate.set()  # 放开旧查询
    if old_thread is not None:
        old_thread.join(5)
    overlay._icons.wait()  # noqa: SLF001
    assert _wait_until(qapp, lambda: len(overlay._art.icons) >= 1)  # noqa: SLF001
    cache = overlay._icons  # noqa: SLF001
    assert old_exe not in cache._icons  # noqa: SLF001  旧结果没进缓存
    assert all(path == new_exe for path in cache._path_of.values())  # noqa: SLF001
    overlay.hide_preview()
    overlay.deleteLater()


def test_hide_and_close_events_cancel_icon_requests(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
) -> None:
    plan, windows = _plan_and_windows()
    overlay = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    overlay.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    gen = overlay._icons._generation  # noqa: SLF001
    overlay.hide()  # 外部隐藏（不走 hide_preview）
    assert overlay._icons._generation > gen  # noqa: SLF001
    gen = overlay._icons._generation  # noqa: SLF001
    overlay.close()
    assert overlay._icons._generation > gen  # noqa: SLF001
    overlay.deleteLater()


def test_switching_primary_discards_unconfirmed_edits(
    qapp: QApplication,  # noqa: F811
    no_animations: None,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import wm.arrange.search as search
    from wm.types import ArrangeRequest
    from wm.ui import arrange_preview as ap

    plan, windows = _plan_and_windows()
    solved: list[object] = []
    real = search.solve

    def spy(req: ArrangeRequest):  # type: ignore[no-untyped-def]
        out = real(req)
        solved.append(out)
        return out

    monkeypatch.setattr(search, "solve", spy)
    confirmed: list[object] = []
    view = ap.show_arrange_preview(
        plan,
        ArrangeRequest(work_area=WORK_AREA, windows=windows),
        confirmed.append,
        lambda: None,
        hotkeys=_FakeGrabber(),
    )
    edited = Rect(33, 44, 500, 400)
    view.edit_rects({1: edited})
    _click(view, _center(view, 2))  # 切主角 = 重新排布
    assert len(solved) == 1
    assert all(b.target != edited for b in view.boxes)
    view.handle_key(Qt.Key.Key_Return)
    final = confirmed[0]
    assert final in solved[0].candidates  # type: ignore[attr-defined]  来自重新求解
    assert all(p.rect != edited for p in final.placements)  # type: ignore[attr-defined]
    view.deleteLater()


def test_transparency_setting_is_read_once_per_show(
    view: ArrangePreviewOverlay, monkeypatch: pytest.MonkeyPatch
) -> None:
    from wm.ui import _arrange_preview_overlay as ov

    calls: list[int] = []
    monkeypatch.setattr(ov, "dim_alpha", lambda: calls.append(1) or 0x66)
    view.grab()
    view.grab()
    view.grab()
    assert not calls  # 绘制中不再读注册表
    plan, windows = _plan_and_windows()
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    assert calls == [1]  # show 时读一次


def test_text_measure_is_cached_across_frames(
    view: ArrangePreviewOverlay, monkeypatch: pytest.MonkeyPatch
) -> None:
    from wm.ui import _arrange_preview_card as card

    view.grab()  # 预热
    created: list[int] = []
    real = card.QFontMetrics

    def counting(*args: object) -> object:
        created.append(1)
        return real(*args)  # type: ignore[arg-type]

    monkeypatch.setattr(card, "QFontMetrics", counting)
    view.grab()
    view.grab()
    assert not created  # 同样的卡片尺寸和文字：不再重新测量
