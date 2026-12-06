"""调查界面的纯逻辑：吸附、缩放变换、重叠与最小宽度校验、IoU。

全部不依赖 Qt，便于在 Linux 上做单元测试。坐标都是“工作区物理像素”，
画布负责在屏幕坐标和工作区坐标之间转换（见 ``ViewTransform``）。
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass

from wm.arrange.geom import denormalize_rect, normalize_rect, rects_overlap
from wm.types import Rect

GRID = 8  # 吸附网格（像素）
MIN_WINDOW = 96  # 缩放时窗口的最小边长（像素）

# 归一化矩形：(nx, ny, nw, nh)，相对工作区
NRect = tuple[float, float, float, float]


def snap_to_grid(value: int, grid: int = GRID) -> int:
    """把数值吸附到最近的网格线。"""
    return round(value / grid) * grid


def edge_targets(
    others: Sequence[Rect],
    work: Rect,
    *,
    axis: str,
    side: str,
    margin: int,
    gap: int,
) -> list[int]:
    """给出某条边可以吸附的目标坐标。

    Args:
        axis: ``"x"`` 或 ``"y"``。
        side: ``"near"``（左 / 上边）或 ``"far"``（右 / 下边）。
        margin: 工作区边距。
        gap: 窗口间距。

    为什么要这些目标：同边对齐、紧贴（间距为 0）和留一个标准间距，
    是排布里最常见的三种关系；工作区边距线让窗口自然停在“留边”位置。
    """
    targets: list[int] = []
    if axis == "x":
        lo, hi = work.x + margin, work.x + work.width - margin
        o_lo = [(o.x, o.x + o.width) for o in others]
    else:
        lo, hi = work.y + margin, work.y + work.height - margin
        o_lo = [(o.y, o.y + o.height) for o in others]
    if side == "near":
        targets.append(lo)
        for a, b in o_lo:
            targets.extend((a, b, b + gap))
    else:
        targets.append(hi)
        for a, b in o_lo:
            targets.extend((b, a, a - gap))
    return targets


def snap_edge(
    value: int,
    targets: Sequence[int],
    threshold: int,
    grid: int = GRID,
) -> tuple[int, int | None]:
    """吸附一条边：先找阈值内最近的邻居目标，没有就吸附网格。

    Returns:
        ``(吸附后的坐标, 命中的目标坐标或 None)``；命中目标时画布会画一条参考线。
    """
    best: int | None = None
    for t in targets:
        if abs(t - value) <= threshold and (best is None or abs(t - value) < abs(best - value)):
            best = t
    if best is not None:
        return best, best
    return snap_to_grid(value, grid), None


def _snap_move_axis(
    pos: int,
    size: int,
    near: Sequence[int],
    far: Sequence[int],
    threshold: int,
) -> tuple[int, int | None]:
    """移动时同时尝试吸附近边与远边，取偏移最小的一个。"""
    best_delta: int | None = None
    guide: int | None = None
    for t in near:
        d = t - pos
        if abs(d) <= threshold and (best_delta is None or abs(d) < abs(best_delta)):
            best_delta, guide = d, t
    for t in far:
        d = t - (pos + size)
        if abs(d) <= threshold and (best_delta is None or abs(d) < abs(best_delta)):
            best_delta, guide = d, t
    if best_delta is not None:
        return pos + best_delta, guide
    return snap_to_grid(pos), None


def clamp_rect(rect: Rect, work: Rect) -> Rect:
    """把矩形限制在工作区内（尺寸大于工作区时先缩小）。"""
    w = min(rect.width, work.width)
    h = min(rect.height, work.height)
    x = max(work.x, min(rect.x, work.x + work.width - w))
    y = max(work.y, min(rect.y, work.y + work.height - h))
    return Rect(x, y, w, h)


@dataclass(frozen=True)
class SnapResult:
    """吸附结果：新矩形 + 触发吸附的参考线（工作区坐标）。"""

    rect: Rect
    guides_x: tuple[int, ...] = ()
    guides_y: tuple[int, ...] = ()


def snap_move(
    rect: Rect,
    others: Sequence[Rect],
    work: Rect,
    *,
    margin: int = 8,
    gap: int = 8,
    threshold: int = 12,
) -> SnapResult:
    """拖动窗口时的吸附：整体平移，边对齐邻居 / 边距线，否则吸附 8 px 网格。"""
    rect = clamp_rect(rect, work)
    nx = edge_targets(others, work, axis="x", side="near", margin=margin, gap=gap)
    fx = edge_targets(others, work, axis="x", side="far", margin=margin, gap=gap)
    ny = edge_targets(others, work, axis="y", side="near", margin=margin, gap=gap)
    fy = edge_targets(others, work, axis="y", side="far", margin=margin, gap=gap)
    x, gx = _snap_move_axis(rect.x, rect.width, nx, fx, threshold)
    y, gy = _snap_move_axis(rect.y, rect.height, ny, fy, threshold)
    out = clamp_rect(Rect(x, y, rect.width, rect.height), work)
    return SnapResult(
        out,
        (gx,) if gx is not None else (),
        (gy,) if gy is not None else (),
    )


def snap_resize(
    rect: Rect,
    handle: str,
    others: Sequence[Rect],
    work: Rect,
    *,
    margin: int = 8,
    gap: int = 8,
    threshold: int = 12,
    min_size: int = MIN_WINDOW,
) -> SnapResult:
    """缩放窗口时的吸附。

    Args:
        rect: 已按鼠标位移算出的“未吸附”新矩形。
        handle: 被拖的边，字符集合 ``l`` ``r`` ``t`` ``b``（角为两个字符，如 ``"rb"``）。
    """
    left, top = rect.x, rect.y
    right, bottom = rect.x + rect.width, rect.y + rect.height
    gxs: list[int] = []
    gys: list[int] = []
    if "l" in handle:
        left, g = snap_edge(
            left,
            edge_targets(others, work, axis="x", side="near", margin=margin, gap=gap),
            threshold,
        )
        left = max(work.x, min(left, right - min_size))
        if g is not None:
            gxs.append(g)
    if "r" in handle:
        right, g = snap_edge(
            right,
            edge_targets(others, work, axis="x", side="far", margin=margin, gap=gap),
            threshold,
        )
        right = min(work.x + work.width, max(right, left + min_size))
        if g is not None:
            gxs.append(g)
    if "t" in handle:
        top, g = snap_edge(
            top,
            edge_targets(others, work, axis="y", side="near", margin=margin, gap=gap),
            threshold,
        )
        top = max(work.y, min(top, bottom - min_size))
        if g is not None:
            gys.append(g)
    if "b" in handle:
        bottom, g = snap_edge(
            bottom,
            edge_targets(others, work, axis="y", side="far", margin=margin, gap=gap),
            threshold,
        )
        bottom = min(work.y + work.height, max(bottom, top + min_size))
        if g is not None:
            gys.append(g)
    return SnapResult(Rect(left, top, right - left, bottom - top), tuple(gxs), tuple(gys))


def apply_resize_delta(origin: Rect, handle: str, dx: int, dy: int) -> Rect:
    """按拖动的边把鼠标位移加到原始矩形上（未吸附、未限制）。"""
    left, top = origin.x, origin.y
    right, bottom = origin.x + origin.width, origin.y + origin.height
    if "l" in handle:
        left += dx
    if "r" in handle:
        right += dx
    if "t" in handle:
        top += dy
    if "b" in handle:
        bottom += dy
    return Rect(left, top, right - left, bottom - top)


@dataclass(frozen=True)
class ViewTransform:
    """工作区（物理像素）到控件（逻辑像素）的等比缩放变换。

    等比缩放保持工作区原本的长宽比（常见的 16:9 / 16:10），任意控件尺寸、
    任意 DPI 缩放下都不会拉伸变形；多余空间留作四周空白，工作区居中。
    """

    work: Rect
    scale: float
    off_x: float
    off_y: float

    @classmethod
    def fit(cls, work: Rect, width: float, height: float, pad: float = 12.0) -> ViewTransform:
        aw = max(1.0, width - 2 * pad)
        ah = max(1.0, height - 2 * pad)
        scale = min(aw / work.width, ah / work.height)
        off_x = (width - work.width * scale) / 2
        off_y = (height - work.height * scale) / 2
        return cls(work, scale, off_x, off_y)

    def to_view(self, x: float, y: float) -> tuple[float, float]:
        return (
            self.off_x + (x - self.work.x) * self.scale,
            self.off_y + (y - self.work.y) * self.scale,
        )

    def to_work(self, vx: float, vy: float) -> tuple[float, float]:
        return (
            self.work.x + (vx - self.off_x) / self.scale,
            self.work.y + (vy - self.off_y) / self.scale,
        )


@dataclass(frozen=True)
class Issue:
    """窗口的违规提示。``kind`` 为 ``"narrow"`` 或 ``"overlap"``。"""

    kind: str
    message: str


def validate_window(
    rect: Rect,
    min_width: int,
    others: Mapping[int, Rect],
    names: Mapping[int, str],
    *,
    self_hwnd: int = -1,
) -> list[Issue]:
    """检查窗口是否窄于最小可用宽度（档位 0）或与其他窗口重叠。

    重叠是允许的，只做标记（用户可能故意叠放）。
    """
    issues: list[Issue] = []
    if rect.width < min_width:
        issues.append(Issue("narrow", f"太窄：{rect.width} < 最小可用宽度 {min_width}"))
    for hwnd, other in others.items():
        if hwnd != self_hwnd and rects_overlap(rect, other):
            issues.append(Issue("overlap", f"与「{names.get(hwnd, hwnd)}」重叠"))
    return issues


def to_normalized(rects: Mapping[int, Rect], work: Rect) -> dict[int, NRect]:
    """每个窗口矩形归一化到工作区比例，跨分辨率可比。"""
    return {h: normalize_rect(r, work) for h, r in rects.items()}


def from_normalized(rects: Mapping[int, NRect], work: Rect) -> dict[int, Rect]:
    """归一化矩形还原为像素矩形。"""
    return {h: denormalize_rect(r, work) for h, r in rects.items()}


def nrect_iou(a: NRect, b: NRect) -> float:
    """两个归一化矩形的交并比（IoU）。归一化只是常数缩放，IoU 与像素下一致。"""
    ax2, ay2 = a[0] + a[2], a[1] + a[3]
    bx2, by2 = b[0] + b[2], b[1] + b[3]
    iw = max(0.0, min(ax2, bx2) - max(a[0], b[0]))
    ih = max(0.0, min(ay2, by2) - max(a[1], b[1]))
    inter = iw * ih
    union = a[2] * a[3] + b[2] * b[3] - inter
    return inter / union if union > 0 else 0.0


def layout_iou_distance(a: Mapping[int, NRect], b: Mapping[int, NRect]) -> float:
    """两套布局的距离 = 1 − 各窗口 IoU 的平均（只比较双方都有的窗口）。

    没有公共窗口时返回 1.0（完全不同）。
    """
    common = sorted(a.keys() & b.keys())
    if not common:
        return 1.0
    return 1.0 - sum(nrect_iou(a[h], b[h]) for h in common) / len(common)
