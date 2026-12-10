"""任务 38：排布预览浮层与排布结果卡片的单元测试。

全部可以在无显示器的环境里跑（Qt offscreen）：

- 预览浮层只读 ``wm.arrange`` 的求解结果，这里用手工构造的 ``ArrangePlan`` 验证键位、信号、
  不抢焦点 / 不进任务栏，以及“数据只来自求解结果”这一条；
- 临时全局热键通过 ``KeyGrabber`` 协议注入假实现，测试不会真的抢走系统的 Tab / Esc；
- 另外用内置场景跑一次真实求解器，确认预览能吃下求解器的输出。
"""

from __future__ import annotations

import os
import re
import time
from collections.abc import Callable, Iterator
from pathlib import Path

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest  # noqa: E402
from PySide6.QtCore import Qt  # noqa: E402
from PySide6.QtWidgets import QApplication, QLabel, QPushButton  # noqa: E402

from wm.types import (  # noqa: E402
    ArrangePlan,
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    InteractionMode,
    LayoutCandidate,
    MonitorInfo,
    PrivacyLevel,
    Rect,
    SizeEnvelope,
    SizeTier,
    WindowInfo,
    WindowPlacement,
    WindowRole,
    WindowTraits,
)
from wm.ui import arrange_preview as ap  # noqa: E402
from wm.ui import motion  # noqa: E402
from wm.ui.arrange_preview import (  # noqa: E402
    ArrangePreviewOverlay,
    app_display_name,
    build_boxes,
    default_selection,
    hud_window_flags,
    key_action,
    neighbor_index,
    preview_canvas,
    preview_window_flags,
)
from wm.ui.arrange_toast import (  # noqa: E402
    ArrangeToast,
    format_arranged_text,
    preview_arrange_toast,
)
from wm.ui.geometry import ScreenGeom  # noqa: E402
from wm.ui.theme_manager import ensure_installed, theme_manager  # noqa: E402
from wm.ui.toast import DEFAULT_TIMEOUT_MS  # noqa: E402

WORK_AREA = Rect(0, 0, 2560, 1392)
SCREENS_100 = [ScreenGeom(0, 0, 2560, 1440, 1.0)]
SCREENS_150 = [ScreenGeom(0, 0, 1707, 960, 1.5)]


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    """复用或创建无头 QApplication，并安装主题。"""
    existing = QApplication.instance()
    app = existing if isinstance(existing, QApplication) else QApplication([])
    ensure_installed(app)
    return app


@pytest.fixture(autouse=True)
def _restore_theme() -> Iterator[None]:
    """测试里可能切换主题，结束后还原为“跟随系统”。"""
    yield
    theme_manager().set_override()


@pytest.fixture
def no_animations(monkeypatch: pytest.MonkeyPatch) -> None:
    """关掉动画：幽灵框直接到终点，结果不依赖系统“动画效果”开关和事件循环。"""
    monkeypatch.setattr(motion, "animations_enabled", lambda: False)


def _wait_until(qapp: QApplication, cond: Callable[[], bool], timeout_s: float = 5.0) -> bool:
    """一边处理 Qt 事件一边等条件成立（有超时，绝不死等）。"""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        qapp.processEvents()
        if cond():
            return True
        time.sleep(0.005)
    return cond()


# ---------------------------------------------------------------------------
# 测试替身
# ---------------------------------------------------------------------------


class _FakeGrabber:
    """假的全局热键管理器：记录注册 / 注销，并允许测试手动触发回调。"""

    def __init__(self) -> None:
        self.registered: dict[str, str] = {}
        self.unregistered: list[str] = []
        self._callbacks: dict[str, Callable[[], None]] = {}

    def register(
        self,
        name: str,
        combo: str,
        callback: Callable[[], None],
        *,
        allow_no_modifier: bool = False,
        repeat: bool = False,
    ) -> bool:
        assert allow_no_modifier, "预览期间注册的是单键热键"
        self.registered[name] = combo
        self._callbacks[name] = callback
        return True

    def unregister(self, name: str) -> bool:
        self.unregistered.append(name)
        self.registered.pop(name, None)
        return True

    def fire(self, name: str) -> None:
        self._callbacks[name]()


def _monitor() -> MonitorInfo:
    return MonitorInfo(handle=1, work_area=WORK_AREA, dpi=96, resolution=(2560, 1440))


