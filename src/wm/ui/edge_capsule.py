"""边缘隐藏条与弹性飞出菜单（视图层）。

形态（状态机在 ``edge_capsule_logic.CapsuleController``，本文件只负责“看起来怎么样”）：

1. **隐藏态**：贴屏幕左 / 右边的细胶囊，低不透明度，中间一列由小到大的圆点作为应用简标；
2. **悬停态**：朝屏幕内侧微微鼓出，纵向轻轻吸附光标（空间弹簧 fast，阻尼大）；
3. **点击**：高光（``accent_container``）自上而下扫过一次，紧接着条体用弹性弹簧展开成菜单，
   5 个按钮错峰淡入；鼠标离开后反向弹回。

铁律：窗口带 ``WindowDoesNotAcceptFocus`` + ``WA_ShowWithoutActivating``，点什么都不抢前台窗口焦点。
动画只用 ``motion`` 的弹簧令牌，并随 ``Settings.motion_style_speed`` 缩放；
系统关动画 / 远程会话 / 掉帧降级（``rich_motion()`` 为假）时直接显隐，不播弹簧与高光；
系统关“透明效果”时低不透明度改成不透明的混合色。
"""

from __future__ import annotations

from typing import Final

from PySide6.QtCore import QPoint, QPointF, QRectF, Qt, Signal
from PySide6.QtGui import (
    QColor,
    QHideEvent,
    QPainter,
    QPainterPath,
    QPaintEvent,
    QResizeEvent,
)
from PySide6.QtWidgets import QWidget

from wm.ui import motion
from wm.ui._edge_capsule_paint import body_color, lerp, paint_logo, paint_sweep
from wm.ui._edge_capsule_parts import (
    HANDLE_HINT_COLLAPSED,
    HANDLE_HINT_EXPANDED,
    MENU_ACTIONS,
    MENU_GAP,
    MENU_H,
    MENU_PAD,
    MENU_ROW_H,
    MENU_W,
    CapsuleHandle,
    MenuButton,
    capsule_window_flags,
    logical_targets,
    notify_expanded,
)
from wm.ui.edge_capsule_logic import CapsulePhase, DockState
from wm.ui.geometry import ScreenGeom
from wm.ui.theme import Theme, flatten
from wm.ui.theme_manager import current_theme
from wm.ui.tokens import SHAPE
from wm.ui.widgets import ThemeAware

PROGRESS: Final[float] = 100.0  # 悬停 / 展开进度的数值范围；弹簧静止阈值按像素设计，放大后更精确
SWEEP_HANDOFF: Final[float] = 0.55  # 高光扫到这个比例就开始展开，让两段动画“紧接着”
HOVER_ROUNDNESS: Final[float] = 0.7  # 悬停时圆角缩到胶囊半径的比例（“圆角形变”）


