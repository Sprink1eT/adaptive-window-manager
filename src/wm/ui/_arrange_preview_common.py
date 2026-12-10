"""排布预览共享数据、视觉常量与按键映射。"""

from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from typing import Protocol

from PySide6.QtCore import Qt
from PySide6.QtGui import (
    QFont,
)

from wm.types import (
    ArrangeWindowInput,
    EnvelopeSource,
    LayoutCandidate,
    Rect,
    WindowPlacement,
    WindowRole,
)
from wm.ui.theme import transparency_enabled
from wm.ui.theme_manager import base_font
from wm.ui.tokens import RADIUS, SIZE, SPACE, TYPE

# --------------------------------------------------------------------------- 令牌派生量

# 桌面压暗：取“阴影基色”的色相（黑）并替换透明度，不新增颜色令牌。
# 蒙版只负责把背景压下去、让卡片跳出来：正常 25%；系统关了“透明效果”（降低透明度）时
# 退到 40%，没有半透明材质帮忙，需要更深的底色保证卡片可读（任务 55b 规格 2）。
DIM_ALPHA = 0x66  # 40%：降低透明度时使用
DIM_ALPHA_LIGHT = 0x40  # 25%：默认
SNAP_THRESHOLD_PX = 12  # 吸附阈值（物理像素，规格 4）
SNAP_GRID_COLUMNS = 12  # 网格吸附：工作区宽度 12 等分，覆盖二分、三分、四分线
NUDGE_PX = 16  # Shift+方向键微调步长（物理像素）
GHOST_RADIUS = RADIUS["control"]  # 幽灵框圆角
GHOST_STROKE = SIZE["stroke"]  # 幽灵框描边 1 px
FOCUS_RING = SIZE["focus_stroke"]  # 选中项焦点环 2 px
_TRAIL_LEN = 16  # 蜂群拖尾点数
_TRAIL_RADIUS = 7.0
SLIDE_SPEED = "normal"  # 250 ms：蜂群拖尾要有足够的时间被看见
SLIDE_CURVE = "emphasized_decel"  # 起步猛、收尾软：被连切打断后也不显“粘”
LABEL_INSET = SPACE["sm"]  # 标签离幽灵框边缘 8 px
STACK_INSET = SPACE["sm"]  # 叠放格里的窗口逐层内缩 8 px
HUD_CONTENT_WIDTH = SIZE["page_max_width"] // 2  # 提示面板内容宽下限 480（8 px 栅格）
HUD_MAX_WIDTH = SIZE["page_max_width"]  # 再宽也不超过页面内容列上限
HINT_COLUMNS = 4  # 键位说明默认 4 列；放不下时依次重排成 3 列、2 列
WHY_COLUMNS = 4  # “为什么这样排”里代价分项的列数：名称 / 数值 / 名称 / 数值


def dim_alpha() -> int:
    """当前蒙版透明度：随系统“透明效果”开关降级（见 ``DIM_ALPHA_LIGHT``）。"""
    return DIM_ALPHA_LIGHT if transparency_enabled() else DIM_ALPHA


# --------------------------------------------------------------------------- 文案

TITLE = "排布预览"
APPLY_LABEL = "应用"
CANCEL_LABEL = "取消"
UNMEASURED_LABEL = "未测量"
UNPLACED_LABEL = "未移动"
RELAX_LABEL = "已放宽约束"
TOTAL_COST_LABEL = "总代价"
CANDIDATE_BADGE = "候选 {index}/{count}"
SELECTED_LABEL = "选中：{name}"

ROLE_LABELS: dict[WindowRole, str] = {
    WindowRole.PRIMARY: "主角",
    WindowRole.COMPANION: "伴随",
    WindowRole.REFERENCE: "参考",
    WindowRole.AMBIENT: "背景",
    WindowRole.EXCLUDED: "排除",
}

# 代价分项中文名（键与 ``ArrangeWeights`` 字段一致）
COST_LABELS: dict[str, str] = {
    "shortfall": "尺寸不足",
    "growth": "超出饱和",
    "role_order": "角色次序",
    "aspect": "长宽比",
    "eccentricity": "偏心",
    "adjacency": "相邻",
    "free_space": "留白",
    "edge_dock": "贴边",
    "alignment": "对齐",
    "stability": "稳定",
    "preference": "偏好",
}

