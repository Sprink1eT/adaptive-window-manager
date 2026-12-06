"""叠放切换坞（Stack Dock）：贴在叠放区下沿的窄胶囊条，用来在叠放窗口之间切换。

交互：

- 每个叠放窗口一个 chip（彩色字母徽章 + 短名称），当前窗口下面有一块会滑动的高亮指示块；
- 鼠标停在坞上：滚轮向下 = 下一个，向上 = 上一个；点 chip = 直接跳到该窗口；
- 存在感三档：刚切换完 / 鼠标悬停时 100%，闲置 ``IDLE_DELAY_MS`` 后淡到 ``IDLE_OPACITY``。

窗口约束和探测浮层同一套：不抢焦点（``WindowDoesNotAcceptFocus`` + ``WA_ShowWithoutActivating``）、
不进任务栏（``Tool``）、置顶；但**不**鼠标穿透，因为要接收滚轮和点击。

动效全部来自 ``wm.ui.motion`` / ``tokens``（指示块滑动用 ``standard`` 缓动 + ``fast`` 时长，
淡入淡出用 ``normal``），系统关闭动画时直接跳到终点。
纯几何 / 滚轮累计逻辑放在模块级函数里，不依赖 Qt 窗口，方便单测。
"""

from __future__ import annotations

import hashlib
from collections.abc import Callable, Sequence
from dataclasses import dataclass

from PySide6.QtCore import QPoint, QPointF, QRectF, Qt, QTimer, Signal
from PySide6.QtGui import (
    QColor,
    QEnterEvent,
    QFont,
    QFontMetrics,
    QHideEvent,
    QMouseEvent,
    QPainter,
    QPaintEvent,
    QWheelEvent,
)
from PySide6.QtWidgets import QWidget

from wm.types import Rect
from wm.ui import motion
from wm.ui.geometry import find_screen, physical_to_logical_rect, qt_screens
from wm.ui.theme import Theme
from wm.ui.theme_manager import base_font
from wm.ui.tokens import ELEVATION, RADIUS, SIZE, SPACE, TYPE
from wm.ui.widgets import ThemeAware, paint_shadow

IDLE_DELAY_MS = 1500  # 鼠标离开 / 切换完成后多久淡到低存在感
IDLE_OPACITY = 0.40
ACTIVE_OPACITY = 1.0
DOCK_GAP = SPACE["sm"]  # 坞与叠放区下沿的距离（逻辑像素）
CHIP_H = SIZE["control_h"]  # 32
CHIP_PAD_X = SPACE["md"]
BADGE = 20  # 字母徽章直径
_WHEEL_NOTCH = 120  # 一格滚轮的 angleDelta
_PALETTE = ("#E5533D", "#2F7BE0", "#16A34A", "#8B5CF6", "#D97706", "#0EA5A4", "#DB2777", "#64748B")


@dataclass(frozen=True)
class DockItem:
    """坞里的一个窗口。"""

    hwnd: int
    label: str  # 短名称（如“Edge”）
    badge: str  # 徽章字母
    color: str  # 徽章底色


def badge_color(key: str) -> str:
    """按进程名等稳定地挑一个徽章底色（同一个应用永远同色）。"""
    digest = hashlib.md5(key.encode("utf-8"), usedforsecurity=False).digest()
    return _PALETTE[digest[0] % len(_PALETTE)]


def make_item(hwnd: int, label: str, color_key: str) -> DockItem:
    """由窗口句柄 + 短名称构造一个坞条目。"""
    text = label.strip() or "?"
    return DockItem(hwnd=hwnd, label=text, badge=text[0].upper(), color=badge_color(color_key))


def place_dock(
    group_rects: Sequence[Rect], work_area: Rect, width: int, height: int, gap: int
) -> Rect:
    """坞的位置（物理像素）：叠放区外接矩形下沿居中；下面放不下就贴工作区底部内侧。

    水平方向始终钳制在工作区内，避免靠边时被裁掉。
    """
    left = min(r.x for r in group_rects)
    right = max(r.x + r.width for r in group_rects)
    bottom = max(r.y + r.height for r in group_rects)
    x = (left + right) // 2 - width // 2
    y = bottom + gap
    max_y = work_area.y + work_area.height - height - gap
    if y > max_y:
        y = max_y
    x = min(
        max(x, work_area.x + gap),
        max(work_area.x + gap, work_area.x + work_area.width - width - gap),
    )
    return Rect(x=x, y=y, width=width, height=height)


