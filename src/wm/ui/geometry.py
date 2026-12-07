"""界面层用到的坐标换算与尺寸计算（纯函数，单元测试可在任何系统上跑）。

为什么需要换算：程序在入口处开启了 Per-Monitor-V2 DPI 感知，``wm.winapi`` /
``wm.prober`` 给出的所有矩形都是**物理像素**；而 Qt 的窗口坐标是**逻辑坐标**
（物理像素 ÷ 该屏幕的缩放比例 devicePixelRatio）。例如 150% 缩放的屏幕上，
物理宽 1500 px 的窗口在 Qt 里只有 1000 个逻辑单位宽。不换算的话，浮层边框会画得
比目标窗口大一圈、而且位置偏移。

Qt 6 在 Windows 上的规则：每块屏幕的左上角在两套坐标里数值相同（称为“原点”），
屏幕内部的点相对原点按比例缩小，即::

    逻辑 = 原点 + (物理 - 原点) / dpr
"""

from __future__ import annotations

from dataclasses import dataclass

from wm.types import Rect

# 微调时窗口宽高的下限（物理像素）。再小的窗口几乎没法用，也避免按住方向键缩没了。
FINE_TUNE_MIN_SIZE_PX = 120


@dataclass(frozen=True)
class ScreenGeom:
    """一块屏幕在 Qt 里的几何信息。

    Attributes:
        x: 屏幕左上角横坐标（逻辑坐标；按 Qt 规则也等于物理坐标）。
        y: 屏幕左上角纵坐标。
        width: 屏幕逻辑宽度（``QScreen.geometry().width()``）。
        height: 屏幕逻辑高度。
        dpr: 缩放比例（``QScreen.devicePixelRatio()``，150% 缩放时为 1.5）。
    """

    x: int
    y: int
    width: int
    height: int
    dpr: float

    def physical_rect(self) -> Rect:
        """屏幕在物理像素坐标系里的范围（原点不变，宽高乘以缩放比例）。"""
        return Rect(
            x=self.x,
            y=self.y,
            width=round(self.width * self.dpr),
            height=round(self.height * self.dpr),
        )


def _contains(rect: Rect, px: int, py: int) -> bool:
    return rect.x <= px < rect.x + rect.width and rect.y <= py < rect.y + rect.height


def _distance_sq(rect: Rect, px: int, py: int) -> int:
    """点到矩形的最短距离的平方（点在矩形内时为 0）。"""
    dx = max(rect.x - px, 0, px - (rect.x + rect.width - 1))
    dy = max(rect.y - py, 0, py - (rect.y + rect.height - 1))
    return dx * dx + dy * dy


def find_screen(px: int, py: int, screens: list[ScreenGeom]) -> ScreenGeom | None:
    """找到包含物理坐标点 ``(px, py)`` 的屏幕；点不在任何屏幕上时取最近的一块。

    Returns:
        对应的 ``ScreenGeom``；``screens`` 为空时返回 ``None``。
    """
    if not screens:
        return None
    for screen in screens:
        if _contains(screen.physical_rect(), px, py):
            return screen
    return min(screens, key=lambda s: _distance_sq(s.physical_rect(), px, py))


def physical_to_logical_point(px: int, py: int, screen: ScreenGeom) -> tuple[float, float]:
    """把物理坐标点换算成 Qt 逻辑坐标（见模块说明中的公式）。"""
    dpr = screen.dpr if screen.dpr > 0 else 1.0
    return (screen.x + (px - screen.x) / dpr, screen.y + (py - screen.y) / dpr)


