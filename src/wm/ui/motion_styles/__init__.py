"""排布幻影的纯数据时间轴；真实窗口 SetWindowPos 不受动画影响。

调用方应立即完成真实窗口落位；这里不记录或决定真实窗口的落位时间。
坐标均为物理像素，显示器范围由调用方明确传入，不读取系统状态。
"""

from __future__ import annotations

from dataclasses import dataclass
from math import ceil

from wm.types import Rect
from wm.ui.motion import SPEED_SCALES

FRAME_BUDGET_MS = 12.0
BASE_FRAME_COST_MS = 1.0
LINE_COST_MS = 0.025
WINDOW_COST_MS = 0.45
GRID_STAGGER_MS = 12
GRID_STAGGER_CAP_MS = 120
GRID_ENTRY_MS = 500
GRID_HOLD_MS = 150
GRID_EXIT_MS = 220
DRAFT_MAT_MS = 180
DRAFT_RULER_MS = 250
DRAFT_DRAW_MS = 480
DRAFT_SETTLE_MS = 320
DRAFT_EXIT_MS = 220
GRID_SNAP_START = 0.7
# easeOutBack 的标准系数，提供小幅过冲并精确回到终点。
EASE_OUT_BACK_C1 = 1.70158
EASE_OUT_BACK_C3 = EASE_OUT_BACK_C1 + 1
DEGRADE_SPEED = {"lavish": "normal", "normal": "fast", "fast": "off"}


@dataclass(frozen=True)
class Move:
    old: Rect
    new: Rect


@dataclass(frozen=True)
class Moves:
    screen: Rect
    windows: tuple[Move, ...]


@dataclass(frozen=True)
class GridLine:
    axis: str
    position: float
    fine: bool


@dataclass(frozen=True)
class Snap:
    edge: str
    line: float
    offset: float


@dataclass(frozen=True)
class Step:
    name: str
    start_ms: float
    end_ms: float


@dataclass(frozen=True)
class Timeline:
    moves: Moves
    style: str
    speed: str
    duration_ms: float
    steps: tuple[Step, ...]
    lines: tuple[GridLine, ...]
    snaps: tuple[tuple[Snap, ...], ...]
    spring_scale: float
    degraded: bool
    estimated_frame_ms: float


@dataclass(frozen=True)
class Ghost:
    rect: tuple[float, float, float, float]
    opacity: float


@dataclass(frozen=True)
class Element:
    name: str
    progress: float
    opacity: float
    line: GridLine | None = None
    exit_progress: float = 0.0


@dataclass(frozen=True)
class FrameState:
    ghosts: tuple[Ghost, ...]
    elements: tuple[Element, ...]


def grid_lines(moves: Moves) -> tuple[GridLine, ...]:
    """大网格以 2K 宽度八等分为基准，细网格围绕目标边增加。"""
    screen = moves.screen
    if screen.width <= 0 or screen.height <= 0:
        raise ValueError("屏幕矩形必须有正宽高")
    spacing = screen.width / 8
    lines = [GridLine("x", screen.x + i * spacing, False) for i in range(9)]
    lines += [
        GridLine("y", screen.y + i * spacing, False)
        for i in range(ceil(screen.height / spacing) + 1)
        if i * spacing <= screen.height
    ]
    # 更多窗口时细线间距减小，且去重避免重复绘制。
    density = min(8, max(1, len(moves.windows)))
    delta = spacing / (2 + density)
    for move in moves.windows:
        for axis, edge, low, high in (
            ("x", move.new.x, screen.x, screen.x + screen.width),
            ("x", move.new.x + move.new.width, screen.x, screen.x + screen.width),
            ("y", move.new.y, screen.y, screen.y + screen.height),
            ("y", move.new.y + move.new.height, screen.y, screen.y + screen.height),
        ):
            lines.extend(
                GridLine(axis, p, True)
                for p in (edge + i * delta for i in range(-density, density + 1))
                if low <= p <= high
            )
    unique: dict[tuple[str, float], GridLine] = {}
    for line in lines:
        key = (line.axis, line.position)
        if key not in unique or not line.fine:
            unique[key] = line
    return tuple(unique.values())


def snap_edges(rect: Rect, lines: tuple[GridLine, ...]) -> tuple[Snap, ...]:
    """返回每条目标边最近的同轴粗线及从边到线的有符号偏移。"""
    result = []
    for name, axis, edge in (
        ("left", "x", rect.x),
        ("top", "y", rect.y),
        ("right", "x", rect.x + rect.width),
        ("bottom", "y", rect.y + rect.height),
    ):
        candidates = [line.position for line in lines if line.axis == axis and not line.fine]
        if not candidates:
            raise ValueError(f"缺少 {axis} 方向网格线")
        nearest = min(candidates, key=lambda p: (abs(p - edge), p))
        result.append(Snap(name, nearest, nearest - edge))
    return tuple(result)


