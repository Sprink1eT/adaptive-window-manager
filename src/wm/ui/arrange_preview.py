"""能力 B 排布预览：按 ``Ctrl+Alt+L`` 后在屏幕上用半透明浮层展示求解器给出的候选排布。

数据来源只有一处：``wm.arrange`` 的求解结果（``ArrangePlan`` / ``LayoutCandidate`` /
``WindowPlacement``）。本模块**只读**这些结果，不重算几何、不改求解逻辑；窗口的应用名和
“未测量”标记来自求解时的窗口输入（``ArrangeWindowInput``）。

界面约束（和探测浮层、结果卡片一致，否则会干扰用户正在用的窗口）：

1. **不抢焦点**：``WindowDoesNotAcceptFocus``（Win32 ``WS_EX_NOACTIVATE``）+
   ``WA_ShowWithoutActivating`` + 控件全部 ``NoFocus``。目标窗口保持前台。
2. **不进任务栏**：``Qt.Tool``。
3. **幽灵框鼠标穿透**：``WindowTransparentForInput``，点击直接落到下面的窗口上。

按键怎么在不抢焦点的前提下收到：浮层没有键盘焦点，所以预览期间用 Win32 ``RegisterHotKey``
临时注册单键热键（和探测 / 微调期间注册 Esc、方向键是同一套做法），收到 ``WM_HOTKEY`` 后
走 ``handle_key``；预览一结束立刻注销。注册 / 注销通过 ``KeyGrabber`` 协议注入，默认实现是
``wm.hotkey.HotkeyManager``，测试里换成假实现，避免单元测试真的抢走全局按键。

键位：``Tab`` / ``Shift+Tab`` 切候选，``Enter`` 应用，``Esc`` 取消，方向键选窗口，
``P`` 设为主角，``X`` 排除，``L`` 锁定，``?`` 展开“为什么这样排”。

视觉全部来自 ``wm.ui.tokens`` 与当前 ``Theme``：幽灵框用 ``accent.selection`` 填充、
``accent.fill`` 描边，选中项加 ``SIZE["focus_stroke"]`` 粗的 ``accent.text`` 焦点环；
底部提示面板是 Mica 浮层（``FluentWindow``），圆角、间距、字号都取令牌，没有颜色字面量。
"""

from __future__ import annotations

import logging
from collections.abc import Callable, Sequence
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
from PySide6.QtWidgets import QWidget

from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWindowInput,
    LayoutCandidate,
    Rect,
    WindowRole,
)
from wm.ui import _arrange_preview_common as _common
from wm.ui import _arrange_preview_gallery as _gallery
from wm.ui import motion
from wm.ui._arrange_preview_common import (
    _DIRECTIONS,
    _KEY_BINDINGS,
    _TRAIL_LEN,
    _TRAIL_RADIUS,
    CANDIDATE_BADGE,
    COST_LABELS,
    DIM_ALPHA,
    GHOST_RADIUS,
    KEY_HINTS,
    ROLE_LABELS,
    SLIDE_CURVE,
    SLIDE_SPEED,
    UNMEASURED_LABEL,
    GhostBox,
    KeyGrabber,
    app_display_name,
    app_qualifier,
    build_boxes,
    default_selection,
    hud_window_flags,
    key_action,
    neighbor_index,
    preview_window_flags,
)
from wm.ui._arrange_preview_gallery import (
    demo_plan,
    preview_canvas,
)
from wm.ui._arrange_preview_panel import (
    _HudPanel,
    _PreviewArt,
)
from wm.ui.geometry import ScreenGeom, physical_to_logical_rect, qt_screens
from wm.ui.theme import Theme, with_alpha
from wm.ui.theme_manager import theme_manager
from wm.ui.widgets import KeyCaps as KeyCaps
from wm.ui.widgets import ThemeAware

# 保留原模块的直接导入路径，不影响已有调用方。
APPLY_LABEL = _common.APPLY_LABEL
CANCEL_LABEL = _common.CANCEL_LABEL
FOCUS_RING = _common.FOCUS_RING
GHOST_STROKE = _common.GHOST_STROKE
HINT_COLUMNS = _common.HINT_COLUMNS
HUD_CONTENT_WIDTH = _common.HUD_CONTENT_WIDTH
HUD_MAX_WIDTH = _common.HUD_MAX_WIDTH
LABEL_INSET = _common.LABEL_INSET
RELAX_LABEL = _common.RELAX_LABEL
SELECTED_LABEL = _common.SELECTED_LABEL
STACK_INSET = _common.STACK_INSET
TITLE = _common.TITLE
TOTAL_COST_LABEL = _common.TOTAL_COST_LABEL
UNPLACED_LABEL = _common.UNPLACED_LABEL
WHY_COLUMNS = _common.WHY_COLUMNS
_center = _common._center
_font = _common._font
DEMO_SCENARIO = _gallery.DEMO_SCENARIO
_mark_unmeasured = _gallery._mark_unmeasured
_PreviewCanvas = _gallery._PreviewCanvas

