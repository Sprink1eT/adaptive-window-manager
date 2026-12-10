"""排布预览浮层的状态、动画和输入处理。"""

import logging
from collections.abc import Mapping, Sequence
from functools import partial

from PySide6.QtCore import QEasingCurve, QPointF, QRectF, Qt, Signal
from PySide6.QtGui import (
    QColor,
    QHideEvent,
    QKeyEvent,
    QPainter,
    QPaintEvent,
    QPen,
)

from wm.types import (
    ArrangePlan,
    ArrangeWindowInput,
    LayoutCandidate,
    Rect,
    WindowRole,
)
from wm.ui import motion
from wm.ui._arrange_preview_a11y import CardAccessors
from wm.ui._arrange_preview_card import _PreviewArt
from wm.ui._arrange_preview_common import (
    _DIRECTIONS,
    _KEY_BINDINGS,
    _TRAIL_LEN,
    _TRAIL_RADIUS,
    NUDGE_PX,
    SLIDE_CURVE,
    SLIDE_SPEED,
    GhostBox,
    KeyGrabber,
    build_boxes,
    default_selection,
    dim_alpha,
    key_action,
    neighbor_index,
    preview_window_flags,
)
from wm.ui._arrange_preview_drag import (
    nudge,
)
from wm.ui._arrange_preview_icons import AppIconCache
from wm.ui._arrange_preview_panel import _HudPanel
from wm.ui._arrange_preview_pointer import PointerMixin
from wm.ui.arrange_preview_geom import Layout, commit_user_edit
from wm.ui.geometry import ScreenGeom, physical_to_logical_rect, qt_screens
from wm.ui.theme import Theme, with_alpha
from wm.ui.theme_manager import theme_manager
from wm.ui.widgets import ThemeAware

logger = logging.getLogger(__name__)

# --------------------------------------------------------------------------- 浮层