# 提示面板上的键位说明：每项是 (键组合, 短说明, 完整说明)。
# 短说明控制在 2–4 个字，640 px 宽的屏幕上也不会把面板撑宽；完整说明放进 tooltip。
KEY_HINTS: tuple[tuple[tuple[str, str, str], ...], ...] = (
    (
        ("Tab", "换候选", "Tab / Shift+Tab 切换候选排布"),
        ("Enter", APPLY_LABEL, "Enter 应用当前候选"),
        ("Esc", CANCEL_LABEL, "Esc 取消并关闭预览"),
        ("?", "为什么", "展开 / 收起“为什么这样排”"),
    ),
    (
        ("P", "设为主角", "把选中窗口设为主角并重新求解"),
        ("X", "排除", "排除选中窗口（不参与排布）"),
        ("L", "锁定", "锁定选中窗口的位置"),
        ("←+→+↑+↓", "选窗口", "方向键在窗口之间移动选中项"),
    ),
    (
        ("Alt", "拖动不吸附", "拖动卡片移动或缩放；按住 Alt 临时关闭吸附"),
        ("Shift", "+方向微调", "Shift+方向键微调选中卡片的位置"),
    ),
)

# 预览期间临时注册的全局热键：(热键名, 组合键, 动作, 是否允许长按重复)
_KEY_BINDINGS: tuple[tuple[str, str, str, bool], ...] = (
    ("arrange_preview_next", "Tab", "next", False),
    ("arrange_preview_prev", "Shift+Tab", "prev", False),
    ("arrange_preview_accept", "Enter", "accept", False),
    ("arrange_preview_cancel", "Esc", "cancel", False),
    ("arrange_preview_left", "Left", "left", True),
    ("arrange_preview_right", "Right", "right", True),
    ("arrange_preview_up", "Up", "up", True),
    ("arrange_preview_down", "Down", "down", True),
    ("arrange_preview_nudge_left", "Shift+Left", "nudge_left", True),
    ("arrange_preview_nudge_right", "Shift+Right", "nudge_right", True),
    ("arrange_preview_nudge_up", "Shift+Up", "nudge_up", True),
    ("arrange_preview_nudge_down", "Shift+Down", "nudge_down", True),
    ("arrange_preview_primary", "P", "primary", False),
    ("arrange_preview_exclude", "X", "exclude", False),
    ("arrange_preview_lock", "L", "lock", False),
    ("arrange_preview_why", "Shift+/", "why", False),
)

_DIRECTIONS: dict[str, tuple[int, int]] = {
    "left": (-1, 0),
    "right": (1, 0),
    "up": (0, -1),
    "down": (0, 1),
}


_ARROW_KEYS: dict[int, str] = {
    Qt.Key.Key_Left: "left",
    Qt.Key.Key_Right: "right",
    Qt.Key.Key_Up: "up",
    Qt.Key.Key_Down: "down",
}


class KeyGrabber(Protocol):
    """预览期间临时接管按键的协议（默认实现是 ``wm.hotkey.HotkeyManager``）。"""

    def register(
        self,
        name: str,
        combo: str,
        callback: Callable[[], None],
        *,
        allow_no_modifier: bool = False,
        repeat: bool = False,
    ) -> bool: ...

    def unregister(self, name: str) -> bool: ...


def preview_window_flags() -> Qt.WindowType:
    """幽灵框浮层的窗口标志（单独成函数，方便测试断言）。

    不再鼠标穿透：卡片要接收拖动。浮层只盖工作区，预览期间点击落在蒙版上不会误触下面的窗口。
    """
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


def hud_window_flags() -> Qt.WindowType:
    """底部提示面板的窗口标志：不抢焦点、不进任务栏，但按钮可以点（不设鼠标穿透）。"""
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


def _font(style: str) -> QFont:
    """按字阶令牌构造字体（自绘文字不走样式表，所以在这里取令牌）。"""
    ts = TYPE[style]
    font = base_font()
    font.setPixelSize(ts.size)
    font.setWeight(QFont.Weight(ts.weight))
    return font


# --------------------------------------------------------------------------- 数据（纯函数）


@dataclass(frozen=True)
class GhostBox:
    """一个窗口在预览里的“幽灵框”：从 ``current`` 滑到 ``target``。

    Attributes:
        hwnd: 窗口句柄。
        app_name: 应用名（进程名去掉 ``.exe``）。
        qualifier: 应用限定词（例如 ``msedge.exe:docs`` 里的 ``docs``），没有则为空。
        role: 本次排布里的角色。
        unmeasured: 包络来自 ``EnvelopeSource.ESTIMATED``（还没被能力 A 测过）。
        stacked: 是否被归入叠放格与其他窗口共享矩形。
        unplaced: 是否因空间不足留在原位。
        current: 排布前的可见边框矩形（物理像素）。
        target: 求解器给出的目标矩形（物理像素）。
    """

    hwnd: int
    app_name: str
    qualifier: str
    role: WindowRole
    unmeasured: bool
    stacked: bool
    unplaced: bool
    current: Rect
    target: Rect

    @property
    def subtitle(self) -> str:
        """第二行小字：角色 · 限定词 · 未移动。"""
        parts = [ROLE_LABELS.get(self.role, self.role.value)]
        if self.qualifier:
            parts.append(self.qualifier)
        if self.unplaced:
            parts.append(UNPLACED_LABEL)
        return " · ".join(parts)


