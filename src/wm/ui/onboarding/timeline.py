"""引导 Demo 的时间轴：把循环进度 ``t ∈ [0, 1]`` 换算成每一帧要画什么（纯函数，不依赖 Qt）。

为什么单独抽成纯函数：动画的“好不好看”只能靠眼睛，但“每个时刻元素在哪、有多透明”
是确定的数字，拆出来就能不开窗口直接单测（起点 = 终点、关键帧位置、边界值）。
绘制（``demo_paint``）只负责把这里的数据画出来。

坐标全部是**单位坐标**：舞台左上角 (0, 0)，右下角 (1, 1)，绘制时再乘舞台像素尺寸。
所有 Demo 在 ``t = 0`` 和 ``t = 1`` 时画面一致，循环接缝处不会跳。
"""

from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass
from typing import Final, NamedTuple

from wm.ui.tokens import SPRING_BOUNCY, SPRING_SPATIAL

# 一次循环的秒数（规格要求 3–4 秒）
CYCLE_SECONDS: Final = 3.6
# 弹簧时间轴换算：把“段内进度 0–1”映射成这么多秒的真实弹簧响应；
# 令牌里的弹簧约 0.2–0.4 s 就稳定，Demo 里放慢一点才看得清弹性
SPRING_SPAN_SECONDS: Final = 0.6
# 各 Demo 的静态关键帧位置（动画关闭时画这一帧，要能一眼看出这张卡讲什么）
STATIC_T: Final = {"fit": 0.70, "arrange": 0.80, "stack": 0.30, "edge": 0.50}
DEMO_KINDS: Final = tuple(STATIC_T)

STACK_CARD_COUNT: Final = 4
EDGE_MENU_ITEMS: Final = 3
EDGE_UNDO_ITEM: Final = EDGE_MENU_ITEMS - 1  # 菜单最后一项是“撤销”


class Box(NamedTuple):
    """单位坐标下的矩形：左、上、宽、高。"""

    x: float
    y: float
    w: float
    h: float


# --------------------------------------------------------------------------- 基础函数


def clamp01(value: float) -> float:
    return min(1.0, max(0.0, value))


def segment(t: float, start: float, end: float) -> float:
    """``t`` 在 ``[start, end]`` 这一段里走到了多少（0–1，段外夹紧）。"""
    if end <= start:
        return 1.0 if t >= end else 0.0
    return clamp01((t - start) / (end - start))


def lerp(a: float, b: float, p: float) -> float:
    return a * (1.0 - p) + b * p  # 端点处精确等于 a / b，不带浮点误差


def lerp_box(a: Box, b: Box, p: float) -> Box:
    return Box(*(lerp(u, v, p) for u, v in zip(a, b, strict=True)))


def ease_out(p: float) -> float:
    """三次减速：先快后慢（元素进入）。"""
    return 1.0 - (1.0 - clamp01(p)) ** 3


def ease_in_out(p: float) -> float:
    """平滑起止（位置 / 大小的一次性变化）。"""
    p = clamp01(p)
    return p * p * (3.0 - 2.0 * p)


def pulse(t: float, start: float, end: float) -> float:
    """在 ``[start, end]`` 内 0 → 1 → 0 的一次脉冲（按键按下又抬起）。"""
    return math.sin(math.pi * segment(t, start, end))


def spring_progress(p: float, params: tuple[float, float, float]) -> float:
    """弹簧阶跃响应的闭式解：段内进度 ``p`` → 位置系数（欠阻尼时会越过 1 再回落）。

    ``params`` 是令牌里的 ``(刚度, 阻尼, 质量)``。用闭式解而不是逐帧积分，
    才能做到“同一个 ``t`` 永远得到同一个结果”，纯函数、可单测、可随意跳帧。
    """
    p = clamp01(p)
    if p >= 1.0:
        return 1.0
    stiffness, damping, mass = params
    omega = math.sqrt(stiffness / mass)
    zeta = damping / (2.0 * math.sqrt(stiffness * mass))
    seconds = p * SPRING_SPAN_SECONDS
    if zeta >= 1.0:  # 临界 / 过阻尼：按临界阻尼近似，不会过冲
        return 1.0 - math.exp(-omega * seconds) * (1.0 + omega * seconds)
    omega_d = omega * math.sqrt(1.0 - zeta * zeta)
    decay = math.exp(-zeta * omega * seconds)
    return 1.0 - decay * (
        math.cos(omega_d * seconds) + zeta * omega / omega_d * math.sin(omega_d * seconds)
    )