class ArrangePreviewOverlay(PointerMixin, ThemeAware):
    """排布预览浮层：桌面压暗 + 幽灵框 + 底部提示面板。

    Signals:
        accepted (int): 用户按 Enter / 点“应用”，参数是候选序号。
        cancelled (): 用户按 Esc / 点“取消”。
        candidate_changed (int): Tab / Shift+Tab 切换候选后发出，参数是新序号。
        role_change_requested (int, WindowRole): 请求把选中窗口改成指定角色。
        lock_requested (int): 请求锁定选中窗口。
        exclude_requested (int): 请求排除选中窗口。

    角色 / 锁定 / 排除只是**请求**：由调用方重新求解后再 ``show_plan`` 一次。
    """

    accepted = Signal(int)
    cancelled = Signal()
    candidate_changed = Signal(int)
    role_change_requested = Signal(int, WindowRole)
    lock_requested = Signal(int)
    exclude_requested = Signal(int)

    def __init__(self, hotkeys: KeyGrabber | None = None) -> None:
        super().__init__(None, preview_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 排布预览")
        self._hotkeys = hotkeys
        self._grabber: KeyGrabber | None = None
        self._registered: list[str] = []
        self._plan: ArrangePlan | None = None
        self._layouts: list[Layout] = []
        self.accepted_candidate: LayoutCandidate | None = None
        self._windows: dict[int, ArrangeWindowInput] = {}
        self._screens: list[ScreenGeom] = []
        self._area: Rect = Rect(0, 0, 0, 0)  # 工作区（逻辑坐标）
        self._work_area: Rect = Rect(0, 0, 0, 0)  # 工作区（物理像素），拖动 / 微调的边界
        self._init_pointer()
        self._icons = AppIconCache()
        self._accessors = CardAccessors(self)
        self._closing = False
        self._index = 0
        self._boxes: tuple[GhostBox, ...] = ()
        self._selected: int | None = None
        self._shown: dict[int, QRectF] = {}  # 当前画在屏幕上的矩形（动画中间态）
        self._trails: dict[int, list[QPointF]] = {}  # 蜂群：每个窗口一个带拖尾的点
        self._from: dict[int, QRectF] = {}
        self._to: dict[int, QRectF] = {}
        self._art = _PreviewArt()
        self._theme = theme_manager().theme
        self._slide = motion.make_animation(self, 0.0, 1.0, speed=SLIDE_SPEED, curve=SLIDE_CURVE)
        self._slide.valueChanged.connect(self._on_slide)
        self._slide.finished.connect(self._clear_trails)
        self._delays_ms: dict[int, float] = {}
        self._slide_ms = float(motion.duration(SLIDE_SPEED))
        self._hud: _HudPanel | None = None
        # 入场 / 退场只做淡入淡出（v0.3）；弹性飞入随 v0.4 液态玻璃前端一起做
        self._fade = motion.make_animation(self, 0.0, 1.0, speed="fast", curve="decelerate")
        self._fade.valueChanged.connect(self._on_fade)
        self._fade.finished.connect(self._on_fade_finished)
        self._watch_theme()

    # -- 只读状态（测试与日志用） ------------------------------------------

    @property
    def candidate_index(self) -> int:
        return self._index

    @property
    def candidate_count(self) -> int:
        return len(self._plan.candidates) if self._plan is not None else 0

    @property
    def boxes(self) -> tuple[GhostBox, ...]:
        """当前候选的幽灵框（只读）。"""
        return self._boxes

    @property
    def selected_hwnd(self) -> int | None:
        return self._selected

    @property
    def hud(self) -> _HudPanel | None:
        """已创建的提示面板（未创建时为 ``None``）。"""
        return self._hud

    @property
    def registered_hotkeys(self) -> tuple[str, ...]:
        """预览期间已注册的临时热键名。"""
        return tuple(self._registered)

    def current_candidate(self) -> LayoutCandidate | None:
        if self._plan is None or not self._plan.candidates:
            return None
        return self._layouts[self._index].candidate

    def selected_box(self) -> GhostBox | None:
        for box in self._boxes:
            if box.hwnd == self._selected:
                return box
        return None

    def shown_rect(self, hwnd: int) -> QRectF | None:
        """窗口当前画在浮层上的矩形（窗口局部逻辑坐标；动画结束后等于目标矩形）。"""
        return self._shown.get(hwnd)

    # -- 显示 / 隐藏 -------------------------------------------------------

    def show_plan(
        self,
        plan: ArrangePlan,
        windows: Sequence[ArrangeWindowInput],
        work_area: Rect,
        *,
        screens: Sequence[ScreenGeom] | None = None,
    ) -> None:
        """显示一组候选排布。

        Args:
            plan: 求解器输出（``wm.arrange`` 的结果），只读。
            windows: 求解时的窗口输入，用来取应用名和“未测量”标记。
            work_area: 目标显示器工作区（物理像素）；浮层只盖住工作区，不盖任务栏。
            screens: 屏幕几何（逻辑坐标 + 缩放比例）；缺省读当前 Qt 屏幕，测试里可注入。
        """
        if not plan.candidates:
            logger.info("排布预览：没有候选方案，关闭浮层")
            self.hide_preview()
            return
        self._plan = plan
        self._layouts = [Layout.from_candidate(candidate) for candidate in plan.candidates]
        self.accepted_candidate = None
        self._windows = {window.hwnd: window for window in windows}
        self._screens = list(screens) if screens is not None else qt_screens()
        self._area = physical_to_logical_rect(work_area, self._screens)
        self._index = 0
        self._work_area = work_area
        self._fade.stop()
        self._closing = False
        self._boxes = build_boxes(plan.candidates[0], self._windows)
        self._selected = default_selection(self._boxes)
        self._shown = {box.hwnd: self._map(box.target) for box in self._boxes}
        self._art.icons = {
            hwnd: icon for hwnd in self._windows if (icon := self._icons.icon_for_hwnd(hwnd))
        }
        self.setGeometry(self._area.x, self._area.y, self._area.width, self._area.height)
        self._grab_keys()
        self._sync_hud()
        if not self.isVisible():
            self.show()
        # 两个顶层置顶窗口按显示顺序排列，提示面板必须最后提升。
        if self._hud is not None:
            self._hud.raise_()
        self._sync_accessors()
        self._start_fade(0.0, 1.0)
        self.update()

    def hide_preview(self, *, fade: bool = False) -> None:
        """关闭预览：注销临时热键、停动画、隐藏浮层和提示面板（不留残留）。

        ``fade=True`` 且允许动效时先淡出再隐藏；热键和拖动状态立即释放，淡出期间不再响应输入。
        """
        if fade and self.isVisible() and motion.rich_motion():
            self._release_keys()
            self._cancel_drag()
            self._closing = True
            self._start_fade(self.windowOpacity(), 0.0)
            return
        self._finish_hide()

    def _finish_hide(self) -> None:
        self._release_keys()
        self._cancel_drag()
        self._fade.stop()
        self._closing = False
        self._set_opacity(1.0)
        self._accessors.clear()
        self._slide.stop()
        self._plan = None
        self._boxes = ()
        self._shown = {}
        self._from = {}
        self._to = {}
        if self._hud is not None:
            self._hud.hide()
        if self.isVisible():
            self.hide()

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802 - Qt 命名
        """被外部隐藏（例如退出程序）时也要把全局按键还回去。"""
        self._release_keys()
        self._slide.stop()
        super().hideEvent(event)

    # -- 按键 --------------------------------------------------------------

    def handle_key(
        self, key: int, modifiers: Qt.KeyboardModifier = Qt.KeyboardModifier.NoModifier
    ) -> bool:
        """处理一个按键；返回是否认识这个键（热键回调和 ``keyPressEvent`` 都走这里）。"""
        if self._plan is None or self._closing:
            return False
        action = key_action(key, modifiers)
        if action is None:
            return False
        self._run_action(action)
        return True

    def keyPressEvent(self, event: QKeyEvent) -> None:  # noqa: N802 - Qt 命名
        """兜底：浮层拿得到键盘事件时（Win32 热键注册失败、测试环境）也能操作。"""
        if not self.handle_key(event.key(), event.modifiers()):
            super().keyPressEvent(event)

    def _run_action(self, action: str) -> None:
        if action == "next":
            self.set_candidate(self._index + 1)
        elif action == "prev":
            self.set_candidate(self._index - 1)
        elif action == "accept":
            self._accept()
        elif action == "cancel":
            self._cancel()
        elif action in _DIRECTIONS:
            self._move_selection(action)
        elif action.startswith("nudge_"):
            self._nudge_selected(action.removeprefix("nudge_"))
        elif action == "primary":
            if self._selected is not None:
                self.role_change_requested.emit(self._selected, WindowRole.PRIMARY)
        elif action == "exclude":
            if self._selected is not None:
                self.exclude_requested.emit(self._selected)
        elif action == "lock":
            if self._selected is not None:
                self.lock_requested.emit(self._selected)
        elif action == "why":
            self._toggle_why()

    def set_candidate(self, index: int) -> None:
        """切到第 ``index`` 个候选（越界回绕）；会发出 ``candidate_changed``。"""
        plan = self._plan
        if plan is None or not plan.candidates:
            return
        count = len(plan.candidates)
        index %= count
        if index == self._index and self._boxes:
            return
        self._index = index
        self._boxes = build_boxes(self._layouts[index].candidate, self._windows)
        if self._selected not in {box.hwnd for box in self._boxes}:
            self._selected = default_selection(self._boxes)
        self._sync_hud()
        self._sync_accessors()
        self._start_slide()
        self.candidate_changed.emit(index)

    def edit_rects(self, edited: Mapping[int, Rect]) -> None:
        """供拖动交互提交预览几何；确认前不移动真实窗口。"""
        if self._plan is None:
            raise RuntimeError("预览未显示")
        layout = self._layouts[self._index]
        commit_user_edit(layout, edited)
        self._slide.stop()
        self._trails.clear()
        self._boxes = build_boxes(layout.candidate, self._windows)
        self._shown = {box.hwnd: self._map(box.target) for box in self._boxes}
        self._sync_hud()
        self._sync_accessors()
        self.update()

    def _nudge_selected(self, direction: str) -> None:
        """Shift+方向键：把选中卡片平移 ``NUDGE_PX``，和鼠标拖动走同一条“用户修改”通道。"""
        box = self.selected_box()
        if box is None:
            return
        moved = nudge(box.target, direction, NUDGE_PX, self._work_area)
        if moved != box.target:
            self.edit_rects({box.hwnd: moved})

    def _move_selection(self, direction: str) -> None:
        if not self._boxes:
            return
        rects = [box.target for box in self._boxes]
        current = next((i for i, box in enumerate(self._boxes) if box.hwnd == self._selected), 0)
        index = neighbor_index(rects, current, direction)
        self._selected = self._boxes[index].hwnd
        self._sync_hud()
        self.update()

    def _toggle_why(self) -> None:
        hud = self._ensure_hud()
        hud.set_why_visible(not hud.why_visible)
        hud.place(self._area)

    def _accept(self) -> None:
        index = self._index
        self.accepted_candidate = self.current_candidate()
        self.hide_preview(fade=True)  # 先收掉浮层，再通知调用方去应用
        self.accepted.emit(index)

    def _cancel(self) -> None:
        self.hide_preview(fade=True)
        self.cancelled.emit()

    # -- 临时热键 ----------------------------------------------------------

    def _ensure_grabber(self) -> KeyGrabber | None:
        if self._grabber is None:
            if self._hotkeys is not None:
                self._grabber = self._hotkeys
            else:
                try:
                    from wm.hotkey import HotkeyManager
                except ImportError:  # pragma: no cover - 依赖缺失时退化为只靠 keyPressEvent
                    logger.warning("全局热键模块不可用，预览只能靠键盘焦点操作")
                    return None
                self._grabber = HotkeyManager()
        return self._grabber

    def _grab_keys(self) -> None:
        """预览期间把单键注册成全局热键（用完立刻注销，见 ``_release_keys``）。"""
        self._release_keys()
        grabber = self._ensure_grabber()
        if grabber is None:
            return
        for name, combo, action, repeat in _KEY_BINDINGS:
            ok = grabber.register(
                name,
                combo,
                partial(self._run_action, action),
                allow_no_modifier=True,
                repeat=repeat,
            )
            if ok:
                self._registered.append(name)
            else:
                logger.warning("预览热键 %s（%s）注册失败，可能被其他程序占用", name, combo)

    def _release_keys(self) -> None:
        if self._grabber is not None:
            for name in self._registered:
                self._grabber.unregister(name)
        self._registered.clear()

    # -- 提示面板 ----------------------------------------------------------

    def _ensure_hud(self) -> _HudPanel:
        if self._hud is None:
            hud = _HudPanel()
            hud.apply_requested.connect(self._accept)
            hud.cancel_requested.connect(self._cancel)
            hud.candidate_requested.connect(self.set_candidate)
            self._hud = hud
        return self._hud

    def _sync_hud(self) -> None:
        hud = self._ensure_hud()
        hud.set_content(
            index=self._index,
            count=max(1, self.candidate_count),
            candidate=self.current_candidate(),
            selected=self.selected_box(),
        )
        hud.place(self._area)
        if not hud.isVisible():
            hud.show()

    # -- 动画 / 主题 -------------------------------------------------------

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def _map(self, rect: Rect) -> QRectF:
        """物理像素矩形 → 浮层局部逻辑坐标。"""
        logical = physical_to_logical_rect(rect, self._screens)
        return QRectF(
            logical.x - self._area.x,
            logical.y - self._area.y,
            logical.width,
            logical.height,
        )

    def _start_slide(self) -> None:
        """幽灵框从当前画到的位置滑到新候选的目标位置（真实窗口不动）。"""
        self._from = dict(self._shown)
        self._to = {box.hwnd: self._map(box.target) for box in self._boxes}
        if motion.duration(SLIDE_SPEED) == 0:
            # 系统关闭了动画：直接到终点
            self._shown = dict(self._to)
            self.update()
            return
        # FLIP + 错峰：离目标近的窗口先动（每个窗口晚 24 ms，总延迟封顶 120 ms）
        dist = {
            hwnd: abs(t.x() - self._from.get(hwnd, t).x())
            + abs(t.y() - self._from.get(hwnd, t).y())
            for hwnd, t in self._to.items()
        }
        order = sorted(self._to, key=lambda h: (dist[h], h))
        stagger = motion.rich_motion()
        self._delays_ms = {
            hwnd: (motion.stagger_delay(rank, len(order)) * 1000.0 if stagger else 0.0)
            for rank, hwnd in enumerate(order)
        }
        self._slide_ms = float(motion.duration(SLIDE_SPEED))
        total = self._slide_ms + max(self._delays_ms.values(), default=0.0)
        self._trails.clear()
        self._slide.stop()
        self._slide.setStartValue(0.0)
        self._slide.setEndValue(1.0)
        self._slide.setDuration(round(total))
        self._slide.setEasingCurve(QEasingCurve(QEasingCurve.Type.Linear))  # 缓动在每个窗口内部做
        self._slide.start()

    def _clear_trails(self) -> None:
        self._trails.clear()  # 就地清空：不要换成新字典，否则别处持有的引用会失效
        self.update()

    def _on_slide(self, value: object) -> None:
        if not isinstance(value, float):
            return
        elapsed = value * self._slide.duration()
        curve = motion.easing(SLIDE_CURVE)
        for hwnd, target in self._to.items():
            start = self._from.get(hwnd, target)
            local = (elapsed - self._delays_ms.get(hwnd, 0.0)) / max(1.0, self._slide_ms)
            k = curve.valueForProgress(min(1.0, max(0.0, local)))
            self._shown[hwnd] = QRectF(
                start.x() + (target.x() - start.x()) * k,
                start.y() + (target.y() - start.y()) * k,
                start.width() + (target.width() - start.width()) * k,
                start.height() + (target.height() - start.height()) * k,
            )
            if 0.0 < local < 1.0 and motion.rich_motion():
                trail = self._trails.setdefault(hwnd, [])
                trail.append(self._shown[hwnd].center())
                del trail[:-_TRAIL_LEN]
        self.update()

    # -- 绘制 --------------------------------------------------------------

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        if not self._boxes:
            return
        painter = QPainter(self)
        try:
            # 先压暗桌面，再画幽灵框
            painter.fillRect(self.rect(), QColor(with_alpha(self._theme.p.shadow, dim_alpha())))
            boxes = [(box, self._shown.get(box.hwnd, self._map(box.target))) for box in self._boxes]
            self._art.paint(painter, boxes, self._selected, self._theme)
            self._paint_swarm(painter)
            self._paint_drag_readout(painter)
        finally:
            painter.end()  # 绘制中途抛异常也必须结束画笔，否则整屏浮层会黑屏卡死

    def _paint_swarm(self, painter: QPainter) -> None:
        """蜂群：每个正在移动的窗口带一个强调色小点和渐隐拖尾，到位后消失。"""
        if not self._trails:
            return
        base = QColor(self._theme.accent.fill)
        painter.save()
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setPen(Qt.PenStyle.NoPen)
        for trail in self._trails.values():
            n = len(trail)
            for i in range(1, n):  # 先画一条渐粗渐亮的连线，拖尾才看得清走向
                age = i / n
                line = QColor(base)
                line.setAlphaF(0.55 * age)
                pen = QPen(line, 1.0 + 3.0 * age)
                pen.setCapStyle(Qt.PenCapStyle.RoundCap)  # 注意 QPen 构造函数没有 cap= 关键字
                painter.setPen(pen)
                painter.drawLine(trail[i - 1], trail[i])
            painter.setPen(Qt.PenStyle.NoPen)
            for i, pt in enumerate(trail):
                age = (i + 1) / n  # 越新越亮越大
                c = QColor(base)
                c.setAlphaF(0.95 * age)
                painter.setBrush(c)
                r = _TRAIL_RADIUS * (0.4 + 0.6 * age)
                painter.drawEllipse(pt, r, r)
        painter.restore()

    # -- 淡入淡出（v0.3 唯一的入场 / 退场动效）-----------------------------

    def _set_opacity(self, value: float) -> None:
        self.setWindowOpacity(value)
        if self._hud is not None:
            self._hud.setWindowOpacity(value)

    def _start_fade(self, start: float, end: float) -> None:
        """``rich_motion()`` 为假（系统关动画、远程会话、已掉帧）时直接到终点，不播放。"""
        self._fade.stop()
        if not motion.rich_motion():
            self._set_opacity(end)
            return
        self._fade.setStartValue(float(start))
        self._fade.setEndValue(float(end))
        self._fade.setDuration(motion.duration("fast"))
        self._set_opacity(start)
        self._fade.start()

    def _on_fade(self, value: object) -> None:
        if isinstance(value, float):
            self._set_opacity(value)

    def _on_fade_finished(self) -> None:
        if self._closing:
            self._finish_hide()

    # -- 无障碍 ------------------------------------------------------------

    def _sync_accessors(self) -> None:
        self._accessors.sync(
            self._boxes, lambda box: self._shown.get(box.hwnd) or self._map(box.target)
        )
