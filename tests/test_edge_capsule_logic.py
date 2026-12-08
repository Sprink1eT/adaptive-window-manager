"""边缘隐藏条纯几何、停靠吸附与状态机控制器单元测试（Linux offscreen 可运行）。"""

from __future__ import annotations

import math
import os
from collections.abc import Iterator

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PySide6.QtWidgets import QApplication  # noqa: E402

from wm.types import (  # noqa: E402
    Anchor,
    MonitorInfo,
    Profile,
    ProfileKey,
    ProfileSource,
    Rect,
    WindowInfo,
)
from wm.ui.edge_capsule_logic import (  # noqa: E402
    CapsuleController,
    CapsulePhase,
    DockState,
    Point,
    TargetInfo,
    allows_target_capture,
    capsule_hot_zone,
    expanded_rect,
    hidden_rect,
    hover_rect,
    is_private_process,
    is_target_fullscreen,
    snap_dock_after_drag,
    target_from_window,
)


@pytest.fixture(scope="module")
def qapp() -> Iterator[QApplication]:
    existing = QApplication.instance()
    app = existing if isinstance(existing, QApplication) else QApplication([])
    yield app


def _make_window(
    *,
    hwnd: int = 101,
    process_name: str = "msedge.exe",
    title: str = "Docs",
    rect: Rect | None = None,
    resolution: tuple[int, int] = (2560, 1440),
) -> WindowInfo:
    monitor = MonitorInfo(
        handle=1,
        work_area=Rect(0, 0, resolution[0], resolution[1] - 48),
        dpi=96,
        resolution=resolution,
    )
    return WindowInfo(
        hwnd=hwnd,
        process_name=process_name,
        class_name="Chrome_WidgetWin_1",
        title=title,
        rect=rect if rect is not None else Rect(100, 100, 1200, 800),
        monitor=monitor,
        min_size=(400, 300),
    )


def test_hidden_rect_left_and_right_docking() -> None:
    screen = Rect(0, 0, 2560, 1392)
    right_rect = hidden_rect(screen, DockState(edge="right", y_ratio=0.5), thickness=8, length=56)
    assert right_rect == Rect(x=2552, y=668, width=8, height=56)

    left_rect = hidden_rect(screen, DockState(edge="left", y_ratio=0.5), thickness=8, length=56)
    assert left_rect == Rect(x=0, y=668, width=8, height=56)

    # 非主屏（带正偏移原点）也必须对齐到对应屏幕边缘
    second = Rect(2560, 100, 1920, 1000)
    clamped = hidden_rect(second, DockState(edge="right", y_ratio=1.5), thickness=8, length=56)
    assert clamped.x == 2560 + 1920 - 8
    # y_ratio 被夹紧到 0.9 -> center = 100 + 900 = 1000
    assert clamped.y == 1000 - 28

    nan_rect = hidden_rect(screen, DockState(edge="right", y_ratio=math.nan))
    assert nan_rect == hidden_rect(screen, DockState(edge="right", y_ratio=0.65))