def _window(
    hwnd: int,
    process: str,
    current: Rect,
    *,
    role: WindowRole = WindowRole.COMPANION,
    source: EnvelopeSource = EnvelopeSource.MEASURED,
    app_id: str | None = None,
) -> ArrangeWindowInput:
    info = WindowInfo(
        hwnd=hwnd,
        process_name=process,
        class_name="Cls",
        title=f"{process} 窗口",
        rect=current,
        monitor=_monitor(),
        min_size=None,
    )
    traits = WindowTraits(
        role_hint=role,
        shape=ContentShape.TEXT_STREAM,
        interaction=InteractionMode.TYPING,
        privacy=PrivacyLevel.NORMAL,
        confidence=0.9,
        source="test",
    )
    envelope = SizeEnvelope(
        app_id=app_id or process,
        tiers=(SizeTier(width=800, min_height=500, max_height=1200, label="800"),),
        height_rule=HeightRule.FREE,
        source=source,
    )
    return ArrangeWindowInput(
        window=info,
        traits=traits,
        envelope=envelope,
        role=role,
        weight=0.5,
        current_rect=current,
    )


def _placement(
    hwnd: int,
    app_id: str,
    rect: Rect,
    role: WindowRole,
    *,
    stacked: bool = False,
    unplaced: bool = False,
) -> WindowPlacement:
    return WindowPlacement(
        hwnd=hwnd,
        app_id=app_id,
        rect=rect,
        role=role,
        tier_index=0,
        stacked=stacked,
        unplaced=unplaced,
        reason="测试",
    )


def _candidate(
    placements: tuple[WindowPlacement, ...], *, explanation: str = "测试候选"
) -> LayoutCandidate:
    return LayoutCandidate(
        placements=placements,
        total_cost=1.23,
        cost_breakdown={
            "shortfall": 0.5,
            "growth": 0.1,
            "role_order": 0.2,
            "aspect": 0.05,
            "eccentricity": 0.02,
            "adjacency": 0.1,
            "free_space": 0.08,
            "edge_dock": 0.04,
            "alignment": 0.03,
            "stability": 0.06,
            "preference": 0.05,
        },
        relaxation_level=0,
        structure_signature="sig",
        explanation=explanation,
    )


def _plan_and_windows() -> tuple[ArrangePlan, tuple[ArrangeWindowInput, ...]]:
    """三个候选、每个候选两个窗口（左主角 / 右伴随），窗口输入里带一个“未测量”的。"""
    windows = (
        _window(
            1,
            "msedge.exe",
            Rect(40, 60, 900, 700),
            role=WindowRole.PRIMARY,
            app_id="msedge.exe:docs",
        ),
        _window(
            2,
            "windowsterminal.exe",
            Rect(1200, 80, 900, 700),
            role=WindowRole.COMPANION,
            source=EnvelopeSource.ESTIMATED,
            app_id="windowsterminal.exe:claude",
        ),
    )
    candidates = (
        _candidate(
            (
                _placement(1, "msedge.exe:docs", Rect(0, 0, 1280, 1392), WindowRole.PRIMARY),
                _placement(
                    2, "windowsterminal.exe:claude", Rect(1280, 0, 1280, 1392), WindowRole.COMPANION
                ),
            ),
            explanation="候选 0：左右对半",
        ),
        _candidate(
            (
                _placement(1, "msedge.exe:docs", Rect(0, 0, 2560, 696), WindowRole.PRIMARY),
                _placement(
                    2, "windowsterminal.exe:claude", Rect(0, 696, 2560, 696), WindowRole.COMPANION
                ),
            ),
            explanation="候选 1：上下对半",
        ),
        _candidate(
            (
                _placement(1, "msedge.exe:docs", Rect(640, 0, 1280, 1392), WindowRole.PRIMARY),
                _placement(
                    2, "windowsterminal.exe:claude", Rect(0, 0, 640, 1392), WindowRole.COMPANION
                ),
            ),
            explanation="候选 2：主角居中",
        ),
    )
    return ArrangePlan(candidates=candidates, request_summary="测试"), windows


@pytest.fixture
def overlay(qapp: QApplication, no_animations: None) -> Iterator[ArrangePreviewOverlay]:
    plan, windows = _plan_and_windows()
    view = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    yield view
    view.hide_preview()
    view.deleteLater()


def _grabber(overlay: ArrangePreviewOverlay) -> _FakeGrabber:
    assert isinstance(overlay._hotkeys, _FakeGrabber)  # noqa: SLF001 - 测试替身
    return overlay._hotkeys  # noqa: SLF001


# ---------------------------------------------------------------------------
# 窗口约束：不抢焦点、不进任务栏
# ---------------------------------------------------------------------------


