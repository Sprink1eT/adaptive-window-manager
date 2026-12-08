"""边缘条宿主：把状态机 ``CapsuleController`` 和视图 ``EdgeCapsule`` 接起来，并管理生命周期。

职责（视图本身不关心这些）：

- 轮询光标，喂给状态机（边缘条窗口很窄，必须在窗口外也能感知“靠近”）；
- 同步屏幕 / 任务栏避让、全屏避让、``ResultToast`` / 排布预览出现时让位；
- 把拖动结果持久化到设置，把菜单按钮转成状态机信号；
- 启用 / 禁用 / 销毁。
"""

from __future__ import annotations

import ctypes
import logging
import sys
from collections.abc import Callable

from PySide6.QtCore import QObject, QPoint, Qt, QTimer, Signal
from PySide6.QtGui import QCursor, QGuiApplication
from PySide6.QtWidgets import QApplication

from wm import winapi
from wm.arrange._runner_request import is_fullscreen_window
from wm.settings import Settings
from wm.types import Rect, WindowInfo
from wm.ui import motion
from wm.ui.edge_capsule import EdgeCapsule
from wm.ui.edge_capsule_logic import (
    DEFAULT_LEAVE_BUFFER_PX,
    CapsuleController,
    CapsulePhase,
    DockState,
    EdgeSide,
    Point,
    TargetFinder,
    inflate_rect,
    point_in_rect,
)
from wm.ui.geometry import ScreenGeom, qt_screens

logger = logging.getLogger(__name__)

POLL_MS = motion.FRAME_MS * 2  # 光标轮询间隔：约 30 Hz，足够跟手又几乎不占 CPU
OUTSIDE_PX = 100_000  # “肯定在任何命中区之外”的偏移
REFRESH_EVERY = 16  # 每 N 次轮询刷新一次目标 / 全屏检测（约 0.5 s）

CursorProvider = Callable[[], Point]


def _win32_cursor() -> Point:
    """物理像素的光标位置（已开启 Per-Monitor-V2，GetCursorPos 返回物理坐标）。"""
    from ctypes import wintypes

    pt = wintypes.POINT()
    ctypes.windll.user32.GetCursorPos(ctypes.byref(pt))  # type: ignore[attr-defined,unused-ignore]
    return Point(int(pt.x), int(pt.y))


def default_cursor() -> Point:
    if sys.platform == "win32":
        return _win32_cursor()
    pos = QCursor.pos()
    return Point(pos.x(), pos.y())


def _window_pid(hwnd: int) -> int | None:
    """窗口所属进程 PID，用来排除本程序自己的窗口（设置页等）。"""
    if sys.platform != "win32":
        return None
    from ctypes import wintypes

    pid = wintypes.DWORD()
    ctypes.windll.user32.GetWindowThreadProcessId(  # type: ignore[attr-defined,unused-ignore]
        wintypes.HWND(hwnd), ctypes.byref(pid)
    )
    return int(pid.value) or None


def _primary_screen() -> tuple[list[ScreenGeom], ScreenGeom, int]:
    """主屏幕几何，以及底部被任务栏占掉的物理像素数（边缘条要避开它）。"""
    screens = qt_screens()
    primary = QGuiApplication.primaryScreen()
    geo = primary.geometry()
    screen = next((s for s in screens if (s.x, s.y) == (geo.x(), geo.y())), screens[0])
    taken = geo.bottom() - primary.availableGeometry().bottom()
    return screens, screen, max(0, round(taken * screen.dpr))


def _is_fullscreen(win: WindowInfo) -> bool:
    """全屏判定要排除最大化：自动隐藏任务栏时，最大化窗口的矩形也会铺满整个屏幕。"""
    return is_fullscreen_window(win, is_maximized=winapi.is_window_maximized(win.hwnd))


def _overlay_visible() -> bool:
    """结果提示或排布预览正在显示：边缘条让位，别叠在它们上面。"""
    from wm.ui.arrange_preview import ArrangePreviewOverlay
    from wm.ui.toast import ResultToast

    kinds = (ResultToast, ArrangePreviewOverlay)
    return any(isinstance(w, kinds) and w.isVisible() for w in QApplication.topLevelWidgets())


