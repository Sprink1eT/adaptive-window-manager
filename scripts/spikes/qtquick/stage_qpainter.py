"""舞台层原型 ②：QWidget + QPainter 全屏浮层（现有路线，窗口标志与 ``overlay.py`` 一致）。

同一段动画：网格 → 丁字尺 → 铅笔逐边 → 字符海 → 幻影 → 撤出。逐帧由 ``QTimer`` 驱动 ``update()``，
动画结束后停表，不再重绘（“静止时渲染循环必须能停”）。
"""

from __future__ import annotations

import math
import random
import time
from pathlib import Path

import numpy as np
import stage_common as sc
from PySide6.QtCore import QPointF, QRectF, Qt, QTimer
from PySide6.QtGui import QColor, QGuiApplication, QPainter, QPen, QPixmap
from PySide6.QtWidgets import QWidget

_FLAGS = (
    Qt.WindowType.FramelessWindowHint
    | Qt.WindowType.WindowStaysOnTopHint
    | Qt.WindowType.Tool
    | Qt.WindowType.WindowTransparentForInput
    | Qt.WindowType.WindowDoesNotAcceptFocus
    | Qt.WindowType.NoDropShadowWindowHint
)
_GRID = QColor(255, 255, 255, 31)
_RULER = QColor(255, 255, 255, 41)
_INK = QColor(255, 255, 255, 235)
_GHOST = QColor(255, 255, 255, 23)