def test_preview_flags_do_not_steal_focus_or_taskbar() -> None:
    flags = preview_window_flags()
    assert flags & Qt.WindowType.FramelessWindowHint
    assert flags & Qt.WindowType.WindowStaysOnTopHint
    assert flags & Qt.WindowType.Tool  # 不进任务栏
    assert flags & Qt.WindowType.WindowDoesNotAcceptFocus  # 不抢焦点
    assert not flags & Qt.WindowType.WindowTransparentForInput  # 卡片要接收拖动

    hud = hud_window_flags()
    assert hud & Qt.WindowType.Tool
    assert hud & Qt.WindowType.WindowDoesNotAcceptFocus
    assert not hud & Qt.WindowType.WindowTransparentForInput  # 面板按钮要能点


def test_overlay_attributes_never_take_focus(overlay: ArrangePreviewOverlay) -> None:
    assert overlay.focusPolicy() == Qt.FocusPolicy.NoFocus
    assert overlay.testAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
    assert not overlay.testAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
    assert overlay.testAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
    # 浮层不抢焦点，所以全局热键是唯一入口：注册必须发生
    assert _grabber(overlay).registered


def test_hud_buttons_do_not_take_focus(overlay: ArrangePreviewOverlay) -> None:
    hud = overlay.hud
    assert hud is not None
    assert hud.focusPolicy() == Qt.FocusPolicy.NoFocus
    assert hud.testAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
    buttons = hud.findChildren(QPushButton)
    assert {btn.text() for btn in buttons} >= {"应用", "取消"}
    for btn in buttons:
        assert btn.focusPolicy() == Qt.FocusPolicy.NoFocus


# ---------------------------------------------------------------------------
# 数据来源：只读求解结果
# ---------------------------------------------------------------------------


def test_boxes_come_from_solver_placements(overlay: ArrangePreviewOverlay) -> None:
    plan, _ = _plan_and_windows()
    candidate = plan.candidates[0]
    assert overlay.candidate_count == 3
    assert [box.hwnd for box in overlay.boxes] == [p.hwnd for p in candidate.placements]
    assert [box.target for box in overlay.boxes] == [p.rect for p in candidate.placements]
    # 应用名去掉 .exe；限定词来自 app_id
    assert overlay.boxes[0].app_name == "msedge"
    assert overlay.boxes[0].qualifier == "docs"
    assert overlay.boxes[1].app_name == "windowsterminal"
    assert overlay.boxes[1].qualifier == "claude"
    # 排布前的矩形来自窗口输入（动画起点）
    assert overlay.boxes[0].current == Rect(40, 60, 900, 700)
    # “未测量”标记来自包络来源
    assert overlay.boxes[0].unmeasured is False
    assert overlay.boxes[1].unmeasured is True


def test_app_display_name_falls_back_to_app_id() -> None:
    placement = _placement(7, "WeChat.exe", Rect(0, 0, 10, 10), WindowRole.AMBIENT)
    assert app_display_name(None, placement) == "WeChat.exe"
    window = _window(7, "WeChat.exe", Rect(0, 0, 10, 10))
    assert app_display_name(window, placement) == "WeChat"


def test_default_selection_prefers_primary() -> None:
    plan, windows = _plan_and_windows()
    boxes = build_boxes(plan.candidates[0], {w.hwnd: w for w in windows})
    assert default_selection(boxes) == 1
    assert default_selection(()) is None


# ---------------------------------------------------------------------------
# 键位与信号
# ---------------------------------------------------------------------------


def test_key_action_mapping() -> None:
    none = Qt.KeyboardModifier.NoModifier
    shift = Qt.KeyboardModifier.ShiftModifier
    assert key_action(Qt.Key.Key_Tab, none) == "next"
    assert key_action(Qt.Key.Key_Tab, shift) == "prev"
    assert key_action(Qt.Key.Key_Return, none) == "accept"
    assert key_action(Qt.Key.Key_Enter, none) == "accept"
    assert key_action(Qt.Key.Key_Escape, none) == "cancel"
    assert key_action(Qt.Key.Key_Left, none) == "left"
    assert key_action(Qt.Key.Key_Right, none) == "right"
    assert key_action(Qt.Key.Key_Up, none) == "up"
    assert key_action(Qt.Key.Key_Down, none) == "down"
    assert key_action(Qt.Key.Key_P, none) == "primary"
    assert key_action(Qt.Key.Key_X, none) == "exclude"
    assert key_action(Qt.Key.Key_L, none) == "lock"
    assert key_action(Qt.Key.Key_Slash, shift) == "why"
    assert key_action(Qt.Key.Key_Question, none) == "why"
    assert key_action(Qt.Key.Key_A, none) is None