logger = logging.getLogger(__name__)


# --------------------------------------------------------------------------- 浮层


class ArrangePreviewOverlay(QWidget, ThemeAware):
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
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 排布预览")
        self._hotkeys = hotkeys
        self._grabber: KeyGrabber | None = None
        self._registered: list[str] = []
        self._plan: ArrangePlan | None = None
        self._windows: dict[int, ArrangeWindowInput] = {}
        self._screens: list[ScreenGeom] = []
        self._area: Rect = Rect(0, 0, 0, 0)  # 工作区（逻辑坐标）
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
        return self._plan.candidates[self._index]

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
        self._windows = {window.hwnd: window for window in windows}
        self._screens = list(screens) if screens is not None else qt_screens()
        self._area = physical_to_logical_rect(work_area, self._screens)
        self._index = 0
        self._boxes = build_boxes(plan.candidates[0], self._windows)
        self._selected = default_selection(self._boxes)
        self._shown = {box.hwnd: self._map(box.current) for box in self._boxes}
        self.setGeometry(self._area.x, self._area.y, self._area.width, self._area.height)
        self._grab_keys()
        self._sync_hud()
        if not self.isVisible():
            self.show()
        self._start_slide()
        self.update()

    def hide_preview(self) -> None:
        """关闭预览：注销临时热键、停动画、隐藏浮层和提示面板（不留残留）。"""
        self._release_keys()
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
        if self._plan is None:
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
        self._boxes = build_boxes(plan.candidates[index], self._windows)
        if self._selected not in {box.hwnd for box in self._boxes}:
            self._selected = default_selection(self._boxes)
        self._sync_hud()
        self._start_slide()
        self.candidate_changed.emit(index)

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
        self.hide_preview()  # 先收掉浮层，再通知调用方去应用
        self.accepted.emit(index)

    def _cancel(self) -> None:
        self.hide_preview()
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
            painter.fillRect(self.rect(), QColor(with_alpha(self._theme.p.shadow, DIM_ALPHA)))
            boxes = [(box, self._shown.get(box.hwnd, self._map(box.target))) for box in self._boxes]
            self._art.paint(painter, boxes, self._selected, self._theme)
            self._paint_swarm(painter)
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


__all__ = [
    "CANDIDATE_BADGE",
    "COST_LABELS",
    "DIM_ALPHA",
    "GHOST_RADIUS",
    "KEY_HINTS",
    "ROLE_LABELS",
    "UNMEASURED_LABEL",
    "ArrangePreviewOverlay",
    "GhostBox",
    "KeyGrabber",
    "app_display_name",
    "app_qualifier",
    "build_boxes",
    "default_selection",
    "demo_plan",
    "hud_window_flags",
    "key_action",
    "neighbor_index",
    "preview_canvas",
    "preview_window_flags",
]


# ---------------------------------------------------------------------------
# 接入点：供 ``wm.arrange.runner`` 的 ``preview_handler`` 使用
# ---------------------------------------------------------------------------

_ACTIVE_OVERLAY: ArrangePreviewOverlay | None = None


def show_arrange_preview(
    plan: ArrangePlan,
    request: ArrangeRequest,
    on_confirm: Callable[[LayoutCandidate], None],
    on_cancel: Callable[[], None],
    *,
    hotkeys: KeyGrabber | None = None,
) -> ArrangePreviewOverlay:
    """显示排布预览浮层；用户按 Enter 时用选中的候选回调 ``on_confirm``，Esc 回调 ``on_cancel``。

    同一时间只保留一个浮层：再次调用会先关闭上一个（视为取消，不回调）。
    ``hotkeys`` 传应用共用的 ``HotkeyManager``，预览期间 Tab/Enter/Esc 才能在不抢焦点时生效。
    """
    global _ACTIVE_OVERLAY
    if _ACTIVE_OVERLAY is not None:
        _ACTIVE_OVERLAY.hide_preview()
        _ACTIVE_OVERLAY.deleteLater()
    overlay = ArrangePreviewOverlay(hotkeys=hotkeys)
    candidates = plan.candidates

    def _accepted(index: int) -> None:
        if 0 <= index < len(candidates):
            on_confirm(candidates[index])

    overlay.accepted.connect(_accepted)
    overlay.cancelled.connect(on_cancel)
    _ACTIVE_OVERLAY = overlay
    overlay.show_plan(plan, request.windows, request.work_area)
    return overlay
