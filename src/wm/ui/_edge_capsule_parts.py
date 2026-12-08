"""边缘条（``edge_capsule.py``）的私有零件：窗口标志、尺寸常量、几何换算与两种控件。

拆出来是为了让主文件只管“动画 + 绘制”：这里的函数都不依赖动画状态，
窗口标志与几何换算可以在 offscreen 下直接单测。
"""

from __future__ import annotations

from typing import Final

from PySide6.QtCore import QPoint, QRectF, Qt, Signal
from PySide6.QtGui import (
    QAccessible,
    QAccessibleStateChangeEvent,
    QColor,
    QHideEvent,
    QMouseEvent,
    QPainter,
    QPaintEvent,
)
from PySide6.QtWidgets import QApplication, QPushButton, QWidget

from wm.types import Rect
from wm.ui import icons
from wm.ui.edge_capsule_logic import (
    DEFAULT_CAPSULE_LENGTH,
    DEFAULT_CAPSULE_THICKNESS,
    DEFAULT_EXPANDED_WIDTH,
    DEFAULT_HOVER_FOLLOW_OFFSET,
    DEFAULT_HOVER_PROTRUSION,
    DockState,
    expanded_rect,
    hidden_rect,
    hover_rect,
)
from wm.ui.geometry import ScreenGeom, physical_to_logical_rect
from wm.ui.theme import Theme, flatten
from wm.ui.theme_manager import base_font
from wm.ui.tokens import SHAPE, SIZE, SPACE, TYPE

# 菜单里 5 个动作：(键, 稳定 objectName, 按钮文字, 读屏器名称, 图标名)
MENU_ACTIONS: Final[tuple[tuple[str, str, str, str, str], ...]] = (
    ("fit", "capsule.fit", "适配当前", "适配当前窗口", "resize"),
    ("arrange", "capsule.arrange", "排布桌面", "排布桌面窗口", "grid_view"),
    ("undo", "capsule.undo", "撤销", "撤销上一步", "undo"),
    ("stack", "capsule.stack", "叠放", "叠放切换", "layers"),
    ("settings", "capsule.settings", "设置", "打开设置与状态", "settings"),
)

HANDLE_NAME: Final[str] = "边缘快捷条"
HANDLE_HINT_COLLAPSED: Final[str] = "已收起，点击展开快捷菜单，可拖动换边"
HANDLE_HINT_EXPANDED: Final[str] = "已展开，点击收起"

# 菜单卡片（逻辑像素）：行高 × 5 + 行距 + 上下内边距；宽度够放图标 + 四个汉字
MENU_PAD: Final[int] = SPACE["sm"]
MENU_GAP: Final[int] = SPACE["xs"]
MENU_ROW_H: Final[int] = SIZE["control_h"]
MENU_W: Final[int] = DEFAULT_EXPANDED_WIDTH // 2 + SPACE["xl"]
MENU_H: Final[int] = (
    len(MENU_ACTIONS) * MENU_ROW_H + (len(MENU_ACTIONS) - 1) * MENU_GAP + 2 * MENU_PAD
)
# 隐藏态简标：三颗由小到大的圆点（尺寸阶梯），直径（逻辑像素）
LOGO_DOTS: Final[tuple[float, ...]] = (2.0, 3.0, 4.0)
LOGO_GAP: Final[float] = float(SPACE["xs"])
SHAPE_FULL: Final[int] = SHAPE["full"]


def capsule_window_flags() -> Qt.WindowType:
    """边缘条窗口标志：置顶、无边框、不进任务栏、**不接收键盘焦点**（铁律）。

    ``NoDropShadowWindowHint``：Win11 会给无边框窗口补系统阴影，
    透明圆角外圈因此变成黑色直角，必须关掉（同托盘菜单的处理）。
    """
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


def _state(name: str) -> QAccessible.State:
    state = QAccessible.State()
    setattr(state, name, True)
    return state


def notify_expanded(widget: QWidget, expanded: bool) -> None:
    """向 UIA / 读屏器通报展开 / 收起状态变化（必须带状态掩码，见 ``widgets.a11y``）。"""
    state = _state("expanded" if expanded else "collapsed")
    QAccessible.updateAccessibility(QAccessibleStateChangeEvent(widget, state))


def _lengths(dpr: float) -> dict[str, int]:
    return {
        "thickness": round(DEFAULT_CAPSULE_THICKNESS * dpr),
        "length": round(DEFAULT_CAPSULE_LENGTH * dpr),
        "protrusion": round(DEFAULT_HOVER_PROTRUSION * dpr),
        "follow": round(DEFAULT_HOVER_FOLLOW_OFFSET * dpr),
        "menu_w": round(MENU_W * dpr),
        "menu_h": round(MENU_H * dpr),
    }


def physical_targets(
    screen: ScreenGeom, dock: DockState, cursor_y: int | None, avoid_bottom: int
) -> tuple[Rect, Rect, Rect]:
    """三态目标矩形（物理像素）：隐藏、悬停（吸附光标）、展开；尺寸按 DPI 缩放。"""
    px = _lengths(screen.dpr)
    area = screen.physical_rect()
    hid = hidden_rect(
        area, dock, thickness=px["thickness"], length=px["length"], avoid_bottom=avoid_bottom
    )
    hov = hover_rect(
        area,
        dock,
        cursor_y,
        thickness=px["thickness"],
        length=px["length"],
        protrusion=px["protrusion"],
        max_follow_offset=px["follow"],
        avoid_bottom=avoid_bottom,
    )
    exp = expanded_rect(
        area, dock, px["menu_w"], px["menu_h"], margin=px["thickness"], avoid_bottom=avoid_bottom
    )
    return hid, hov, exp