def test_tab_cycles_candidates_and_emits(overlay: ArrangePreviewOverlay) -> None:
    seen: list[int] = []
    overlay.candidate_changed.connect(seen.append)
    tab = Qt.Key.Key_Tab
    shift_tab = (tab, Qt.KeyboardModifier.ShiftModifier)

    assert overlay.handle_key(*shift_tab[:1], shift_tab[1]) is True
    assert overlay.candidate_index == 2  # 从 0 往回绕到最后一个
    overlay.handle_key(tab)
    assert overlay.candidate_index == 0
    overlay.handle_key(tab)
    overlay.handle_key(tab)
    assert overlay.candidate_index == 2
    assert seen == [2, 0, 1, 2]
    # 切换候选后幽灵框换成新候选的求解结果
    plan, _ = _plan_and_windows()
    assert [box.target for box in overlay.boxes] == [p.rect for p in plan.candidates[2].placements]
    # 提示面板同步候选序号
    assert overlay.hud is not None
    assert overlay.hud.candidate_text == "候选 3/3"


def test_enter_applies_current_candidate_and_leaves_no_overlay(
    overlay: ArrangePreviewOverlay,
) -> None:
    accepted: list[int] = []
    overlay.accepted.connect(accepted.append)
    overlay.handle_key(Qt.Key.Key_Tab)  # 切到候选 1
    overlay.handle_key(Qt.Key.Key_Return)
    assert accepted == [1]
    assert not overlay.isVisible()
    assert overlay.hud is not None and not overlay.hud.isVisible()
    assert _grabber(overlay).registered == {}  # 全局按键已还回去
    assert overlay.handle_key(Qt.Key.Key_Tab) is False  # 预览已结束，不再吃键


def test_esc_cancels_and_leaves_no_overlay(overlay: ArrangePreviewOverlay) -> None:
    cancelled: list[int] = []
    overlay.cancelled.connect(lambda: cancelled.append(1))
    overlay.handle_key(Qt.Key.Key_Escape)
    assert cancelled == [1]
    assert not overlay.isVisible()
    assert overlay.hud is not None and not overlay.hud.isVisible()
    assert _grabber(overlay).registered == {}


def test_unknown_key_is_ignored(overlay: ArrangePreviewOverlay) -> None:
    assert overlay.handle_key(Qt.Key.Key_A) is False
    assert overlay.candidate_index == 0


def test_arrow_keys_move_selection_and_requests_target_it(
    overlay: ArrangePreviewOverlay,
) -> None:
    roles: list[tuple[int, WindowRole]] = []
    locks: list[int] = []
    excludes: list[int] = []
    overlay.role_change_requested.connect(lambda hwnd, role: roles.append((hwnd, role)))
    overlay.lock_requested.connect(locks.append)
    overlay.exclude_requested.connect(excludes.append)

    assert overlay.selected_hwnd == 1  # 默认选中主角
    overlay.handle_key(Qt.Key.Key_Down)  # 候选 0 是左右对半：往下没有窗口
    assert overlay.selected_hwnd == 1
    overlay.handle_key(Qt.Key.Key_Right)
    assert overlay.selected_hwnd == 2

    overlay.handle_key(Qt.Key.Key_P)
    overlay.handle_key(Qt.Key.Key_L)
    overlay.handle_key(Qt.Key.Key_X)
    assert roles == [(2, WindowRole.PRIMARY)]
    assert locks == [2]
    assert excludes == [2]
    # 只是请求：浮层不自己改求解结果，也不关闭
    assert overlay.isVisible()
    assert overlay.candidate_index == 0


def test_neighbor_index_picks_the_window_in_that_direction() -> None:
    left = Rect(0, 0, 640, 1392)
    right = Rect(1280, 0, 1280, 1392)
    center = Rect(640, 0, 640, 1392)
    rects = (left, center, right)
    assert neighbor_index(rects, 0, "right") == 1
    assert neighbor_index(rects, 2, "left") == 1
    assert neighbor_index(rects, 1, "left") == 0
    assert neighbor_index(rects, 1, "right") == 2
    assert neighbor_index(rects, 1, "up") == 1  # 上方没有窗口：原地不动
    assert neighbor_index(rects, 9, "right") == 9  # 越界保护