def _steps(style: str, speed: str) -> tuple[Step, ...]:
    if style == "grid":
        parts = (("enter", GRID_ENTRY_MS), ("hold", GRID_HOLD_MS), ("exit", GRID_EXIT_MS))
    elif speed == "fast":
        parts = (("draw", DRAFT_DRAW_MS), ("settle", DRAFT_SETTLE_MS))
    else:
        parts = (
            ("mat", DRAFT_MAT_MS),
            ("ruler", DRAFT_RULER_MS),
            ("draw", DRAFT_DRAW_MS),
            ("settle", DRAFT_SETTLE_MS),
            ("exit", DRAFT_EXIT_MS),
        )
    scale = SPEED_SCALES[speed]
    cursor = 0.0
    steps = []
    for name, duration in parts:
        end = cursor + duration * scale
        steps.append(Step(name, cursor, end))
        cursor = end
    return tuple(steps)


def _estimate_frame_ms(moves: Moves, lines: tuple[GridLine, ...], speed: str) -> float:
    if speed == "off":
        return 0.0
    return BASE_FRAME_COST_MS + len(lines) * LINE_COST_MS + len(moves.windows) * WINDOW_COST_MS


def build_timeline(moves: Moves, style: str, speed: str, *, rich_motion: bool) -> Timeline:
    """生成确定性时间轴；逐档降级直到估算不超预算。"""
    if style not in ("off", "grid", "drafting"):
        raise ValueError(f"未知动画风格：{style}")
    if speed not in SPEED_SCALES:
        raise ValueError(f"未知动画速度：{speed}")
    lines = grid_lines(moves) if style == "grid" and rich_motion else ()
    snaps = tuple(snap_edges(move.new, lines) for move in moves.windows) if lines else ()
    effective = speed if style != "off" and rich_motion else "off"
    cost = _estimate_frame_ms(moves, lines, effective)
    degraded = False
    while cost > FRAME_BUDGET_MS:
        effective = DEGRADE_SPEED[effective]
        degraded = True
        cost = _estimate_frame_ms(moves, lines, effective)
    steps = _steps(style, effective) if effective != "off" else ()
    return Timeline(
        moves,
        style,
        effective,
        steps[-1].end_ms if steps else 0.0,
        steps,
        lines,
        snaps,
        SPEED_SCALES.get(effective, 0.0),
        degraded,
        cost,
    )


def _progress(start: float, end: float, time: float) -> float:
    return min(1.0, max(0.0, (time - start) / (end - start)))


def frame_state(timeline: Timeline, t_ms: float) -> FrameState:
    """按任意时间直接采样，无帧时钟或历史状态依赖。"""
    if not timeline.steps:
        return FrameState(tuple(Ghost(_rect(move.new), 1.0) for move in timeline.moves.windows), ())
    t = min(max(t_ms, 0.0), timeline.duration_ms)
    steps = {step.name: step for step in timeline.steps}
    if timeline.style == "grid":
        entry = steps["enter"]
        progress = _progress(
            entry.start_ms + (entry.end_ms - entry.start_ms) * GRID_SNAP_START, entry.end_ms, t
        )
        # 小幅过冲保留吸附手感，结束时精确回到目标矩形。
        if 0 < progress < 1:
            progress = (
                1 + EASE_OUT_BACK_C3 * (progress - 1) ** 3 + EASE_OUT_BACK_C1 * (progress - 1) ** 2
            )
    else:
        settle = steps["settle"]
        progress = _progress(settle.start_ms, settle.end_ms, t)
    ghosts = tuple(
        Ghost(_interpolate(move.old, move.new, progress), 1.0) for move in timeline.moves.windows
    )
    elements = _elements(timeline, t)
    return FrameState(ghosts, elements)


def _rect(rect: Rect) -> tuple[float, float, float, float]:
    return float(rect.x), float(rect.y), float(rect.width), float(rect.height)


def _interpolate(old: Rect, new: Rect, progress: float) -> tuple[float, float, float, float]:
    return tuple(a + (b - a) * progress for a, b in zip(_rect(old), _rect(new), strict=True))  # type: ignore[return-value]


def _elements(timeline: Timeline, time: float) -> tuple[Element, ...]:
    steps = {step.name: step for step in timeline.steps}
    if timeline.style != "grid":
        return tuple(
            Element(
                step.name,
                _progress(step.start_ms, step.end_ms, time),
                float(time >= step.start_ms and time < timeline.duration_ms),
            )
            for step in timeline.steps
        )
    entry, exit_step = steps["enter"], steps["exit"]
    exit_progress = _progress(exit_step.start_ms, exit_step.end_ms, time)
    stagger = min(GRID_STAGGER_MS, GRID_STAGGER_CAP_MS / max(1, len(timeline.lines) - 1))
    scale = SPEED_SCALES[timeline.speed]
    return tuple(
        Element(
            "grid",
            _progress(entry.start_ms + i * stagger * scale, entry.end_ms, time),
            1.0 - exit_progress,
            line,
            exit_progress,
        )
        for i, line in enumerate(timeline.lines)
    )
