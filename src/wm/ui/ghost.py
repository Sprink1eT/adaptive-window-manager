"""窗口轨迹幻影：真实窗口一次落位，幻影告诉你它“从哪走到了哪”。

为什么不逐帧 ``SetWindowPos``：Chrome / VS Code 这类应用每帧重排来不及，会抖动、出黑白边，
跨显示器还会触发 DPI 跳变。所以真实窗口只调一次，结果立即生效；这里画一个只含强调色描边和
浅填充的幻影，用弹簧从旧矩形走到新矩形，到位后淡出。动画从不推迟结果，也不碰外部窗口。
"""

from __future__ import annotations

import threading

from PySide6.QtCore import QRect, QRectF, Qt, QTimer
from PySide6.QtGui import QColor, QPainter, QPaintEvent, QPen
from PySide6.QtWidgets import QApplication, QWidget

from wm.types import Rect
from wm.ui import motion
from wm.ui.geometry import physical_to_logical_rect, qt_screens
from wm.ui.overlay import overlay_window_flags
from wm.ui.theme_manager import current_theme
from wm.ui.tokens import MOTION, RADIUS

_MARGIN = 4  # 窗口比所有矩形的并集多留一圈，描边不被裁掉
_FILL_ALPHA = 0.06
_STROKE = 2.0
_MIN_TRAVEL_PX = 6  # 位移 / 缩放小于它就不播幻影（微调一两像素没必要）

Edges = tuple[float, float, float, float]


def _edges(r: Rect) -> Edges:
    return (float(r.x), float(r.y), float(r.x + r.width), float(r.y + r.height))


def _travel(a: Edges, b: Edges) -> float:
    return max(abs(x - y) for x, y in zip(a, b, strict=True))


class TrailGhost(QWidget):
    """透明、置顶、不抢焦点、鼠标穿透的幻影窗口（所有幻影共用一个窗口）。"""

    def __init__(self) -> None:
        super().__init__(None, overlay_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 轨迹幻影")
        self._springs: list[motion.RectSpring] = []
        self._delays: list[float] = []
        self._origin = (0, 0)
        self._clock_id: int | None = None
        self._hold_left = 0.0
        self._fading = False
        self._fade_left = 0.0

    # -- 只读状态（测试用） -------------------------------------------------

    @property
    def active(self) -> bool:
        return self._clock_id is not None

    @property
    def count(self) -> int:
        return len(self._springs)

    # -- 播放 --------------------------------------------------------------

    def play(self, moves: list[tuple[Rect, Rect]]) -> bool:
        """播放一组 (旧矩形, 新矩形)（物理像素）；没有值得播放的移动时返回 ``False``。"""
        if not motion.rich_motion():
            return False
        screens = qt_screens()
        pairs: list[tuple[Edges, Edges]] = []
        for old, new in moves:
            a = _edges(physical_to_logical_rect(old, screens))
            b = _edges(physical_to_logical_rect(new, screens))
            if _travel(a, b) >= _MIN_TRAVEL_PX:
                pairs.append((a, b))
        if not pairs:
            return False
        xs = [v for a, b in pairs for v in (a[0], b[0])] + [
            v for a, b in pairs for v in (a[2], b[2])
        ]
        ys = [v for a, b in pairs for v in (a[1], b[1])] + [
            v for a, b in pairs for v in (a[3], b[3])
        ]
        left, top = int(min(xs)) - _MARGIN, int(min(ys)) - _MARGIN
        right, bottom = int(max(xs)) + _MARGIN, int(max(ys)) + _MARGIN
        self._origin = (left, top)
        self.setGeometry(QRect(left, top, right - left, bottom - top))
        # 离目标近的先动：按位移距离从小到大错峰
        order = sorted(range(len(pairs)), key=lambda i: _travel(*pairs[i]))
        self._springs = []
        self._delays = [0.0] * len(pairs)
        for a, b in pairs:
            sp = motion.RectSpring(a)
            sp.retarget(b, stagger=False)
            self._springs.append(sp)
        for rank, idx in enumerate(order):
            self._delays[idx] = motion.stagger_delay(rank, len(pairs))
        self._hold_left = MOTION["ghost_hold"] / 1000.0
        self._fading = False
        self.setWindowOpacity(1.0)
        if not self.isVisible():
            self.show()
        if self._clock_id is None:
            self._clock_id = motion.FrameClock.shared().subscribe(self._on_frame)
        self.update()
        return True

    def stop(self) -> None:
        if self._clock_id is not None:
            motion.FrameClock.shared().unsubscribe(self._clock_id)
            self._clock_id = None
        self._springs = []
        self.hide()

    def _on_frame(self, dt: float) -> None:
        if not self.isVisible():
            self.stop()
            return
        if self._fading:
            self._fade_left -= dt
            total = motion.duration("fast") / 1000.0
            if self._fade_left <= 0 or total <= 0:
                self.stop()
                return
            self.setWindowOpacity(self._fade_left / total)
            return
        busy = False
        for i, sp in enumerate(self._springs):
            if self._delays[i] > 0:
                self._delays[i] = max(0.0, self._delays[i] - dt)
                busy = True
                continue
            sp.step(dt)
            busy = busy or not sp.at_rest
        self.update()
        if not busy:
            self._hold_left -= dt
            if self._hold_left <= 0:
                self._fading = True
                self._fade_left = motion.duration("fast") / 1000.0

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        accent = QColor(current_theme().accent.fill)
        fill = QColor(accent)
        fill.setAlphaF(_FILL_ALPHA)
        ox, oy = self._origin
        radius = float(RADIUS["window"])
        painter.setPen(QPen(accent, _STROKE))
        painter.setBrush(fill)
        for sp in self._springs:
            x0, y0, x1, y1 = sp.value
            rect = QRectF(x0 - ox, y0 - oy, x1 - x0, y1 - y0)
            painter.drawRoundedRect(rect.adjusted(1, 1, -1, -1), radius, radius)
        painter.end()


# -- 对外入口（线程安全） ----------------------------------------------------

_ghost: TrailGhost | None = None


def _play_on_gui(moves: list[tuple[Rect, Rect]]) -> None:
    global _ghost  # noqa: PLW0603 - 单例
    if _ghost is None:
        _ghost = TrailGhost()
    _ghost.play(moves)


def play_moves(moves: list[tuple[Rect, Rect]]) -> None:
    """在 GUI 线程播放轨迹幻影；可从任意线程调用，任何失败都不影响真实窗口。"""
    app = QApplication.instance()
    if app is None or not moves or not motion.animations_enabled():
        return
    try:
        if threading.current_thread() is threading.main_thread():
            _play_on_gui(moves)
        else:
            QTimer.singleShot(0, app, lambda: _play_on_gui(moves))
    except Exception:  # noqa: BLE001 - 动画是锦上添花，绝不能让它拖垮主流程
        return


__all__ = ["TrailGhost", "play_moves"]