def test_question_mark_toggles_why_panel(overlay: ArrangePreviewOverlay) -> None:
    hud = overlay.hud
    assert hud is not None
    assert hud.why_visible is False
    overlay.handle_key(Qt.Key.Key_Question)
    assert hud.why_visible is True
    plan, _ = _plan_and_windows()
    assert hud.why_text == plan.candidates[0].explanation
    overlay.handle_key(Qt.Key.Key_Slash, Qt.KeyboardModifier.ShiftModifier)
    assert hud.why_visible is False


# ---------------------------------------------------------------------------
# 全局热键：只在预览期间存在
# ---------------------------------------------------------------------------


def test_hotkeys_registered_while_visible_and_released_after(
    qapp: QApplication,
) -> None:
    plan, windows = _plan_and_windows()
    grabber = _FakeGrabber()
    view = ArrangePreviewOverlay(hotkeys=grabber)
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    assert set(grabber.registered) == {
        "arrange_preview_next",
        "arrange_preview_prev",
        "arrange_preview_accept",
        "arrange_preview_cancel",
        "arrange_preview_left",
        "arrange_preview_right",
        "arrange_preview_up",
        "arrange_preview_down",
        "arrange_preview_nudge_left",
        "arrange_preview_nudge_right",
        "arrange_preview_nudge_up",
        "arrange_preview_nudge_down",
        "arrange_preview_primary",
        "arrange_preview_exclude",
        "arrange_preview_lock",
        "arrange_preview_why",
    }
    assert grabber.registered["arrange_preview_next"] == "Tab"
    assert grabber.registered["arrange_preview_cancel"] == "Esc"
    # WM_HOTKEY 回调直接驱动预览
    grabber.fire("arrange_preview_next")
    assert view.candidate_index == 1
    view.hide_preview()
    assert grabber.registered == {}
    assert set(grabber.unregistered) == {
        "arrange_preview_next",
        "arrange_preview_prev",
        "arrange_preview_accept",
        "arrange_preview_cancel",
        "arrange_preview_left",
        "arrange_preview_right",
        "arrange_preview_up",
        "arrange_preview_down",
        "arrange_preview_nudge_left",
        "arrange_preview_nudge_right",
        "arrange_preview_nudge_up",
        "arrange_preview_nudge_down",
        "arrange_preview_primary",
        "arrange_preview_exclude",
        "arrange_preview_lock",
        "arrange_preview_why",
    }
    view.deleteLater()


def test_hiding_from_outside_also_releases_hotkeys(qapp: QApplication) -> None:
    plan, windows = _plan_and_windows()
    grabber = _FakeGrabber()
    view = ArrangePreviewOverlay(hotkeys=grabber)
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    view.hide()  # 例如退出程序时被外部隐藏
    assert grabber.registered == {}
    view.deleteLater()


# ---------------------------------------------------------------------------
# 坐标换算（缩放）
# ---------------------------------------------------------------------------


def test_dpi_scaling_maps_physical_to_logical(qapp: QApplication, no_animations: None) -> None:
    plan, windows = _plan_and_windows()
    view = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_150)
    # 150% 缩放：物理 2560×1392 → 逻辑 1707×928
    assert (view.width(), view.height()) == (1707, 928)
    shown = view.shown_rect(1)
    assert shown is not None
    # 目标矩形（物理 0,0,1280,1392）换算成浮层局部逻辑坐标
    target = view.boxes[0].target
    assert shown.x() == pytest.approx(target.x / 1.5, abs=1)
    assert shown.width() == pytest.approx(target.width / 1.5, abs=1)
    assert shown.height() == pytest.approx(target.height / 1.5, abs=1)
    view.hide_preview()
    view.deleteLater()