def physical_to_logical_rect(rect: Rect, screens: list[ScreenGeom]) -> Rect:
    """把物理像素矩形换算成 Qt 逻辑坐标矩形。

    用矩形中心点所在的屏幕的缩放比例换算整个矩形。窗口跨两块不同缩放的屏幕时
    只能近似，但目标窗口绝大部分时间只在一块屏幕上。

    Args:
        rect: 物理像素矩形（来自 ``wm.winapi`` / ``wm.prober``）。
        screens: 当前全部屏幕（通常来自 ``qt_screens()``）。

    Returns:
        逻辑坐标矩形（四舍五入为整数）；没有屏幕信息时原样返回。
    """
    screen = find_screen(rect.x + rect.width // 2, rect.y + rect.height // 2, screens)
    if screen is None:
        return rect
    left, top = physical_to_logical_point(rect.x, rect.y, screen)
    right, bottom = physical_to_logical_point(rect.x + rect.width, rect.y + rect.height, screen)
    x, y = round(left), round(top)
    return Rect(x=x, y=y, width=round(right) - x, height=round(bottom) - y)


def qt_screens() -> list[ScreenGeom]:
    """读取当前 Qt 已知的全部屏幕（需要已创建 ``QGuiApplication``）。"""
    from PySide6.QtGui import QGuiApplication

    result: list[ScreenGeom] = []
    for screen in QGuiApplication.screens():
        geo = screen.geometry()
        result.append(
            ScreenGeom(
                x=geo.x(),
                y=geo.y(),
                width=geo.width(),
                height=geo.height(),
                dpr=float(screen.devicePixelRatio()),
            )
        )
    return result


def place_card(target: Rect, card_w: int, card_h: int, bounds: Rect, gap: int = 8) -> Rect:
    """为探测进度小卡片选位置（逻辑坐标）。

    优先放在目标窗口**外面**左上方，其次左下方，都放不下（例如窗口已最大化）
    才放进窗口内部左上角。放在外面是为了不挡住正在被测量的内容，方便用户观察。

    Args:
        target: 目标窗口矩形（逻辑坐标）。
        card_w: 卡片宽度。
        card_h: 卡片高度。
        bounds: 卡片允许出现的范围（通常是屏幕的逻辑矩形）。
        gap: 卡片与窗口边缘的间距。

    Returns:
        卡片矩形（逻辑坐标），保证尽量落在 ``bounds`` 内。
    """
    candidates = (
        Rect(target.x, target.y - gap - card_h, card_w, card_h),  # 外面左上方
        Rect(target.x, target.y + target.height + gap, card_w, card_h),  # 外面左下方
        Rect(target.x + gap * 2, target.y + gap * 2, card_w, card_h),  # 窗口内左上角
    )
    for cand in candidates:
        if (
            cand.x >= bounds.x
            and cand.y >= bounds.y
            and cand.x + cand.width <= bounds.x + bounds.width
            and cand.y + cand.height <= bounds.y + bounds.height
        ):
            return cand
    # 都放不下：用窗口内左上角，再平移回范围内
    inside = candidates[-1]
    x = min(max(inside.x, bounds.x), max(bounds.x, bounds.x + bounds.width - card_w))
    y = min(max(inside.y, bounds.y), max(bounds.y, bounds.y + bounds.height - card_h))
    return Rect(x, y, card_w, card_h)


def bottom_right_rect(area: Rect, width: int, height: int, margin: int = 16) -> Rect:
    """在 ``area``（通常是工作区的逻辑矩形）右下角放一个 ``width × height`` 的卡片。"""
    x = area.x + area.width - width - margin
    y = area.y + area.height - height - margin
    return Rect(max(area.x, x), max(area.y, y), width, height)


def fine_tune_rect(
    current: Rect,
    dw: int,
    dh: int,
    work_area: Rect,
    *,
    min_size: int = FINE_TUNE_MIN_SIZE_PX,
) -> Rect:
    """计算微调一步之后的窗口矩形（物理像素）。

    规则：宽高各加上 ``dw`` / ``dh``，但不小于 ``min_size``；左上角保持不动，
    再用 ``prober.place_rect`` 把结果钳进工作区（宽高不超过工作区，位置平移回工作区内）。
    这样方向键的效果就像在拖窗口的右下角。

    Args:
        current: 当前可见边框（物理像素）。
        dw: 宽度变化量（右键 +，左键 −）。
        dh: 高度变化量（下键 +，上键 −）。
        work_area: 所在显示器工作区（物理像素）。
        min_size: 宽高下限。

    Returns:
        新的目标矩形（物理像素）。
    """
    width = max(min_size, current.width + dw)
    height = max(min_size, current.height + dh)
    from wm.prober import place_rect

    return place_rect(current, width, height, work_area)