# --------------------------------------------------------------------------- ① 一键适配

FIT_BIG: Final = Box(0.06, 0.08, 0.88, 0.84)  # 收拢前：窗口铺满舞台
FIT_FITTED: Final = Box(0.10, 0.14, 0.46, 0.50)  # 收拢后：刚好装下内容
FIT_TOAST: Final = Box(0.58, 0.72, 0.38, 0.20)  # 右下角结果 Toast 的最终位置
FIT_TOAST_RISE: Final = 0.06  # Toast 从下方这么多（单位坐标）滑上来


@dataclass(frozen=True)
class FitFrame:
    window: Box
    key_press: float  # 快捷键键帽的按下程度 0–1
    toast_alpha: float
    toast_dy: float  # Toast 相对最终位置的竖直偏移（≥ 0，向下）


def fit_frame(t: float) -> FitFrame:
    t = clamp01(t)
    regrow = ease_in_out(segment(t, 0.90, 1.0))  # 末尾放回去，下一轮从头演示
    shrink = ease_in_out(segment(t, 0.18, 0.50)) * (1.0 - regrow)
    toast_in = segment(t, 0.50, 0.62)
    toast_out = segment(t, 0.88, 0.94)
    return FitFrame(
        window=lerp_box(FIT_BIG, FIT_FITTED, shrink),
        key_press=pulse(t, 0.08, 0.22),
        toast_alpha=ease_out(toast_in) * (1.0 - toast_out),
        toast_dy=(1.0 - ease_out(toast_in)) * FIT_TOAST_RISE,
    )


# --------------------------------------------------------------------------- ② 多窗口排布

# 杂乱 → 田字格（2×2，留缝）；顺序固定，下标就是窗口编号
ARRANGE_MESSY: Final = (
    Box(0.10, 0.16, 0.44, 0.40),
    Box(0.36, 0.06, 0.40, 0.46),
    Box(0.22, 0.40, 0.42, 0.42),
    Box(0.52, 0.34, 0.40, 0.44),
)
ARRANGE_GRID: Final = (
    Box(0.04, 0.06, 0.44, 0.42),
    Box(0.52, 0.06, 0.44, 0.42),
    Box(0.04, 0.52, 0.44, 0.42),
    Box(0.52, 0.52, 0.44, 0.42),
)
ARRANGE_START: Final = 0.18
ARRANGE_STAGGER: Final = 0.04  # 相邻窗口晚出发的时间占比
ARRANGE_TRAVEL: Final = 0.34  # 每个窗口弹到位占的时间占比


@dataclass(frozen=True)
class ArrangeFrame:
    windows: tuple[Box, ...]
    guide_alpha: float  # 田字格辅助线的透明度


def arrange_frame(t: float) -> ArrangeFrame:
    t = clamp01(t)
    reset = ease_in_out(segment(t, 0.88, 1.0))
    boxes = []
    for i, (messy, grid) in enumerate(zip(ARRANGE_MESSY, ARRANGE_GRID, strict=True)):
        start = ARRANGE_START + i * ARRANGE_STAGGER
        p = spring_progress(segment(t, start, start + ARRANGE_TRAVEL), SPRING_BOUNCY["soft"])
        boxes.append(lerp_box(messy, grid, p * (1.0 - reset)))
    guide = ease_out(segment(t, 0.40, 0.60)) * (1.0 - segment(t, 0.88, 0.95))
    return ArrangeFrame(windows=tuple(boxes), guide_alpha=guide)


# --------------------------------------------------------------------------- ③ 叠放切换


@dataclass(frozen=True)
class CardState:
    index: int
    slot: float  # 0 = 最前面，数字越大越靠后（可以是小数，表示正在移动）
    alpha: float
    lift: float  # 离开最前面时向上抬起的程度 0–1


@dataclass(frozen=True)
class StackFrame:
    cards: tuple[CardState, ...]  # 按绘制顺序：最靠后的在前
    active: int  # 当前高亮（最前面）的窗口编号
    key_press: float