class WheelStepper:
    """把滚轮 ``angleDelta`` 累计成整数步：一格 = 一步，触控板的细碎增量也不会丢。

    向下滚（delta 为负）= ``+1`` 下一个；向上滚 = ``-1`` 上一个。
    """

    def __init__(self) -> None:
        self._acc = 0

    def feed(self, delta_y: int) -> int:
        """累计一次滚轮增量，返回本次应走的步数（可能为 0）。"""
        self._acc += delta_y
        steps = int(-self._acc / _WHEEL_NOTCH)
        self._acc += steps * _WHEEL_NOTCH
        return steps

    def reset(self) -> None:
        self._acc = 0


def dock_window_flags() -> Qt.WindowType:
    """坞窗口标志：置顶、无边框、不进任务栏、不接收键盘焦点（但接收鼠标）。"""
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


class StackDock(QWidget, ThemeAware):
    """叠放切换坞窗口。

    用 ``set_items`` 设置窗口列表与当前项，``place`` 定位，``pick_requested`` 回调选择。
    ``pick_requested`` 在滚轮和点击时发出目标 hwnd；是否真的切换由调用方决定，
    调用方切换完成后再调用 ``set_current`` 让指示块滑过去。
    """

    hover_changed = Signal(object, QPoint)

    def __init__(self, on_pick: Callable[[int], object]) -> None:
        super().__init__()
        self._on_pick = on_pick
        self.setWindowFlags(dock_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
        self.setAttribute(Qt.WidgetAttribute.WA_AlwaysShowToolTips)
        self.setMouseTracking(True)
        self.setWindowTitle("自适应窗口管理器 - 叠放切换坞")

        self._theme: Theme | None = None
        self._items: list[DockItem] = []
        self._current = 0
        self._chip_w: list[int] = []
        self._hover = -1
        self._wheel = WheelStepper()
        self._ind_x = 0.0  # 指示块当前左边缘 / 宽度（逻辑像素），动画中会变
        self._ind_w = 0.0
        self._ind_anim: object | None = None
        self._opacity_anim: object | None = None
        self._idle = QTimer(self)
        self._idle.setSingleShot(True)
        self._idle.setInterval(IDLE_DELAY_MS)
        self._idle.timeout.connect(self._fade_to_idle)
        self._hovering = False
        self._watch_theme()

    # ------------------------------------------------------------------ 数据

    def items(self) -> list[DockItem]:
        return list(self._items)

    def current_hwnd(self) -> int | None:
        return self._items[self._current].hwnd if self._items else None

    def set_items(self, items: Sequence[DockItem], current_hwnd: int | None) -> None:
        """设置窗口列表；若列表没变只更新当前项（带滑动动画）。"""
        new = list(items)
        same_list = [i.hwnd for i in new] == [i.hwnd for i in self._items]
        if not same_list:
            self._set_hover(-1)
        self._items = new
        self._chip_w = self._measure(new)
        idx = next((i for i, it in enumerate(new) if it.hwnd == current_hwnd), 0)
        if same_list and self.isVisible():
            self.set_current(new[idx].hwnd if new else None)
            return
        self._current = idx
        w, h = self._size_hint()
        self.resize(w, h)
        self._snap_indicator()
        self.update()

    def set_current(self, hwnd: int | None) -> None:
        """让指示块滑到 ``hwnd`` 对应的 chip，并把坞唤醒到完全显示。"""
        idx = next((i for i, it in enumerate(self._items) if it.hwnd == hwnd), None)
        if idx is None:
            return
        self._current = idx
        self._slide_indicator()
        self.wake()

    # ------------------------------------------------------------------ 几何

    def _font(self) -> QFont:
        ts = TYPE["body"]
        font = base_font()
        font.setPixelSize(ts.size)
        font.setWeight(QFont.Weight(ts.weight))
        return font

    def _measure(self, items: Sequence[DockItem]) -> list[int]:
        fm = QFontMetrics(self._font())
        return [CHIP_PAD_X * 2 + BADGE + SPACE["xs"] + fm.horizontalAdvance(i.label) for i in items]

    def _margin(self) -> int:
        blur, dy, _s = ELEVATION["flyout"]
        return blur // 2 + int(dy) + 2

    def _size_hint(self) -> tuple[int, int]:
        pad = SPACE["xs"]
        inner_w = sum(self._chip_w) + pad * 2
        m = self._margin()
        return inner_w + m * 2, CHIP_H + pad * 2 + m * 2

    def pill_rect(self) -> QRectF:
        """胶囊本体（不含阴影余量）。"""
        m = self._margin()
        return QRectF(m, m, self.width() - 2 * m, self.height() - 2 * m)

    def _chip_rect(self, index: int) -> QRectF:
        pill = self.pill_rect()
        pad = SPACE["xs"]
        x = pill.x() + pad + sum(self._chip_w[:index])
        return QRectF(x, pill.y() + pad, self._chip_w[index], CHIP_H)

    def chip_at(self, x: float, y: float) -> int:
        """逻辑坐标命中的 chip 序号，没有命中返回 ``-1``。"""
        for i in range(len(self._items)):
            if self._chip_rect(i).contains(QPointF(x, y)):
                return i
        return -1

    # ------------------------------------------------------------------ 定位

    def place(self, group_rects: Sequence[Rect], work_area: Rect) -> None:
        """按叠放区矩形和工作区（物理像素）把坞放到下沿居中，并显示（不抢焦点）。"""
        if not group_rects or not self._items:
            return
        screens = qt_screens()
        scr = find_screen(
            work_area.x + work_area.width // 2, work_area.y + work_area.height // 2, screens
        )
        scale = scr.dpr if scr is not None else 1.0
        w, h = self.width(), self.height()
        phys = place_dock(
            group_rects, work_area, round(w * scale), round(h * scale), round(DOCK_GAP * scale)
        )
        logical = physical_to_logical_rect(phys, screens)
        self.setGeometry(logical.x, logical.y, w, h)
        if not self.isVisible():
            self.setWindowOpacity(0.0)
            self.show()
        self.wake()

    # ------------------------------------------------------------------ 动画

    def _target_indicator(self) -> tuple[float, float]:
        if not self._items:
            return 0.0, 0.0
        r = self._chip_rect(self._current)
        return r.x(), r.width()

    def _snap_indicator(self) -> None:
        self._ind_x, self._ind_w = self._target_indicator()

    def _slide_indicator(self) -> None:
        """指示块“滑动并轻微拉伸”：位置用 standard 缓动，宽度先拉长再收回。"""
        x1, w1 = self._target_indicator()
        x0, w0 = self._ind_x, self._ind_w
        if abs(x1 - x0) < 0.5 and abs(w1 - w0) < 0.5:
            return
        anim = motion.make_animation(self, 0.0, 1.0, speed="fast", curve="standard")

        stretch = min(abs(x1 - x0) * 0.18, 16.0)

        def step(value: object) -> None:
            t = float(value)  # type: ignore[arg-type]
            bump = stretch * 4.0 * t * (1.0 - t)  # 中途最长，两端回到 0
            self._ind_x = x0 + (x1 - x0) * t - (bump / 2.0 if x1 >= x0 else bump / 2.0)
            self._ind_w = w0 + (w1 - w0) * t + bump
            self.update()

        def done() -> None:
            self._snap_indicator()
            self.update()

        anim.valueChanged.connect(step)
        anim.finished.connect(done)
        self._ind_anim = anim
        anim.start()

    def _fade(self, target: float) -> None:
        start = self.windowOpacity()
        if abs(start - target) < 0.01:
            return
        anim = motion.make_animation(self, start, target, speed="normal", curve="decelerate")
        anim.valueChanged.connect(lambda v: self.setWindowOpacity(float(v)))  # type: ignore[arg-type]
        self._opacity_anim = anim
        anim.start()

    def wake(self) -> None:
        """淡入到完全显示，并重新开始闲置倒计时（鼠标正悬停时不倒计时）。"""
        self._fade(ACTIVE_OPACITY)
        if not self._hovering:
            self._idle.start()

    def _fade_to_idle(self) -> None:
        if not self._hovering:
            self._fade(IDLE_OPACITY)

    # ------------------------------------------------------------------ 事件

    def enterEvent(self, event: QEnterEvent) -> None:  # noqa: N802 - Qt 命名
        self._hovering = True
        self._idle.stop()
        self._fade(ACTIVE_OPACITY)
        pos = event.position()
        self._set_hover(self.chip_at(pos.x(), pos.y()))
        super().enterEvent(event)

    def leaveEvent(self, event: object) -> None:  # noqa: N802 - Qt 命名
        self._hovering = False
        self._set_hover(-1)
        self._wheel.reset()
        self._idle.start()
        self.update()
        super().leaveEvent(event)  # type: ignore[arg-type]

    def mouseMoveEvent(self, event: QMouseEvent) -> None:  # noqa: N802 - Qt 命名
        pos = event.position()
        self._set_hover(self.chip_at(pos.x(), pos.y()))
        super().mouseMoveEvent(event)

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802 - Qt 命名
        self._set_hover(-1)
        self._hovering = False
        self._idle.stop()
        self._wheel.reset()
        super().hideEvent(event)

    def _set_hover(self, index: int) -> None:
        if index == self._hover:
            return
        self._hover = index
        if index < 0:
            self.hover_changed.emit(None, QPoint())
        else:
            chip = self._chip_rect(index)
            anchor = self.mapToGlobal(QPoint(round(chip.center().x()), round(chip.top())))
            self.hover_changed.emit(self._items[index], anchor)
        self.update()

    def mousePressEvent(self, event: QMouseEvent) -> None:  # noqa: N802 - Qt 命名
        if event.button() == Qt.MouseButton.LeftButton:
            pos = event.position()
            idx = self.chip_at(pos.x(), pos.y())
            if 0 <= idx < len(self._items) and idx != self._current:
                self._on_pick(self._items[idx].hwnd)
        event.accept()

    def wheelEvent(self, event: QWheelEvent) -> None:  # noqa: N802 - Qt 命名
        steps = self._wheel.feed(event.angleDelta().y())
        if steps and self._items:
            idx = (self._current + steps) % len(self._items)
            self._on_pick(self._items[idx].hwnd)
        event.accept()

    # ------------------------------------------------------------------ 绘制

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        theme = self._theme
        if theme is None or not self._items:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        pill = self.pill_rect()
        radius = pill.height() / 2.0
        blur, dy, strength = ELEVATION["flyout"]
        paint_shadow(p, pill, radius, blur // 2, dy / 2, theme.p.shadow, strength)
        p.setPen(QColor(theme.p.flyout_stroke))
        p.setBrush(QColor(theme.p.flyout))
        p.drawRoundedRect(pill, radius, radius)

        # 指示块：强调色淡底 + 底部细线
        ind_pad = 0.0
        ind = QRectF(self._ind_x + ind_pad, pill.y() + SPACE["xs"], self._ind_w, CHIP_H)
        accent = QColor(theme.accent.base)
        fill = QColor(accent)
        fill.setAlphaF(0.16)
        p.setPen(Qt.PenStyle.NoPen)
        p.setBrush(fill)
        p.drawRoundedRect(ind, RADIUS["control"] + 8, RADIUS["control"] + 8)
        p.setBrush(accent)
        bar = QRectF(ind.center().x() - 8, ind.bottom() - 3, 16, 2)
        p.drawRoundedRect(bar, 1, 1)

        font = self._font()
        p.setFont(font)
        for i, item in enumerate(self._items):
            r = self._chip_rect(i)
            if i == self._hover and i != self._current:
                hover = QColor(theme.p.subtle_hover)
                p.setPen(Qt.PenStyle.NoPen)
                p.setBrush(hover)
                p.drawRoundedRect(r, r.height() / 2, r.height() / 2)
            badge = QRectF(r.x() + CHIP_PAD_X, r.center().y() - BADGE / 2, BADGE, BADGE)
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(QColor(item.color))
            p.drawRoundedRect(badge, 6, 6)
            small = QFont(font)
            small.setPixelSize(TYPE["caption"].size)
            small.setBold(True)
            p.setFont(small)
            p.setPen(QColor("#FFFFFF"))
            p.drawText(badge, Qt.AlignmentFlag.AlignCenter, item.badge)
            p.setFont(font)
            color = theme.p.text if i == self._current else theme.p.text_secondary
            p.setPen(QColor(color))
            text_rect = QRectF(badge.right() + SPACE["xs"], r.y(), r.width(), r.height())
            p.drawText(
                text_rect,
                Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft,
                item.label,
            )
        p.end()


__all__ = [
    "DockItem",
    "StackDock",
    "WheelStepper",
    "badge_color",
    "dock_window_flags",
    "make_item",
    "place_dock",
]