def app_display_name(window: ArrangeWindowInput | None, placement: WindowPlacement) -> str:
    """幽灵框上显示的应用名：进程名去掉 ``.exe``；拿不到窗口输入时退回 ``app_id``。"""
    if window is None:
        return placement.app_id or f"窗口 {placement.hwnd}"
    stem = window.window.process_name
    if stem.lower().endswith(".exe"):
        stem = stem[:-4]
    return stem or placement.app_id or f"窗口 {placement.hwnd}"


def app_qualifier(window: ArrangeWindowInput | None, placement: WindowPlacement) -> str:
    """``app_id`` 里冒号后的限定词（站点、终端配置等）；没有则为空串。"""
    app_id = placement.app_id
    if ":" not in app_id:
        return ""
    qualifier = app_id.split(":", 1)[1].strip()
    stem = app_display_name(window, placement).lower()
    return "" if qualifier.lower() == stem else qualifier


def build_boxes(
    candidate: LayoutCandidate,
    windows: Mapping[int, ArrangeWindowInput],
) -> tuple[GhostBox, ...]:
    """把一个候选方案的 ``WindowPlacement`` 列表变成幽灵框列表（只读求解结果）。"""
    boxes: list[GhostBox] = []
    for placement in candidate.placements:
        window = windows.get(placement.hwnd)
        unmeasured = window is not None and window.envelope.source is EnvelopeSource.ESTIMATED
        current = window.current_rect if window is not None else placement.rect
        boxes.append(
            GhostBox(
                hwnd=placement.hwnd,
                app_name=app_display_name(window, placement),
                qualifier=app_qualifier(window, placement),
                role=placement.role,
                unmeasured=unmeasured,
                stacked=placement.stacked,
                unplaced=placement.unplaced,
                current=current,
                target=placement.rect,
            )
        )
    return tuple(boxes)


def default_selection(boxes: Sequence[GhostBox]) -> int | None:
    """默认选中主角窗口；没有主角就选第一个。"""
    for box in boxes:
        if box.role is WindowRole.PRIMARY:
            return box.hwnd
    return boxes[0].hwnd if boxes else None


def _center(rect: Rect) -> tuple[float, float]:
    return (rect.x + rect.width / 2, rect.y + rect.height / 2)


def neighbor_index(rects: Sequence[Rect], current: int, direction: str) -> int:
    """方向键移动选中项：返回最合适的邻居下标；没有邻居时返回 ``current``。

    规则：只看“中心点在当前窗口中心的该方向一侧”的窗口，取
    ``沿方向距离 + 2 × 垂直方向偏离`` 最小的一个——正前方的窗口优先，偏离越远越不优先。
    纯函数，便于单测。
    """
    if not rects or not 0 <= current < len(rects):
        return current
    dx, dy = _DIRECTIONS.get(direction, (0, 0))
    if dx == 0 and dy == 0:
        return current
    cx, cy = _center(rects[current])
    best = current
    best_score = float("inf")
    for index, rect in enumerate(rects):
        if index == current:
            continue
        ox, oy = _center(rect)
        along = (ox - cx) * dx + (oy - cy) * dy
        if along <= 0:
            continue
        cross = abs((ox - cx) * dy) + abs((oy - cx) * dx)
        score = along + 2 * cross
        if score < best_score:
            best, best_score = index, score
    return best


def key_action(key: int, modifiers: Qt.KeyboardModifier) -> str | None:
    """把 Qt 按键 + 修饰键映射成动作名；不认识的键返回 ``None``。"""
    shift = bool(modifiers & Qt.KeyboardModifier.ShiftModifier)
    if key == Qt.Key.Key_Tab:
        return "prev" if shift else "next"
    if key in (Qt.Key.Key_Return, Qt.Key.Key_Enter):
        return "accept"
    if key == Qt.Key.Key_Escape:
        return "cancel"
    direction = _ARROW_KEYS.get(key)
    if direction is not None:
        return f"nudge_{direction}" if shift else direction
    if key == Qt.Key.Key_P:
        return "primary"
    if key == Qt.Key.Key_X:
        return "exclude"
    if key == Qt.Key.Key_L:
        return "lock"
    if key == Qt.Key.Key_Question or (key == Qt.Key.Key_Slash and shift):
        return "why"
    return None