def test_hover_rect_bulges_inward_and_magnetically_tracks_cursor_y() -> None:
    screen = Rect(0, 0, 1920, 1000)
    dock_right = DockState(edge="right", y_ratio=0.5)
    base = hidden_rect(screen, dock_right)
    hovered_far = hover_rect(screen, dock_right, cursor_y=base.y + 500)
    assert hovered_far.width == base.width + 4
    assert hovered_far.x + hovered_far.width == screen.x + screen.width
    assert hovered_far.y - base.y == 8

    hovered_near = hover_rect(screen, dock_right, cursor_y=base.y + base.height // 2 - 6)
    assert hovered_near.y - base.y == -3

    dock_left = DockState(edge="left", y_ratio=0.5)
    left_hover = hover_rect(screen, dock_left, cursor_y=None)
    assert left_hover.x == screen.x
    assert left_hover.width == base.width + 4


def test_expanded_rect_respects_margin_and_avoid_bottom() -> None:
    screen = Rect(0, 0, 1920, 500)
    dock = DockState(edge="right", y_ratio=0.9)
    normal = expanded_rect(screen, dock, width=256, height=160, margin=8, avoid_bottom=0)
    assert normal.x == 1920 - 8 - 256
    assert normal.y + normal.height == 500 - 8

    avoided = expanded_rect(screen, dock, width=256, height=160, margin=8, avoid_bottom=140)
    assert avoided.y + avoided.height <= 500 - 140

    # 当 avoid_bottom 压缩可用高度小于期望卡片高度时，卡片必须缩高且不侵入底部禁区
    tight = expanded_rect(screen, dock, width=256, height=160, margin=8, avoid_bottom=350)
    assert tight.y >= 8
    assert tight.y + tight.height <= 500 - 350
    assert tight.height == 142

    extreme = expanded_rect(screen, dock, width=256, height=160, margin=8, avoid_bottom=495)
    assert extreme.height == 1
    assert extreme.y + extreme.height <= 500 - 495

    shifted = expanded_rect(
        Rect(2560, 100, 1920, 500), dock, width=256, height=160, margin=8, avoid_bottom=350
    )
    assert shifted.y >= 108
    assert shifted.y + shifted.height <= 100 + 500 - 350

    left_card = expanded_rect(screen, DockState(edge="left", y_ratio=0.5), width=256, height=160)
    assert left_card.x == 8


def test_snap_dock_after_drag_picks_nearest_edge_and_clamps_ratio() -> None:
    screen = Rect(100, 50, 1000, 1000)
    snap_left = snap_dock_after_drag(screen, Point(200, 20))
    assert snap_left == DockState(edge="left", y_ratio=0.1)

    snap_right = snap_dock_after_drag(screen, Point(950, 1200))
    assert snap_right == DockState(edge="right", y_ratio=0.9)

    # avoid_bottom 必须同时扣除胶囊下半高与悬停跟随偏移，整条不侵入 y=800 禁区
    snap_avoid = snap_dock_after_drag(screen, Point(950, 1000), avoid_bottom=250)
    assert snap_avoid.edge == "right"
    assert snap_avoid.y_ratio == pytest.approx(0.714)
    hidden = hidden_rect(screen, snap_avoid)
    hovered = hover_rect(screen, snap_avoid, cursor_y=1000)
    assert hidden.y + hidden.height <= screen.y + screen.height - 250
    assert hovered.y + hovered.height <= screen.y + screen.height - 250

    # 不计悬停偏移与奇数胶囊高度时同样贴合避让边界而不越界
    snap_exact = snap_dock_after_drag(
        screen, Point(950, 1000), avoid_bottom=250, capsule_length=57, hover_offset=0
    )
    odd_hidden = hidden_rect(screen, snap_exact, length=57)
    assert odd_hidden.y + odd_hidden.height == screen.y + screen.height - 250


def test_is_target_fullscreen() -> None:
    full_win = _make_window(rect=Rect(0, 0, 2560, 1440), resolution=(2560, 1440))
    assert is_target_fullscreen(full_win, is_maximized=False) is True
    assert is_target_fullscreen(full_win, is_maximized=True) is False

    normal_win = _make_window(rect=Rect(100, 100, 1200, 800), resolution=(2560, 1440))
    assert is_target_fullscreen(normal_win, is_maximized=False) is False


def test_privacy_and_target_metadata_never_allow_capture() -> None:
    assert is_private_process("WeChat.exe") is True
    assert is_private_process("weixin.exe") is True
    assert is_private_process("custom.exe", ("custom.exe",)) is True
    assert is_private_process("msedge.exe") is False

    wechat = _make_window(hwnd=22, process_name="WeChat.exe", title="文件传输助手")
    info = target_from_window(wechat)
    assert info.is_private is True
    assert info.app_name == "微信"
    assert info.title == "文件传输助手"
    assert allows_target_capture(info) is False

    unknown = TargetInfo(hwnd=33, app_name="未知", title="无", process_name="")
    assert allows_target_capture(unknown) is False

    profile = Profile(
        key=ProfileKey("msedge.exe", "Chrome_WidgetWin_1", None, (2560, 1440), 96),
        width=1280,
        height=860,
        anchor=Anchor.CENTER,
        source=ProfileSource.MANUAL,
        score=None,
        updated_at=1234.0,
    )
    edge = target_from_window(_make_window(), profile=profile)
    assert edge.cached is True
    assert edge.manual is True
    assert edge.last_size == (1280, 860)
    assert allows_target_capture(edge) is True


def test_controller_hover_click_and_leave_state_machine(qapp: QApplication) -> None:
    del qapp
    now = 0.0
    screen = Rect(0, 0, 1920, 1000)
    target = _make_window(hwnd=501, process_name="msedge.exe", title="GitHub")
    ctrl = CapsuleController(
        screen=screen,
        dock=DockState(edge="right", y_ratio=0.5),
        target_finder=lambda: target,
        clock=lambda: now,
    )
    phases: list[CapsulePhase] = []
    ctrl.phase_changed.connect(phases.append)

    assert ctrl.phase is CapsulePhase.HIDDEN
    hot = capsule_hot_zone(screen, ctrl.dock)
    center = Point(hot.x + hot.width // 2, hot.y + hot.height // 2)

    # 移入热区进入悬停态并吸附光标纵坐标
    ctrl.on_mouse(Point(center.x, center.y + 4))
    assert ctrl.phase is CapsulePhase.HOVER
    rect_hover = ctrl.current_rect()
    assert rect_hover is not None
    assert rect_hover == hover_rect(screen, ctrl.dock, cursor_y=center.y + 4)

    # 从悬停态移出热区立刻回弹
    ctrl.on_mouse(Point(500, 500))
    assert ctrl.phase is CapsulePhase.HIDDEN

    # 悬停后点击展开
    ctrl.on_mouse(center)
    assert ctrl.phase is CapsulePhase.HOVER
    ctrl.on_click()
    assert ctrl.phase is CapsulePhase.EXPANDED
    assert ctrl.current_target() is not None
    assert ctrl.current_target().hwnd == 501  # type: ignore[union-attr]

    # 移出展开卡片缓冲区，350 ms 内保持，超时后收起
    ctrl.on_mouse(Point(200, 200))
    assert ctrl.phase is CapsulePhase.EXPANDED
    now += 0.20
    ctrl.on_mouse(Point(200, 200))
    assert ctrl.phase is CapsulePhase.EXPANDED
    now += 0.20
    ctrl.on_mouse(Point(200, 200))
    assert ctrl.phase is CapsulePhase.HIDDEN
    assert phases == [
        CapsulePhase.HOVER,
        CapsulePhase.HIDDEN,
        CapsulePhase.HOVER,
        CapsulePhase.EXPANDED,
        CapsulePhase.HIDDEN,
    ]


def test_controller_hover_timeout_and_explicit_leave(qapp: QApplication) -> None:
    del qapp
    now = 0.0
    screen = Rect(0, 0, 1920, 1000)
    ctrl = CapsuleController(
        screen=screen,
        dock=DockState(edge="left", y_ratio=0.5),
        expand_on_hover=True,
        hover_delay_ms=180,
        clock=lambda: now,
    )
    hot = capsule_hot_zone(screen, ctrl.dock)
    pt = Point(hot.x + 2, hot.y + hot.height // 2)

    ctrl.on_mouse(pt)
    assert ctrl.phase is CapsulePhase.HOVER
    now += 0.10
    ctrl.on_mouse(pt)
    assert ctrl.phase is CapsulePhase.HOVER
    now += 0.10
    ctrl.on_mouse(pt)
    assert ctrl.phase is CapsulePhase.EXPANDED

    ctrl.on_leave()
    assert ctrl.phase is CapsulePhase.HIDDEN

    # 手动触发 on_hover_timeout 也可直接从悬停展开
    ctrl.on_mouse(pt)
    assert ctrl.phase is CapsulePhase.HOVER
    ctrl.on_hover_timeout()
    assert ctrl.phase is CapsulePhase.EXPANDED

    # hover_delay_ms <= 0 且开启 expand_on_hover 时进入热区立即展开
    instant = CapsuleController(
        screen=screen,
        dock=DockState(edge="left", y_ratio=0.5),
        expand_on_hover=True,
        hover_delay_ms=0,
    )
    instant.on_mouse(pt)
    assert instant.phase is CapsulePhase.EXPANDED


def test_controller_suppression_fullscreen_and_own_process_filter(
    qapp: QApplication,
) -> None:
    del qapp
    screen = Rect(0, 0, 1920, 1000)
    own_pid = 4242
    current_win = _make_window(hwnd=888, process_name="awm.exe", title="Capsule")
    is_fs = False

    ctrl = CapsuleController(
        screen=screen,
        target_finder=lambda: current_win,
        fullscreen_checker=lambda _w: is_fs,
        window_pid_finder=lambda hwnd: own_pid if hwnd == 888 else 9999,
        own_pid=own_pid,
        own_hwnds=[777],
    )
    # 过滤本进程窗口
    assert ctrl.refresh_target() is None

    # 切到普通第三方窗口
    current_win = _make_window(hwnd=900, process_name="wechat.exe", title="聊天")
    target = ctrl.refresh_target()
    assert target is not None
    assert target.hwnd == 900
    assert target.is_private is True
    assert allows_target_capture(target) is False

    # 全屏窗口触发避让态，退出全屏后回到 HIDDEN（不直接跳过延迟展开）
    ctrl.on_click()
    assert ctrl.phase is CapsulePhase.EXPANDED
    is_fs = True
    ctrl.refresh_target()
    assert ctrl.phase is CapsulePhase.SUPPRESSED
    assert ctrl.current_rect() is None

    ctrl.on_click()
    assert ctrl.phase is CapsulePhase.SUPPRESSED

    is_fs = False
    ctrl.refresh_target()
    assert ctrl.phase is CapsulePhase.HIDDEN

    # 外部抑制态（如排布预览中）不会因刷新到非全屏窗口而提前解除
    ctrl.set_suppressed(True)
    assert ctrl.phase is CapsulePhase.SUPPRESSED
    ctrl.refresh_target()
    assert ctrl.phase is CapsulePhase.SUPPRESSED
    ctrl.set_suppressed(False)
    assert ctrl.phase is CapsulePhase.HIDDEN


def test_controller_fullscreen_checker_with_optional_positional_arg(qapp: QApplication) -> None:
    del qapp
    screen = Rect(0, 0, 2560, 1440)
    received: list[int] = []
    full_win = _make_window(hwnd=601, rect=Rect(0, 0, 2560, 1440), resolution=(2560, 1440))
    normal_win = _make_window(hwnd=602, rect=Rect(100, 100, 1200, 800), resolution=(2560, 1440))
    active_win = normal_win

    def check_optional(win: TargetInfo | WindowInfo | None = None) -> bool:
        if win is not None:
            received.append(win.hwnd)
        return isinstance(win, WindowInfo) and is_target_fullscreen(win)

    ctrl = CapsuleController(
        screen=screen,
        target_finder=lambda: active_win,
        fullscreen_checker=check_optional,
    )
    ctrl.refresh_target()
    assert received == [602]
    assert ctrl.phase is CapsulePhase.HIDDEN

    active_win = full_win
    ctrl.refresh_target()
    assert received == [602, 601]
    assert ctrl.phase is CapsulePhase.SUPPRESSED

    # lambda 带默认参数同样能收到目标窗口并触发 SUPPRESSED
    lambda_ctrl = CapsuleController(
        screen=screen,
        target_finder=lambda: full_win,
        fullscreen_checker=lambda win=None: win is not None and is_target_fullscreen(win),
    )
    lambda_ctrl.refresh_target()
    assert lambda_ctrl.phase is CapsulePhase.SUPPRESSED

    # 仅关键字参数回调不可接收位置参数，仍走无参调用而不抛出 TypeError
    kw_ctrl = CapsuleController(
        screen=screen,
        target_finder=lambda: normal_win,
        fullscreen_checker=lambda *, flag=True: flag,
    )
    kw_ctrl.refresh_target()
    assert kw_ctrl.phase is CapsulePhase.SUPPRESSED


def test_controller_actions_drag_and_target_recheck(qapp: QApplication) -> None:
    del qapp
    screen = Rect(0, 0, 1920, 1000)
    current = TargetInfo(hwnd=10, app_name="Edge", title="One")
    ctrl = CapsuleController(screen=screen, target_finder=lambda: current)

    fits: list[int] = []
    arranges: list[bool] = []
    undos: list[bool] = []
    stacks: list[bool] = []
    settings_hits: list[bool] = []
    docks: list[DockState] = []

    ctrl.fit_requested.connect(fits.append)
    ctrl.arrange_requested.connect(lambda: arranges.append(True))
    ctrl.undo_requested.connect(lambda: undos.append(True))
    ctrl.cycle_stack_requested.connect(lambda: stacks.append(True))
    ctrl.settings_requested.connect(lambda: settings_hits.append(True))
    ctrl.dock_changed.connect(docks.append)

    ctrl.on_click()
    assert ctrl.trigger_fit() == 10
    assert fits == [10]

    # 若触发前后台目标已切换，首次复核只刷新卡片由用户再确认
    current = TargetInfo(hwnd=20, app_name="Code", title="Two")
    assert ctrl.trigger_fit() is None
    assert ctrl.current_target() == current
    assert fits == [10]
    assert ctrl.trigger_fit() == 20
    assert fits == [10, 20]

    ctrl.trigger_arrange()
    ctrl.trigger_undo()
    ctrl.trigger_cycle_stack()
    ctrl.trigger_settings()
    assert arranges == [True]
    assert undos == [True]
    assert stacks == [True]
    assert settings_hits == [True]

    snapped = ctrl.finish_drag(Point(15, 300))
    assert snapped == DockState(edge="left", y_ratio=0.3)
    assert docks == [snapped]
    # 停靠状态未变化时不重复发信号
    ctrl.finish_drag(Point(15, 300))
    assert len(docks) == 1

    # 设定底栏避让后，finish_drag 停靠的隐藏态与悬停态矩形均不得侵入禁区
    ctrl.set_avoid_bottom(250)
    ctrl.finish_drag(Point(1900, 1000))
    hidden_bottom_rect = ctrl.current_rect()
    assert hidden_bottom_rect is not None
    assert hidden_bottom_rect.y + hidden_bottom_rect.height <= screen.y + screen.height - 250
    hovered_bottom_rect = hover_rect(screen, ctrl.dock, cursor_y=1000)
    assert hovered_bottom_rect.y + hovered_bottom_rect.height <= screen.y + screen.height - 250


def test_controller_disable_and_dynamic_hwnd_registration(qapp: QApplication) -> None:
    del qapp
    win = _make_window(hwnd=333, process_name="msedge.exe")
    ctrl = CapsuleController(screen=Rect(0, 0, 1920, 1000), target_finder=lambda: win)
    ctrl.on_click()
    assert ctrl.phase is CapsulePhase.EXPANDED

    ctrl.set_enabled(False)
    assert ctrl.phase is CapsulePhase.HIDDEN
    assert ctrl.current_rect() is None
    ctrl.on_click()
    assert ctrl.phase is CapsulePhase.HIDDEN

    ctrl.set_enabled(True)
    ctrl.set_screen(Rect(0, 0, 1920, 500))
    ctrl.set_avoid_bottom(120)
    ctrl.set_dock(DockState(edge="right", y_ratio=0.9))
    hidden_before_expand = ctrl.current_rect()
    assert hidden_before_expand is not None
    assert hidden_before_expand.y + hidden_before_expand.height <= 500 - 120
    ctrl.on_click()
    rect = ctrl.current_rect()
    assert rect is not None
    assert rect.y + rect.height <= 500 - 120

    ctrl.register_own_hwnd(333)
    assert ctrl.refresh_target() is None


def test_avoid_bottom_reconciles_hidden_hover_and_hit_rect_without_drag(
    qapp: QApplication,
) -> None:
    del qapp
    screen = Rect(0, 0, 1920, 1000)
    dock = DockState(edge="right", y_ratio=0.9)

    # 1. 纯几何函数在 avoid_bottom=250 时均不得越过 y=750
    h_rect = hidden_rect(screen, dock, avoid_bottom=250)
    assert h_rect.y + h_rect.height <= 750
    hv_rect = hover_rect(screen, dock, cursor_y=960, avoid_bottom=250)
    assert hv_rect.y + hv_rect.height <= 750
    hot = capsule_hot_zone(screen, dock, avoid_bottom=250)
    assert hot.y + hot.height <= 750

    # 2. 构造时携带 avoid_bottom=250：隐藏态与命中区立刻避让
    ctrl = CapsuleController(screen=screen, dock=dock, avoid_bottom=250)
    init_rect = ctrl.current_rect()
    assert init_rect is not None
    assert init_rect.y + init_rect.height <= 750
    assert ctrl.hit_rect().y + ctrl.hit_rect().height <= 750

    # 3. 运行时 set_avoid_bottom 动态变化（无需重新拖拽）：避让并在归零后恢复原停靠位
    live = CapsuleController(screen=screen, dock=dock)
    assert live.current_rect() == hidden_rect(screen, dock)
    live.set_avoid_bottom(250)
    avoided_hidden = live.current_rect()
    assert avoided_hidden is not None
    assert avoided_hidden.y + avoided_hidden.height <= 750
    assert live.hit_rect().y + live.hit_rect().height <= 750

    # 悬停进入热区后，即使光标在最底端，悬停胶囊也不越界
    hit = live.hit_rect()
    live.on_mouse(Point(hit.x + hit.width // 2, hit.y + hit.height - 1))
    assert live.phase is CapsulePhase.HOVER
    avoided_hover = live.current_rect()
    assert avoided_hover is not None
    assert avoided_hover.y + avoided_hover.height <= 750

    live.on_click()
    assert live.phase is CapsulePhase.EXPANDED
    expanded = live.hit_rect()
    assert expanded.y + expanded.height == 750

    live.on_leave()
    live.set_avoid_bottom(0)
    assert live.dock == dock
    assert live.current_rect() == hidden_rect(screen, dock)

    # 4. 可用高度小于胶囊默认高度时，压缩胶囊高度而非突破 avoid_bottom 禁区
    tight_screen = Rect(0, 0, 1920, 500)
    tight_hidden = hidden_rect(tight_screen, dock, avoid_bottom=470)
    assert tight_hidden == Rect(x=1912, y=0, width=8, height=30)
    tight_hover = hover_rect(tight_screen, dock, cursor_y=450, avoid_bottom=470)
    assert tight_hover.y == 0
    assert tight_hover.y + tight_hover.height <= 30
    tight_hot = capsule_hot_zone(tight_screen, dock, avoid_bottom=470)
    assert tight_hot.y + tight_hot.height <= 30


@pytest.mark.parametrize("leave_buffer_px", [0, 12])
@pytest.mark.parametrize("avoid_bottom", [95, 120])
def test_hit_rect_extreme_avoid_bottom_keeps_positive_height(
    qapp: QApplication, leave_buffer_px: int, avoid_bottom: int
) -> None:
    del qapp
    screen = Rect(0, 0, 1000, 100)
    ctrl = CapsuleController(
        screen=screen,
        dock=DockState(edge="right", y_ratio=0.9),
        avoid_bottom=avoid_bottom,
        leave_buffer_px=leave_buffer_px,
    )
    ctrl.on_click()
    assert ctrl.phase is CapsulePhase.EXPANDED

    hit = ctrl.hit_rect()
    safe_bottom = max(screen.y + 1, screen.y + screen.height - avoid_bottom)
    assert hit.height >= 1
    assert hit.y < safe_bottom
    assert hit.y + hit.height <= safe_bottom