def stack_frame(t: float) -> StackFrame:
    t = clamp01(t)
    count = STACK_CARD_COUNT
    scaled = t * count
    step = min(count - 1, int(scaled))
    u = scaled - step  # 本步内的进度
    move = ease_in_out(segment(u, 0.35, 0.85))
    cards = []
    for i in range(count):
        rel = (i - step) % count
        if rel == 0:  # 最前面的卡：先抬起淡出，再从最后面淡入
            if move < 0.5:
                state = CardState(i, 0.0, 1.0 - 2.0 * move, 2.0 * move)
            else:
                state = CardState(i, float(count - 1), 2.0 * move - 1.0, 0.0)
        else:
            state = CardState(i, rel - move, 1.0, 0.0)
        cards.append(state)
    cards.sort(key=lambda c: -c.slot)
    active = (step + 1) % count if move >= 0.5 else step % count
    return StackFrame(cards=tuple(cards), active=active, key_press=pulse(u, 0.15, 0.40))


# --------------------------------------------------------------------------- ④ 边缘条与撤销

EDGE_CAPSULE: Final = Box(0.955, 0.34, 0.03, 0.32)
EDGE_MENU: Final = Box(0.60, 0.18, 0.32, 0.64)
EDGE_WIN_SMALL: Final = Box(0.06, 0.22, 0.34, 0.40)
EDGE_WIN_BIG: Final = Box(0.04, 0.08, 0.50, 0.80)  # 撤销后找回的“原来的样子”
EDGE_CURSOR_REST: Final = (0.80, 0.90)
EDGE_CURSOR_CAPSULE: Final = (0.965, 0.50)


@dataclass(frozen=True)
class EdgeFrame:
    shine: float  # 高光扫过胶囊的进度（0 和 1 表示没在扫）
    menu: float  # 菜单飞出程度，弹簧过冲时会略大于 1
    menu_alpha: float
    hot_item: int  # 高亮的菜单项，-1 没有
    window: Box
    origin_alpha: float  # “原位置”虚线框的透明度
    badge: float  # “已还原”徽标的透明度
    cursor: tuple[float, float]
    cursor_alpha: float
    click: float  # 鼠标按下程度 0–1


def _edge_menu(t: float) -> tuple[float, float]:
    fly = spring_progress(segment(t, 0.30, 0.55), SPRING_BOUNCY["strong"])
    close = ease_in_out(segment(t, 0.66, 0.74))
    alpha = ease_out(segment(t, 0.30, 0.38)) * (1.0 - close)
    return fly * (1.0 - close), alpha


def _edge_cursor(t: float) -> tuple[float, float]:
    to_capsule = ease_in_out(segment(t, 0.04, 0.18))
    to_item = ease_in_out(segment(t, 0.50, 0.58))
    item_pos = (
        EDGE_MENU.x + EDGE_MENU.w * 0.5,
        EDGE_MENU.y + EDGE_MENU.h * (EDGE_UNDO_ITEM + 0.5) / EDGE_MENU_ITEMS,
    )
    x = lerp(lerp(EDGE_CURSOR_REST[0], EDGE_CURSOR_CAPSULE[0], to_capsule), item_pos[0], to_item)
    y = lerp(lerp(EDGE_CURSOR_REST[1], EDGE_CURSOR_CAPSULE[1], to_capsule), item_pos[1], to_item)
    return x, y


def edge_frame(t: float) -> EdgeFrame:
    t = clamp01(t)
    menu, menu_alpha = _edge_menu(t)
    undo = spring_progress(segment(t, 0.66, 0.82), SPRING_SPATIAL["default"])
    reset = ease_in_out(segment(t, 0.90, 1.0))
    window = lerp_box(EDGE_WIN_SMALL, EDGE_WIN_BIG, undo * (1.0 - reset))
    origin = ease_out(segment(t, 0.30, 0.40)) * (1.0 - segment(t, 0.82, 0.88))
    badge = ease_out(segment(t, 0.80, 0.88)) * (1.0 - segment(t, 0.94, 0.99))
    click = max(pulse(t, 0.14, 0.24), pulse(t, 0.60, 0.68))
    return EdgeFrame(
        shine=segment(t, 0.20, 0.40),
        menu=menu,
        menu_alpha=menu_alpha,
        hot_item=EDGE_UNDO_ITEM if 0.58 <= t < 0.70 else -1,
        window=window,
        origin_alpha=origin,
        badge=badge,
        cursor=_edge_cursor(t),
        cursor_alpha=ease_out(segment(t, 0.0, 0.04)) * (1.0 - segment(t, 0.72, 0.80)),
        click=click,
    )


# 种类名 → 帧函数；demos / 测试按名查表，新增 Demo 只改这里
FRAME_FUNCS: Final[dict[str, Callable[[float], object]]] = {
    "fit": fit_frame,
    "arrange": arrange_frame,
    "stack": stack_frame,
    "edge": edge_frame,
}