def logical_targets(
    screens: list[ScreenGeom], screen: ScreenGeom, dock: DockState, cursor_y: int | None, ab: int
) -> tuple[Rect, Rect, Rect]:
    """``physical_targets`` 换算成 Qt 逻辑坐标（每块屏幕按自己的缩放比例）。"""
    phys = physical_targets(screen, dock, cursor_y, ab)
    return tuple(physical_to_logical_rect(r, screens) for r in phys)  # type: ignore[return-value]


class MenuButton(QPushButton):
    """菜单里的一个动作按钮：自绘（支持逐项淡入），但仍是真实按钮，UIA 能 ``Invoke``。

    永远 ``NoFocus``：点击不能让前台窗口失去焦点；UIA 的 Invoke 走 ``click()``，也不依赖焦点。
    """

    def __init__(self, key: str, object_name: str, text: str, name: str, icon: str) -> None:
        super().__init__(text)
        self.key = key
        self._icon_name = icon
        self.alpha = 0.0  # 逐项淡入进度（0–1），由主窗口的效果弹簧驱动
        self._theme: Theme | None = None
        self.setObjectName(object_name)
        self.setAccessibleName(name)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setFlat(True)

    def set_theme(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        theme = self._theme
        if theme is None or self.alpha <= 0.0:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.setOpacity(min(1.0, self.alpha))
        rect = QRectF(self.rect())
        if self.isDown() or self.underMouse():
            fill = theme.p.subtle_pressed if self.isDown() else theme.p.subtle_hover
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(QColor(flatten(fill, theme.p.flyout)))
            p.drawRoundedRect(rect, SHAPE["sm"], SHAPE["sm"])
        icon_color = flatten(theme.p.text, theme.p.flyout)
        pix = icons.pixmap(self._icon_name, icon_color, SIZE["icon"], dpr=self.devicePixelRatioF())
        icon_y = (self.height() - SIZE["icon"]) / 2
        p.drawPixmap(QPoint(SPACE["md"], round(icon_y)), pix)
        font = base_font()
        font.setPixelSize(TYPE["body"].size)
        p.setFont(font)
        p.setPen(QColor(icon_color))
        text_rect = rect.adjusted(SPACE["md"] + SIZE["icon"] + SPACE["sm"], 0, 0, 0)
        p.drawText(
            text_rect, int(Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft), self.text()
        )
        p.end()


class CapsuleHandle(QPushButton):
    """条体本身：铺满整个窗口的透明按钮，负责点击 / 拖动，并提供 UIA 节点。

    - 点击走 ``clicked``（UIA 的 Invoke 也走它）；拖动超过系统阈值就算拖动，松手发 ``dropped``，
      并且**不再发** ``clicked``（不重写 ``mouseReleaseEvent`` 的父类逻辑）。
    - 本身不画任何东西，外观全由主窗口画。
    """

    dragged = Signal(QPoint)  # 拖动中的全局坐标（逻辑）
    dropped = Signal(QPoint)  # 松手时的全局坐标（逻辑）

    def __init__(self, parent: QWidget) -> None:
        super().__init__(parent)
        self.setObjectName("capsule.handle")
        self.setAccessibleName(HANDLE_NAME)
        self.setAccessibleDescription(HANDLE_HINT_COLLAPSED)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setFlat(True)
        self.setMouseTracking(True)
        self._press_pos: QPoint | None = None
        self._last_pos = QPoint()
        self._moved = False
        self.drag_enabled = True  # 展开态由主窗口关掉：此时点击只做收起，不许改停靠位置

    @property
    def is_dragging(self) -> bool:
        return self._moved

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event  # 外观由主窗口统一绘制

    def mousePressEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        if event.button() == Qt.MouseButton.LeftButton:
            self._press_pos = event.globalPosition().toPoint()
            self._moved = False
        super().mousePressEvent(event)

    def mouseMoveEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        if self._press_pos is not None and event.buttons() & Qt.MouseButton.LeftButton:
            here = event.globalPosition().toPoint()
            self._last_pos = here
            far = (here - self._press_pos).manhattanLength() >= QApplication.startDragDistance()
            if far and self.drag_enabled:
                self._moved = True
            if self._moved:
                self.dragged.emit(here)
                return
        super().mouseMoveEvent(event)

    def cancel_drag(self) -> None:
        """拖动中丢了鼠标捕获（松开事件没送到、窗口被隐藏等）：按最后位置安全收尾。"""
        was_drag, self._press_pos, self._moved = self._moved, None, False
        self.setDown(False)
        if was_drag:
            self.dropped.emit(self._last_pos)

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802
        if self._moved:
            self.cancel_drag()
        super().hideEvent(event)

    def mouseReleaseEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        was_drag, self._press_pos = self._moved, None
        if was_drag:
            self._moved = False
            self.setDown(False)
            self.dropped.emit(event.globalPosition().toPoint())
            return  # 吞掉这次释放，避免拖动结束又触发一次点击
        super().mouseReleaseEvent(event)
