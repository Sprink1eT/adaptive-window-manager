"""舞台层动画的共享常量与几何：Qt Quick 与 QPainter 两份实现用同一套时间轴。

时间轴（秒）：网格逐条绘入 → 丁字尺滑入 → 铅笔逐边描出矩形 → 字符海 → 幻影落入 → 工具撤出。
"""

from __future__ import annotations

from pathlib import Path

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QColor, QFont, QImage, QPainter

CELL_PX = 80
ANIM_END_S = 6.0
GRID_START_S, GRID_SPREAD_S, GRID_LINE_S = 0.0, 0.6, 0.5
RULER_IN_START_S, RULER_IN_S = 0.6, 0.8
PEN_START_S, PEN_EDGE_S = 1.4, 0.55
GHOST_START_S, GHOST_S = 3.6, 0.5
RULER_OUT_START_S, RULER_OUT_S = 4.4, 0.8
FADE_START_S, FADE_S = 5.2, 0.8
PARTICLE_EMIT_START_S, PARTICLE_EMIT_S, PARTICLE_LIFE_S = 1.0, 0.6, 4.2
RULER_THICKNESS_PX = 28
PEN_WIDTH_PX = 2.0
GLYPHS = "0123456789+-=/\\|_.:*#%@"
GLYPH_CELL_PX = 16
DEFAULT_PARTICLES = 4000


def clamp01(x: float) -> float:
    return max(0.0, min(1.0, x))


def progress(t: float, start: float, dur: float) -> float:
    return clamp01((t - start) / dur)


def ease_out_cubic(p: float) -> float:
    return 1.0 - (1.0 - p) ** 3


def ease_in_cubic(p: float) -> float:
    return p**3


def target_rect(width: int, height: int) -> QRectF:
    """左 1/3 布局的目标矩形（任务 60 的验收样例）。"""
    margin = 80
    return QRectF(margin, margin, width / 3 - margin * 1.5, height - margin * 2)


def make_glyph_atlas(path: Path) -> Path:
    """把字符海用到的字符画进一张横向图集（只写 debug 目录，供 Qt Quick 粒子当精灵图）。"""
    image = QImage(
        GLYPH_CELL_PX * len(GLYPHS), GLYPH_CELL_PX, QImage.Format.Format_ARGB32_Premultiplied
    )
    image.fill(Qt.GlobalColor.transparent)
    painter = QPainter(image)
    painter.setPen(QColor(235, 235, 235, 200))
    painter.setFont(QFont("Consolas", 10))
    for i, ch in enumerate(GLYPHS):
        cell = QRectF(i * GLYPH_CELL_PX, 0, GLYPH_CELL_PX, GLYPH_CELL_PX)
        painter.drawText(cell, int(Qt.AlignmentFlag.AlignCenter), ch)
    painter.end()
    path.parent.mkdir(parents=True, exist_ok=True)
    image.save(str(path))
    return path