class PainterStage(QWidget):
    kind = "stage-qpainter"

    def __init__(self, particles: int, atlas: Path) -> None:
        self.created_ns = time.perf_counter_ns()
        super().__init__(None, _FLAGS)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setGeometry(QGuiApplication.primaryScreen().geometry())
        self.stamps_ns: list[int] = []
        self.first_done_ns = 0
        self.finished_ns = 0
        self._atlas = QPixmap(str(atlas))
        self._rect = sc.target_rect(self.width(), self.height())
        self._init_particles(particles)
        self._t0_ns = 0
        self._done = False
        self._timer = QTimer(self)
        self._timer.setTimerType(Qt.TimerType.PreciseTimer)
        self._timer.timeout.connect(self.update)

    def _init_particles(self, n: int) -> None:
        rng = np.random.default_rng(7)
        self._px = rng.uniform(0, self.width(), n)
        self._py = rng.uniform(0, self.height(), n)
        ang = rng.uniform(0, 2 * math.pi, n)
        speed = rng.uniform(5, 55, n)
        self._vx, self._vy = np.cos(ang) * speed, np.sin(ang) * speed
        self._glyph = [random.Random(i).randrange(len(sc.GLYPHS)) for i in range(n)]
        self._birth = rng.uniform(0, sc.PARTICLE_EMIT_S, n) + sc.PARTICLE_EMIT_START_S

    def hwnd(self) -> int:
        return int(self.winId())

    def start(self) -> None:
        self._t0_ns = time.perf_counter_ns()
        self.show()
        self._timer.start(max(1, round(1000 / QGuiApplication.primaryScreen().refreshRate())))

    def finished(self) -> bool:
        return self._done

    def close_stage(self) -> None:
        self._timer.stop()
        self.close()

    def paintEvent(self, _event: object) -> None:  # noqa: N802
        now = time.perf_counter_ns()
        # 帧间隔取每次 paintEvent 开始的时刻：两次开始之间含上一帧 UpdateLayeredWindow 的提交耗时
        self.stamps_ns.append(now)
        t = (now - self._t0_ns) / 1e9 if self._t0_ns else 0.0
        painter = QPainter(self)
        if t < sc.ANIM_END_S:
            painter.setOpacity(1.0 - sc.progress(t, sc.FADE_START_S, sc.FADE_S))
            self._draw_grid(painter, t)
            self._draw_tools(painter, t)
            self._draw_glyphs(painter, t)
        painter.end()
        if not self.first_done_ns:
            self.first_done_ns = time.perf_counter_ns()
        if t >= sc.ANIM_END_S and not self._done:
            self._done = True
            self.finished_ns = time.perf_counter_ns()
            self._timer.stop()  # 动画结束：停表，渲染循环真正停下

    def _draw_grid(self, p: QPainter, t: float) -> None:
        p.setPen(QPen(_GRID, 1))
        w, h = self.width(), self.height()
        nv, nh = math.ceil(w / sc.CELL_PX) + 1, math.ceil(h / sc.CELL_PX) + 1
        for i in range(nv):
            k = sc.ease_out_cubic(sc.progress(t, i * sc.GRID_SPREAD_S / 33, sc.GRID_LINE_S))
            if k > 0:
                p.drawLine(i * sc.CELL_PX, 0, i * sc.CELL_PX, round(h * k))
        for i in range(nh):
            k = sc.ease_out_cubic(sc.progress(t, i * sc.GRID_SPREAD_S / 19, sc.GRID_LINE_S))
            if k > 0:
                p.drawLine(0, i * sc.CELL_PX, round(w * k), i * sc.CELL_PX)

    def _draw_tools(self, p: QPainter, t: float) -> None:
        r = self._rect
        k_in = sc.ease_out_cubic(sc.progress(t, sc.RULER_IN_START_S, sc.RULER_IN_S))
        k_out = sc.ease_in_cubic(sc.progress(t, sc.RULER_OUT_START_S, sc.RULER_OUT_S))
        ry = -40 + (r.top() - sc.RULER_THICKNESS_PX + 40) * k_in - (r.top() + 40) * k_out
        p.fillRect(QRectF(0, ry, self.width(), sc.RULER_THICKNESS_PX), _RULER)
        g = sc.ease_out_cubic(sc.progress(t, sc.GHOST_START_S, sc.GHOST_S))
        p.fillRect(
            r.translated(0, -30 * (1 - g)),
            QColor(_GHOST.red(), _GHOST.green(), _GHOST.blue(), round(23 * g)),
        )
        self._draw_pencil(p, t)

    def _draw_pencil(self, p: QPainter, t: float) -> None:
        r = self._rect
        corners = [r.topLeft(), r.topRight(), r.bottomRight(), r.bottomLeft(), r.topLeft()]
        p.setPen(QPen(_INK, sc.PEN_WIDTH_PX, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
        for edge in range(4):
            k = sc.progress(t, sc.PEN_START_S + edge * sc.PEN_EDGE_S, sc.PEN_EDGE_S)
            if k <= 0:
                continue
            a, b = corners[edge], corners[edge + 1]
            jitter = math.sin(t * (37 + 4 * edge)) * 0.4
            end = a + (b - a) * k
            p.drawLine(QPointF(a.x(), a.y() + jitter), QPointF(end.x(), end.y() + jitter))

    def _draw_glyphs(self, p: QPainter, t: float) -> None:
        if t < sc.PARTICLE_EMIT_START_S:
            return
        age = t - self._birth
        alive = np.nonzero((age > 0) & (age < sc.PARTICLE_LIFE_S))[0]
        cell = sc.GLYPH_CELL_PX
        xs = (self._px[alive] + self._vx[alive] * age[alive]).astype(int).tolist()
        ys = (self._py[alive] + self._vy[alive] * age[alive]).astype(int).tolist()
        glyphs = [self._glyph[i] * cell for i in alive.tolist()]
        # PySide6 的 drawPixmapFragments 只收单个 PixmapFragment 指针，无法批量传列表，
        # 只能逐个 drawPixmap（4000 次 Python→C++ 调用，这正是要测的成本）。
        # 逐粒子渐隐要逐次 setOpacity，更贵，所以整体渐隐：开头淡入、结尾随全局淡出。
        p.setOpacity(p.opacity() * sc.progress(t, sc.PARTICLE_EMIT_START_S, 0.6))
        draw = p.drawPixmap
        atlas = self._atlas
        for x, y, gx in zip(xs, ys, glyphs, strict=True):
            draw(x, y, atlas, gx, 0, cell, cell)