def test_candidate_switch_has_no_displacement_frames(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """v0.3 切候选只淡入：卡片立即在新位置，没有任何中间位移帧，也没有拖尾。"""
    monkeypatch.setattr(motion, "animations_enabled", lambda: True)
    monkeypatch.setattr(motion, "rich_motion", lambda: True)
    plan, windows = _plan_and_windows()
    view = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    assert _wait_until(qapp, lambda: view.windowOpacity() >= 0.999)
    target = plan.candidates[1].placements[0].rect
    seen: list[tuple[float, float, float, float]] = []

    def record(*_: object) -> None:
        rect = view.shown_rect(1)
        assert rect is not None
        seen.append((rect.x(), rect.y(), rect.width(), rect.height()))

    view._card_fade.valueChanged.connect(record)  # noqa: SLF001
    view.set_candidate(1)
    record()
    assert _wait_until(qapp, lambda: view._card_alpha >= 0.999)  # noqa: SLF001
    assert seen and set(seen) == {(target.x, target.y, target.width, target.height)}
    assert not hasattr(view, "_trails")
    view.hide_preview()
    view.deleteLater()


def test_candidate_switch_is_immediate_without_rich_motion(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """rich_motion 为假：即使动画时长不为零，也直接到位、不播任何动画。"""
    monkeypatch.setattr(motion, "animations_enabled", lambda: True)
    monkeypatch.setattr(motion, "rich_motion", lambda: False)
    plan, windows = _plan_and_windows()
    view = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    assert view.windowOpacity() == 1.0
    view.set_candidate(1)
    target = plan.candidates[1].placements[0].rect
    rect = view.shown_rect(1)
    assert rect is not None and (rect.width(), rect.height()) == (target.width, target.height)
    assert view._card_alpha == 1.0  # noqa: SLF001
    assert view._card_fade.state() == view._card_fade.State.Stopped  # noqa: SLF001
    view.hide_preview()
    view.deleteLater()


# ---------------------------------------------------------------------------
# 真实求解器 + 图库画布
# ---------------------------------------------------------------------------


def test_solver_output_renders_three_candidates(qapp: QApplication) -> None:
    plan, windows, work_area = ap.demo_plan()
    assert len(plan.candidates) == 3
    view = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    view.show_plan(plan, windows, work_area, screens=SCREENS_100)
    assert len(view.boxes) == len(plan.candidates[0].placements)
    assert view.candidate_count == 3
    assert not view.grab().isNull()
    view.hide_preview()
    view.deleteLater()


def test_gallery_canvas_sizes(qapp: QApplication) -> None:
    for size in ((640, 480), (1280, 800)):
        canvas = preview_canvas(size)
        canvas.show()
        qapp.processEvents()
        assert (canvas.width(), canvas.height()) == size
        assert not canvas.grab().isNull()
        canvas.close()


def test_gallery_canvas_can_mark_unmeasured(qapp: QApplication) -> None:
    """图库截图里要能看到“未测量”角标：几何不变，只是窗口输入的包络来源被标成估计值。"""
    plain = ap._PreviewCanvas((640, 480))  # noqa: SLF001 - 同包内测试
    marked = ap._PreviewCanvas((640, 480), unmeasured=True)  # noqa: SLF001
    assert [box.target for box in plain._boxes] == [box.target for box in marked._boxes]  # noqa: SLF001
    assert not any(box.unmeasured for box in plain._boxes)  # noqa: SLF001
    assert any(box.unmeasured for box in marked._boxes)  # noqa: SLF001
    marked.show()
    qapp.processEvents()
    assert not marked.grab().isNull()
    marked.close()


def test_gallery_script_renders_both_sizes_light_and_dark() -> None:
    src = (Path(__file__).resolve().parent.parent / "scripts" / "ui_gallery.py").read_text(
        encoding="utf-8"
    )
    assert "arrange-preview-640x480" in src
    assert "arrange-preview-1280x800" in src
    assert "preview_canvas" in src
    assert "preview_arrange_toast" in src


# ---------------------------------------------------------------------------
# 排版：文字不截断、键帽不重叠（亮 / 暗 × 两档尺寸）
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("dark", [False, True])
@pytest.mark.parametrize("why", [False, True])
def test_hud_text_not_truncated_and_keycaps_not_overlapping(
    qapp: QApplication, dark: bool, why: bool
) -> None:
    theme_manager().set_override(dark=dark)
    canvas = preview_canvas((640, 480), why=why)
    canvas.show()
    qapp.processEvents()
    hud = canvas.findChild(ap._HudPanel)  # noqa: SLF001 - 同包内测试
    assert hud is not None

    # 面板不超出画布
    assert hud.width() <= canvas.width()
    assert hud.x() >= 0 and hud.y() >= 0
    assert hud.x() + hud.width() <= canvas.width()
    assert hud.y() + hud.height() <= canvas.height()

    # 每个文字控件都完整显示（不截断）
    for label in hud.findChildren(QLabel):
        if label.isHidden():
            continue
        if label.wordWrap():
            assert label.heightForWidth(label.width()) <= label.height() + 1, label.text()
        else:
            assert label.sizeHint().width() <= label.width() + 1, label.text()
            assert label.sizeHint().height() <= label.height() + 1, label.text()

    # 键帽与说明文字不重叠、键帽之间不重叠（上一版的两个问题）
    for item in hud.hint_items():
        caps = item.findChildren(ap.KeyCaps)
        texts = [w for w in item.findChildren(QLabel) if w.parent() is item]
        assert caps and texts
        for cap in caps:
            for text in texts:
                assert not cap.geometry().intersects(text.geometry())
        for cap in caps:
            inner = cap.findChildren(QLabel)  # KeyCaps 内部的每个键帽
            assert inner
            for i, a in enumerate(inner):
                for b in inner[i + 1 :]:
                    assert not a.geometry().intersects(b.geometry())
    canvas.close()


def test_hud_reflows_hints_when_narrow(qapp: QApplication) -> None:
    """可用宽度很窄时键位说明重排成更少的列，键帽仍然不重叠、面板不超宽。"""
    hud = ap._HudPanel()  # noqa: SLF001 - 同包内测试
    hud.set_max_width(360)
    hud.show()
    qapp.processEvents()
    assert hud.width() <= 360
    for item in hud.hint_items():
        for cap in item.findChildren(ap.KeyCaps):
            inner = cap.findChildren(QLabel)
            for i, a in enumerate(inner):
                for b in inner[i + 1 :]:
                    assert not a.geometry().intersects(b.geometry())
    hud.close()


# ---------------------------------------------------------------------------
# 设计令牌：模块里不允许出现颜色字面量
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("modules", "tokens"),
    [
        (
            (
                "arrange_preview.py",
                "_arrange_preview_common.py",
                "_arrange_preview_panel.py",
                "_arrange_preview_gallery.py",
                "_arrange_preview_card.py",
                "_arrange_preview_drag.py",
                "_arrange_preview_pointer.py",
                "_arrange_preview_a11y.py",
            ),
            ("SPACE[", "SIZE[", "RADIUS[", "TYPE["),
        ),
        (("arrange_toast.py",), ("SPACE[",)),  # 其余尺寸 / 颜色全部复用 ResultToast
    ],
)
def test_no_hardcoded_colors_in_modules(modules: tuple[str, ...], tokens: tuple[str, ...]) -> None:
    folder = Path(ap.__file__).parent
    src = "\n".join((folder / module).read_text(encoding="utf-8") for module in modules)
    assert not re.search(r"#[0-9A-Fa-f]{6}\b", src), "颜色必须来自主题令牌"
    assert not re.search(r"QColor\(\s*\d", src), "QColor 只能包主题色字符串"
    assert not re.search(r"\brgba?\(", src), "颜色必须来自主题令牌"
    for token in tokens:
        assert token in src, f"{modules} 的尺寸必须来自令牌（缺 {token}）"


# ---------------------------------------------------------------------------
# 排布结果卡片
# ---------------------------------------------------------------------------


def test_arrange_toast_replaces_fine_tune_with_why(qapp: QApplication) -> None:
    toast = ArrangeToast()
    assert toast.button("撤销") is not None
    assert toast.button("为什么") is not None
    assert toast.button("保留") is not None
    assert toast.button("微调") is None  # 排布没有微调
    toast._apply_result(format_arranged_text(4), DEFAULT_TIMEOUT_MS)  # noqa: SLF001 - 子类
    assert toast.title_text == "已排布 4 个窗口"
    assert toast.detail_text.endswith("秒后自动保留")
    assert toast.mode == "result"
    assert not toast.button("为什么").isHidden()
    assert toast._fine_btn.isHidden()  # noqa: SLF001 - 子类


def test_arrange_toast_why_signal(qapp: QApplication) -> None:
    toast = ArrangeToast()
    seen: list[int] = []
    toast.why_requested.connect(lambda: seen.append(1))
    why = toast.button("为什么")
    assert why is not None
    why.click()
    assert seen == [1]


def test_arrange_toast_auto_keep(qapp: QApplication) -> None:
    toast = ArrangeToast()
    kept: list[bool] = []
    toast.keep_requested.connect(kept.append)
    toast.show_arranged(3, WORK_AREA, timeout_ms=60)
    assert _wait_until(qapp, lambda: bool(kept))
    assert kept == [True]
    toast.close_toast()


def test_arrange_toast_gallery_canvas(qapp: QApplication) -> None:
    canvas = preview_arrange_toast()
    canvas.show()
    qapp.processEvents()
    assert not canvas.grab().isNull()
    canvas.close()


def test_show_arrange_preview_confirms_selected_candidate(
    qapp: QApplication, no_animations: None
) -> None:
    """runner 的预览入口：显示全部候选，Tab 切到第 2 个后 Enter，回调的是第 2 个候选。"""
    from wm.types import ArrangeRequest

    plan, windows = _plan_and_windows()
    request = ArrangeRequest(work_area=WORK_AREA, windows=windows)
    confirmed: list[object] = []
    cancelled: list[bool] = []
    grabber = _FakeGrabber()
    view = ap.show_arrange_preview(
        plan, request, confirmed.append, lambda: cancelled.append(True), hotkeys=grabber
    )
    assert view.isVisible()
    assert view.candidate_count == len(plan.candidates) >= 2
    view.handle_key(Qt.Key.Key_Tab)
    view.handle_key(Qt.Key.Key_Return)
    assert confirmed == [plan.candidates[1]]
    assert not cancelled and not view.isVisible()

    view2 = ap.show_arrange_preview(
        plan, request, confirmed.append, lambda: cancelled.append(True), hotkeys=grabber
    )
    view2.handle_key(Qt.Key.Key_Escape)
    assert cancelled == [True]
    view2.deleteLater()


def test_paint_during_card_fade_raises_nothing(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """回归：淡入途中真正绘制不能抛异常。

    Qt 会吞掉 ``paintEvent`` 里的 Python 异常，只在 stderr 打印，pytest 看不出来；
    所以这里临时挂 ``sys.excepthook`` 抓它（曾因绘制出错，真机第一次预览就黑屏）。
    """
    import sys

    errors: list[BaseException] = []
    monkeypatch.setattr(sys, "excepthook", lambda _t, v, _tb: errors.append(v))
    monkeypatch.setattr(motion, "animations_enabled", lambda: True)
    monkeypatch.setattr(motion, "rich_motion", lambda: True)
    plan, windows = _plan_and_windows()
    view = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    view.set_candidate(1)
    view.grab()  # 同步绘制一帧（卡片正在淡入）
    qapp.processEvents()
    assert not errors, errors
    view.hide_preview()
    view.deleteLater()


def test_hud_raised_after_overlay_show(qapp: QApplication, monkeypatch: pytest.MonkeyPatch) -> None:
    events: list[str] = []
    original_show = ArrangePreviewOverlay.show
    original_raise = ap._HudPanel.raise_  # noqa: SLF001

    def show(view: ArrangePreviewOverlay) -> None:
        events.append("overlay")
        original_show(view)

    def raise_hud(hud: ap._HudPanel) -> None:
        events.append("hud")
        original_raise(hud)

    monkeypatch.setattr(ArrangePreviewOverlay, "show", show)
    monkeypatch.setattr(ap._HudPanel, "raise_", raise_hud)  # noqa: SLF001
    plan, windows = _plan_and_windows()
    view = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    assert events.index("overlay") < events.index("hud")
    view.hide_preview()


def test_edit_is_confirmed_and_cancelled_without_mutating_original(
    qapp: QApplication, no_animations: None
) -> None:
    from wm.types import ArrangeRequest

    plan, windows = _plan_and_windows()
    confirmed: list[LayoutCandidate] = []
    request = ArrangeRequest(work_area=WORK_AREA, windows=windows)
    view = ap.show_arrange_preview(
        plan, request, confirmed.append, lambda: None, hotkeys=_FakeGrabber()
    )
    original = plan.candidates[0].placements[0]
    changed = Rect(50, 50, original.rect.width, original.rect.height)
    view.edit_rects({original.hwnd: changed})
    view.handle_key(Qt.Key.Key_Return)
    assert confirmed[0].placements[0].rect == changed
    assert plan.candidates[0].placements[0] == original
    view = ap.show_arrange_preview(
        plan, request, confirmed.append, lambda: None, hotkeys=_FakeGrabber()
    )
    view.edit_rects({original.hwnd: changed})
    view.handle_key(Qt.Key.Key_Escape)
    assert len(confirmed) == 1


def test_mask_is_painted_before_cards(qapp: QApplication, no_animations: None) -> None:
    from PySide6.QtGui import QColor, QPainter

    class CardArt:
        def paint(self, painter: QPainter, boxes: object, selected: object, theme: object) -> None:
            painter.fillRect(10, 10, 30, 30, QColor("white"))

    plan, windows = _plan_and_windows()
    view = ArrangePreviewOverlay(hotkeys=_FakeGrabber())
    view.show_plan(plan, windows, WORK_AREA, screens=SCREENS_100)
    view._art = CardArt()  # type: ignore[assignment]  # noqa: SLF001
    image = view.grab().toImage()
    assert image.pixelColor(20, 20) == QColor("white")
    assert image.pixelColor(50, 50) != QColor("white")
    view.hide_preview()