def _dock_of(settings: Settings) -> DockState:
    edge: EdgeSide = "left" if settings.floating_capsule_edge == "left" else "right"
    return DockState(edge, settings.floating_capsule_y_ratio)


class CapsuleHost(QObject):
    """边缘条的“控制 + 生命周期”。外部只需要连 ``controller`` 上的动作信号。"""

    enabled_changed = Signal(bool)

    def __init__(
        self,
        settings: Settings,
        *,
        persist: Callable[[], None],
        target_finder: TargetFinder | None = None,
        cursor_provider: CursorProvider = default_cursor,
        overlay_probe: Callable[[], bool] = _overlay_visible,
        fullscreen_checker: Callable[[WindowInfo], bool] | None = None,
    ) -> None:
        super().__init__()
        self._closed = False
        self._settings, self._persist = settings, persist
        self._cursor, self._overlay_probe = cursor_provider, overlay_probe
        self._polls = 0
        self._screen_geom: ScreenGeom
        self._overlay_hidden = False
        self.widget = EdgeCapsule()
        self.controller = CapsuleController(
            self,
            dock=_dock_of(settings),
            enabled=settings.floating_capsule_enabled,
            target_finder=target_finder or winapi.get_foreground_window,
            fullscreen_checker=fullscreen_checker or _is_fullscreen,
            window_pid_finder=_window_pid,
        )
        self.controller.register_own_hwnd(int(self.widget.winId()))
        self._timer = QTimer(self)
        self._timer.setInterval(POLL_MS)
        self._timer.timeout.connect(self._poll)
        self._connect()
        self.apply_settings(settings)

    def _connect(self) -> None:
        c, w = self.controller, self.widget
        c.phase_changed.connect(self._on_phase)
        c.dock_changed.connect(self._on_dock_changed)
        w.handle_clicked.connect(c.on_click)
        w.action_requested.connect(self._on_action)
        w.drag_moved.connect(w.follow_drag)
        w.drag_dropped.connect(self._on_dropped)

    # ------------------------------------------------------------------ 设置与开关

    @property
    def enabled(self) -> bool:
        return self._settings.floating_capsule_enabled

    def apply_settings(self, settings: Settings) -> None:
        """按设置同步启用状态、停靠与动画速度（设置页应用 / 启动时调用）。"""
        if self._closed:
            return
        self._settings = settings
        self.widget.set_speed(settings.motion_style_speed)
        self.controller.set_dock(_dock_of(settings))
        self._sync_screen()
        self.controller.set_enabled(settings.floating_capsule_enabled)
        if settings.floating_capsule_enabled:
            self.widget.set_phase(self.controller.phase)
            self._timer.start()
        else:
            self._timer.stop()
            self.widget.set_phase(CapsulePhase.SUPPRESSED)

    def set_enabled(self, enabled: bool) -> None:
        """显示 / 隐藏边缘条并持久化（托盘菜单与全局快捷键共用）。"""
        if self._closed or bool(enabled) == self.enabled:
            return
        self._settings.floating_capsule_enabled = bool(enabled)
        self._persist()
        self.apply_settings(self._settings)
        self.enabled_changed.emit(bool(enabled))

    def toggle(self) -> None:
        self.set_enabled(not self.enabled)

    def shutdown(self) -> None:
        """退出时停轮询、收起窗口并销毁（幂等）。"""
        if self._closed:
            return
        self._closed = True  # 先置位：之后状态机的回调、定时器都不再驱动窗口
        self._timer.stop()
        self.widget.dispose()  # 停帧时钟再销毁，否则 deleteLater 后每帧回调已删除的对象
        self.controller.set_enabled(False)
        self.widget.deleteLater()

    # ------------------------------------------------------------------ 屏幕与状态机

    def _sync_screen(self) -> None:
        screens, screen, taken = _primary_screen()
        self.controller.set_screen(screen.physical_rect())
        self.controller.set_avoid_bottom(taken)
        self.widget.configure(screens, screen, self.controller.dock, taken)
        self._screen_geom = screen

    def _on_phase(self, phase: CapsulePhase) -> None:
        if self.enabled and not self._closed:
            self.widget.set_phase(phase)

    def _on_dock_changed(self, dock: DockState) -> None:
        self._settings.floating_capsule_edge = dock.edge
        self._settings.floating_capsule_y_ratio = dock.y_ratio
        try:
            self._persist()
        except OSError:
            logger.warning("保存边缘条位置失败（忽略，下次启动恢复旧位置）")
        self._sync_screen()

    def _on_action(self, key: str) -> None:
        c = self.controller
        if key == "fit":
            c.trigger_fit()
        elif key == "arrange":
            c.trigger_arrange()
        elif key == "undo":
            c.trigger_undo()
        elif key == "stack":
            c.trigger_cycle_stack()
        elif key == "settings":
            c.trigger_settings()
        c.on_leave()  # 做完动作菜单就收起，别挡着用户看结果

    def _on_dropped(self, pos: QPoint) -> None:
        """拖动松手：换算成物理坐标交给状态机吸附到最近的边 / 高度。"""
        if self._closed or self.widget.is_expanded:
            return
        s = self._screen_geom
        phys = Point(round(s.x + (pos.x() - s.x) * s.dpr), round(s.y + (pos.y() - s.y) * s.dpr))
        self.controller.finish_drag(phys)
        self._sync_screen()
        self.widget.reset_position()  # 位置没变（落回原处）也要让窗口回到贴边位置

    # ------------------------------------------------------------------ 轮询

    def _widget_physical_rect(self) -> Rect:
        s, g = self._screen_geom, self.widget.geometry()
        return Rect(
            round(s.x + (g.x() - s.x) * s.dpr),
            round(s.y + (g.y() - s.y) * s.dpr),
            round(g.width() * s.dpr),
            round(g.height() * s.dpr),
        )

    def _effective_pos(self, pos: Point) -> Point:
        """光标在自己的（按 DPI 放大的）窗口内时，让状态机认为它在自己的热区里。

        状态机的热区 / 菜单尺寸按固定物理像素算，高 DPI 下与实际窗口略有出入，
        不做这一步，鼠标明明停在菜单上却会被判成“已离开”而收起。
        """
        own = inflate_rect(
            self._widget_physical_rect(), round(DEFAULT_LEAVE_BUFFER_PX * self._screen_geom.dpr)
        )
        phase = self.controller.phase
        if phase is CapsulePhase.SUPPRESSED:
            return pos
        if not point_in_rect(pos, own):
            return self._leave_pos() if phase is CapsulePhase.EXPANDED else pos
        zone = self.controller.hit_rect()
        return Point(zone.x + zone.width // 2, zone.y + zone.height // 2)

    def _leave_pos(self) -> Point:
        """展开态光标已移出可视菜单：状态机的展开尺寸是固定值，与实际菜单不一致，

        所以这里直接给一个必在其命中区之外的点，让“离开收起”按实际可视菜单判定。
        """
        zone = self.controller.hit_rect()
        return Point(zone.x - OUTSIDE_PX, zone.y - OUTSIDE_PX)

    def _sync_overlay(self) -> None:
        hidden = self._overlay_probe()
        if hidden != self._overlay_hidden:
            self._overlay_hidden = hidden
            self.controller.set_suppressed(hidden)

    def _poll(self) -> None:
        if self._closed:
            return
        if self.widget.dragging:
            if not QGuiApplication.mouseButtons() & Qt.MouseButton.LeftButton:
                self.widget.handle.cancel_drag()  # 松开事件丢了：别让状态机一直冻结
            return
        self._polls += 1
        self._sync_overlay()
        if self._polls % REFRESH_EVERY == 0:
            self._refresh()
        pos = self._cursor()
        self.widget.set_cursor_y(pos.y)
        self.controller.on_mouse(self._effective_pos(pos))

    def _refresh(self) -> None:
        """周期刷新：目标窗口 / 全屏检测（全屏视频时隐藏），并跟随任务栏 / 分辨率变化。"""
        self.controller.refresh_target()
        self._sync_screen()