class EdgeCapsule(QWidget, ThemeAware):
    """边缘条窗口。外部通过 ``configure`` / ``set_phase`` / ``set_cursor_y`` 驱动。"""

    handle_clicked = Signal()  # 点击（含 UIA Invoke）条体
    action_requested = Signal(str)  # 菜单按钮：fit / arrange / undo / stack / settings
    drag_moved = Signal(QPoint)  # 拖动中，全局逻辑坐标
    drag_dropped = Signal(QPoint)  # 松手，全局逻辑坐标

    def __init__(self) -> None:
        super().__init__(None, capsule_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setMouseTracking(True)
        self.setWindowTitle("自适应窗口管理器 - 边缘条")
        self._theme: Theme = current_theme()
        self._screens: list[ScreenGeom] = []
        self._screen: ScreenGeom | None = None
        self._dock = DockState()
        self._avoid_bottom = 0
        self._cursor_y: int | None = None
        self._phase = CapsulePhase.HIDDEN
        self._speed = "normal"
        self._sweep_armed = False
        self._expand_pending = False
        self._hover = motion.make_spring("spatial", "fast")  # 0–PROGRESS
        self._expand = motion.make_spring("bouncy", "soft")  # 0–PROGRESS，带过冲
        self._follow = motion.make_spring("spatial", "fast")  # 悬停吸附的纵向偏移（逻辑像素）
        self._sweep = motion.make_spring("effects", "default")  # 0–1
        self._alphas = [motion.make_spring("effects", "default") for _ in MENU_ACTIONS]
        self._delays = [0.0] * len(MENU_ACTIONS)
        self._clock_id: int | None = None
        self._disposed = False
        self._targets = (QRectF(), QRectF(), QRectF())

        self.handle = CapsuleHandle(self)
        self.handle.clicked.connect(self._on_handle_clicked)
        self.handle.dragged.connect(self.drag_moved)
        self.handle.dropped.connect(self.drag_dropped)
        self.handle.drag_enabled = True
        self.buttons: dict[str, MenuButton] = {}
        for key, obj, text, name, icon in MENU_ACTIONS:
            btn = MenuButton(key, obj, text, name, icon)
            btn.setParent(self)
            btn.clicked.connect(lambda _c=False, k=key: self.action_requested.emit(k))
            btn.hide()
            self.buttons[key] = btn
        self._watch_theme()

    # ------------------------------------------------------------------ 对外接口

    @property
    def phase(self) -> CapsulePhase:
        return self._phase

    @property
    def is_expanded(self) -> bool:
        return self._phase is CapsulePhase.EXPANDED

    @property
    def dragging(self) -> bool:
        return self.handle.is_dragging

    def configure(
        self,
        screens: list[ScreenGeom],
        screen: ScreenGeom,
        dock: DockState,
        avoid_bottom: int,
    ) -> None:
        """设置所在屏幕 / 停靠状态；贴边几何变化后让窗口移到新目标（静止态直接对齐）。"""
        avoid_bottom = max(0, avoid_bottom)
        key = (screen, dock, avoid_bottom)
        if key == (self._screen, self._dock, self._avoid_bottom):
            return  # 宿主会周期性同步屏幕，没变化就别重算 / 唤醒动画时钟
        self._screens, self._screen = screens, screen
        self._dock, self._avoid_bottom = dock, avoid_bottom
        self._retarget_geometry()

    def follow_drag(self, pos: QPoint) -> None:
        """拖动中：窗口中心跟着光标走（不走弹簧，保证跟手）。"""
        if self.is_expanded:
            return
        self._stop_animation()
        self.move(pos.x() - self.width() // 2, pos.y() - self.height() // 2)

    def reset_position(self) -> None:
        """拖动松手后（无论停靠是否变化）回到贴边位置。"""
        self._retarget_geometry()
        self._apply()

    def set_speed(self, speed: str) -> None:
        """动画速度档（``Settings.motion_style_speed``）。"""
        self._speed = speed

    def set_cursor_y(self, y: int | None) -> None:
        """物理像素的光标纵坐标；悬停态用它计算吸附偏移。"""
        if y == self._cursor_y:
            return
        self._cursor_y = y
        if self._phase is CapsulePhase.HOVER:
            self._retarget_geometry()

    def set_phase(self, phase: CapsulePhase) -> None:
        """跟随状态机阶段：``SUPPRESSED`` 隐藏窗口，其余阶段播放对应动画。"""
        if self._disposed:
            return
        previous, self._phase = self._phase, phase
        if phase is CapsulePhase.SUPPRESSED:
            self._stop_animation()
            self.hide()
            return
        if not self.isVisible():
            # 先把几何算好再显示，否则 rich_motion 下首帧会闪现在默认的 (0, 0, 100, 30)
            self._retarget_geometry()
            self._snap_all(phase)
            self._apply()
            self.show()
        self._retarget_geometry()
        self._start_phase_motion(previous, phase)
        self.handle.drag_enabled = phase is not CapsulePhase.EXPANDED  # 展开态不许拖动
        if (previous is CapsulePhase.EXPANDED) != (phase is CapsulePhase.EXPANDED):
            self._announce_expanded(phase is CapsulePhase.EXPANDED)

    # ------------------------------------------------------------------ 状态与目标

    def _announce_expanded(self, expanded: bool) -> None:
        self.handle.setAccessibleDescription(
            HANDLE_HINT_EXPANDED if expanded else HANDLE_HINT_COLLAPSED
        )
        notify_expanded(self.handle, expanded)

    def _retarget_geometry(self) -> None:
        if self._screen is None:
            return
        phys = logical_targets(
            self._screens, self._screen, self._dock, self._cursor_y, self._avoid_bottom
        )
        self._targets = tuple(QRectF(r.x, r.y, r.width, r.height) for r in phys)  # type: ignore[assignment]
        hid, hov, _exp = self._targets
        self._follow.retarget(hov.y() - hid.y() if self._phase is CapsulePhase.HOVER else 0.0)
        if motion.rich_motion():
            self._ensure_clock()
        else:
            self._follow.snap()
            self._apply()

    def _goal(self, phase: CapsulePhase) -> tuple[float, float]:
        """阶段对应的 (悬停进度, 展开进度) 目标。"""
        if phase is CapsulePhase.EXPANDED:
            return PROGRESS, PROGRESS
        return (PROGRESS if phase is CapsulePhase.HOVER else 0.0), 0.0

    def _snap_all(self, phase: CapsulePhase) -> None:
        hover, expand = self._goal(phase)
        self._hover.snap(hover)
        self._expand.snap(expand)
        self._follow.snap()  # 贴到当前目标（悬停时是吸附偏移，其余为 0）
        self._sweep.snap(0.0)
        for spring in self._alphas:
            spring.snap(1.0 if phase is CapsulePhase.EXPANDED else 0.0)

    def _start_phase_motion(self, previous: CapsulePhase, phase: CapsulePhase) -> None:
        hover, expand = self._goal(phase)
        if not motion.rich_motion():
            self._snap_all(phase)
            self._sweep_armed = self._expand_pending = False
            self._apply()
            return
        self._hover.retarget(hover)
        expanding = phase is CapsulePhase.EXPANDED
        if expanding and self._sweep_armed:
            self._sweep.snap(0.0)
            self._sweep.retarget(1.0)
            self._expand_pending = True  # 等高光扫过一半再弹出，见 ``_tick``
        else:
            self._expand_pending = False
            self._expand.retarget(expand)
            self._stagger_buttons(expanding)
        if not expanding:
            self._sweep.snap(0.0)
        self._sweep_armed = False
        self._ensure_clock()

    def _stagger_buttons(self, expanding: bool) -> None:
        count = len(self._alphas)
        for i, spring in enumerate(self._alphas):
            spring.retarget(1.0 if expanding else 0.0)
            self._delays[i] = motion.stagger_delay(i, count) if expanding else 0.0

    # ------------------------------------------------------------------ 动画循环

    def dispose(self) -> None:
        """销毁前调用：停动画时钟、隐藏并拒绝之后的一切驱动（幂等）。"""
        self._disposed = True
        self._stop_animation()
        self.hide()

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802
        self._stop_animation()  # 隐藏后不需要帧时钟，也避免销毁后还被每帧回调
        super().hideEvent(event)

    def _ensure_clock(self) -> None:
        if self._disposed:
            return
        if self._clock_id is None:
            self._clock_id = motion.FrameClock.shared().subscribe(self._tick)

    def _stop_animation(self) -> None:
        if self._clock_id is not None:
            motion.FrameClock.shared().unsubscribe(self._clock_id)
            self._clock_id = None

    def _tick(self, dt: float) -> None:
        if self._disposed or not self.isVisible():
            self._stop_animation()
            return
        # 速度档是“时长倍率”（快 0.6× 时长更短），弹簧要更快就得让时间推进更快，所以是除而不是乘
        dt /= motion.speed_scale(self._speed)
        for spring in (self._hover, self._expand, self._follow, self._sweep):
            spring.step(dt)
        if self._expand_pending and self._sweep.value >= SWEEP_HANDOFF:
            self._expand_pending = False
            self._expand.retarget(PROGRESS)
            self._stagger_buttons(True)
        for i, spring in enumerate(self._alphas):
            if self._delays[i] > 0.0:
                self._delays[i] = max(0.0, self._delays[i] - dt)
            else:
                spring.step(dt)
        self._apply()
        if self._all_at_rest():
            self._stop_animation()

    def _all_at_rest(self) -> bool:
        springs = (self._hover, self._expand, self._follow, self._sweep, *self._alphas)
        return (
            not self._expand_pending and all(s.at_rest for s in springs) and not any(self._delays)
        )

    def _on_handle_clicked(self) -> None:
        self._sweep_armed = self._phase is not CapsulePhase.EXPANDED and motion.rich_motion()
        self.handle_clicked.emit()
        self._sweep_armed = False  # 状态机没展开（如被抑制）时别把标记留到下一次

    # ------------------------------------------------------------------ 几何与布局

    def _compose_rect(self) -> QRectF:
        hid, hov, exp = self._targets
        if hid.isNull():
            return QRectF(self.geometry())
        h = max(0.0, self._hover.value / PROGRESS)
        e = self._expand.value / PROGRESS
        bump = hov.width() - hid.width()
        left = hid.left() - (h * bump if self._dock.edge == "right" else 0.0)
        right = hid.right() + (h * bump if self._dock.edge == "left" else 0.0)
        top = hid.top() + self._follow.value
        bottom = top + hid.height()
        rect = QRectF(
            QPointF(lerp(left, exp.left(), e), lerp(top, exp.top(), e)),
            QPointF(lerp(right, exp.right(), e), lerp(bottom, exp.bottom(), e)),
        )
        return self._clamp_to_edge(rect)

    def _clamp_to_edge(self, rect: QRectF) -> QRectF:
        """弹性过冲不许把窗口推出屏幕边缘（贴边那一侧始终对齐）。"""
        hid = self._targets[0]
        if self._dock.edge == "right":
            rect.setRight(min(rect.right(), hid.right()))
        else:
            rect.setLeft(max(rect.left(), hid.left()))
        return rect

    def _apply(self) -> None:
        rect = self._compose_rect()
        if rect.isNull():
            return
        new = rect.toAlignedRect()
        if new.size().isEmpty():
            return
        if new != self.geometry():
            self.setGeometry(new)
        self.handle.setGeometry(0, 0, new.width(), new.height())
        self._layout_buttons()
        self.update()

    def resizeEvent(self, event: QResizeEvent) -> None:  # noqa: N802
        super().resizeEvent(event)
        self.handle.setGeometry(0, 0, self.width(), self.height())

    def _layout_buttons(self) -> None:
        """按钮相对“贴边那一侧”固定：窗口长大时像是被慢慢揭开，而不是被挤压。"""
        w, h = self.width(), self.height()
        x0 = w - MENU_W + MENU_PAD if self._dock.edge == "right" else MENU_PAD
        y0 = round((h - MENU_H) / 2) + MENU_PAD
        show = self._phase is CapsulePhase.EXPANDED or any(a.value > 0.01 for a in self._alphas)
        for i, btn in enumerate(self.buttons.values()):
            btn.alpha = max(0.0, min(1.0, self._alphas[i].value))
            btn.setGeometry(x0, y0 + i * (MENU_ROW_H + MENU_GAP), MENU_W - 2 * MENU_PAD, MENU_ROW_H)
            if btn.isVisible() != show:
                btn.setVisible(show)
            btn.update()

    # ------------------------------------------------------------------ 主题与绘制

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        for btn in getattr(self, "buttons", {}).values():
            btn.set_theme(theme)
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        h = max(0.0, min(1.0, self._hover.value / PROGRESS))
        e = max(0.0, min(1.0, self._expand.value / PROGRESS))
        w, ht = float(self.width()), float(self.height())
        if w < 1.0 or ht < 1.0:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        half = min(w, ht) / 2
        pill = half * lerp(1.0, HOVER_ROUNDNESS, h * (1.0 - e))
        radius = min(half, lerp(pill, float(SHAPE["xl"]), e))
        body = QPainterPath()
        body.addRoundedRect(QRectF(0.5, 0.5, w - 1, ht - 1), radius, radius)
        p.fillPath(body, body_color(self._theme, h, e))
        if e > 0.2:
            p.setPen(QColor(flatten(self._theme.p.flyout_stroke, self._theme.p.flyout)))
            p.drawPath(body)
        paint_sweep(p, body, ht, self._sweep.value, self._theme)
        paint_logo(p, w, ht, 1.0 - e, self._theme, self._dock.edge, self._targets[0].width())
        p.end()
