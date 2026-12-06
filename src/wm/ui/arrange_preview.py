"""能力 B 排布预览：按 ``Ctrl+Alt+L`` 后在屏幕上用半透明浮层展示求解器给出的候选排布。

数据来源只有一处：``wm.arrange`` 的求解结果（``ArrangePlan`` / ``LayoutCandidate`` /
``WindowPlacement``）。本模块**只读**这些结果，不重算几何、不改求解逻辑；窗口的应用名和
“未测量”标记来自求解时的窗口输入（``ArrangeWindowInput``）。

界面约束（和探测浮层、结果卡片一致，否则会干扰用户正在用的窗口）：

1. **不抢焦点**：``WindowDoesNotAcceptFocus``（Win32 ``WS_EX_NOACTIVATE``）+
   ``WA_ShowWithoutActivating`` + 控件全部 ``NoFocus``。目标窗口保持前台。
2. **不进任务栏**：``Qt.Tool``。
3. **幽灵框鼠标穿透**：``WindowTransparentForInput``，点击直接落到下面的窗口上。

按键怎么在不抢焦点的前提下收到：浮层没有键盘焦点，所以预览期间用 Win32 ``RegisterHotKey``
临时注册单键热键（和探测 / 微调期间注册 Esc、方向键是同一套做法），收到 ``WM_HOTKEY`` 后
走 ``handle_key``；预览一结束立刻注销。注册 / 注销通过 ``KeyGrabber`` 协议注入，默认实现是
``wm.hotkey.HotkeyManager``，测试里换成假实现，避免单元测试真的抢走全局按键。

键位：``Tab`` / ``Shift+Tab`` 切候选，``Enter`` 应用，``Esc`` 取消，方向键选窗口，
``P`` 设为主角，``X`` 排除，``L`` 锁定，``?`` 展开“为什么这样排”。

视觉全部来自 ``wm.ui.tokens`` 与当前 ``Theme``：幽灵框用 ``accent.selection`` 填充、
``accent.fill`` 描边，选中项加 ``SIZE["focus_stroke"]`` 粗的 ``accent.text`` 焦点环；
底部提示面板是 Mica 浮层（``FluentWindow``），圆角、间距、字号都取令牌，没有颜色字面量。
"""

from __future__ import annotations

import logging
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, replace
from typing import Protocol

from PySide6.QtCore import QEasingCurve, QPointF, QRect, QRectF, Qt, Signal
from PySide6.QtGui import (
    QColor,
    QFont,
    QFontMetrics,
    QHideEvent,
    QKeyEvent,
    QPainter,
    QPaintEvent,
    QPen,
)
from PySide6.QtWidgets import QGridLayout, QHBoxLayout, QSizePolicy, QVBoxLayout, QWidget

from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWindowInput,
    EnvelopeSource,
    LayoutCandidate,
    Rect,
    WindowPlacement,
    WindowRole,
)
from wm.ui import motion
from wm.ui.geometry import ScreenGeom, physical_to_logical_rect, qt_screens
from wm.ui.theme import Theme, with_alpha
from wm.ui.theme_manager import base_font, theme_manager
from wm.ui.tokens import RADIUS, SIZE, SPACE, TYPE
from wm.ui.widgets import Badge, Button, FluentWindow, KeyCaps, ThemeAware, text_label

logger = logging.getLogger(__name__)

# --------------------------------------------------------------------------- 令牌派生量

# 桌面压暗约 40%（任务 38）。取“阴影基色”的色相（黑）并替换透明度，不新增颜色令牌。
DIM_ALPHA = 0x66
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
    """幽灵框浮层的窗口标志（单独成函数，方便测试断言）。"""
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowTransparentForInput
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
    if key == Qt.Key.Key_Left:
        return "left"
    if key == Qt.Key.Key_Right:
        return "right"
    if key == Qt.Key.Key_Up:
        return "up"
    if key == Qt.Key.Key_Down:
        return "down"
    if key == Qt.Key.Key_P:
        return "primary"
    if key == Qt.Key.Key_X:
        return "exclude"
    if key == Qt.Key.Key_L:
        return "lock"
    if key == Qt.Key.Key_Question or (key == Qt.Key.Key_Slash and shift):
        return "why"
    return None


# --------------------------------------------------------------------------- 绘制


class _PreviewArt:
    """幽灵框的全部绘制（真实浮层和图库预览共用一份代码，保证截图就是真实效果）。"""

    def __init__(self) -> None:
        self.f_name = _font("body_strong")
        self.f_caption = _font("caption")

    def paint(
        self,
        painter: QPainter,
        boxes: Sequence[tuple[GhostBox, QRectF]],
        selected_hwnd: int | None,
        theme: Theme,
    ) -> None:
        """画全部幽灵框。``boxes`` 是 (数据, 画布矩形) 列表，矩形已换算成画布坐标。"""
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setRenderHint(QPainter.RenderHint.TextAntialiasing, True)
        # 叠放格：多个窗口共享同一矩形时逐层内缩，否则后画的会完全盖住先画的
        seen: dict[tuple[float, float, float, float], int] = {}
        for box, rect in boxes:
            key = (rect.x(), rect.y(), rect.width(), rect.height())
            layer = seen.get(key, 0)
            seen[key] = layer + 1
            inset = layer * STACK_INSET
            self._paint_box(
                painter,
                rect.adjusted(inset, inset, -inset, -inset),
                box,
                box.hwnd == selected_hwnd,
                theme,
            )

    def _paint_box(
        self,
        painter: QPainter,
        rect: QRectF,
        box: GhostBox,
        selected: bool,
        theme: Theme,
    ) -> None:
        p = theme.p
        radius = float(GHOST_RADIUS)
        if box.unplaced:
            fill, stroke = p.info_bg, p.text_tertiary
        else:
            fill, stroke = theme.accent.selection, theme.accent.fill
        painter.save()
        painter.setPen(QPen(QColor(stroke), GHOST_STROKE))
        painter.setBrush(QColor(fill))
        painter.drawRoundedRect(rect.adjusted(0.5, 0.5, -0.5, -0.5), radius, radius)
        if selected:
            half = FOCUS_RING / 2
            painter.setPen(QPen(QColor(theme.accent.text), FOCUS_RING))
            painter.setBrush(Qt.BrushStyle.NoBrush)
            painter.drawRoundedRect(
                rect.adjusted(-half, -half, half, half), radius + half, radius + half
            )
        reserve = self._unmeasured_width() + SPACE["xs"] if box.unmeasured else 0.0
        self._paint_label(painter, rect, box, theme, reserve)
        if box.unmeasured:
            self._paint_unmeasured(painter, rect, theme)
        painter.restore()

    # -- 标签 --------------------------------------------------------------

    def _unmeasured_width(self) -> float:
        metrics = QFontMetrics(self.f_caption)
        return metrics.horizontalAdvance(UNMEASURED_LABEL) + 2 * SPACE["sm"]

    def _paint_label(
        self,
        painter: QPainter,
        rect: QRectF,
        box: GhostBox,
        theme: Theme,
        reserve_right: float,
    ) -> None:
        """左上角的不透明标签：应用名（半粗）+ 角色小字。

        为什么标签要自己的底色：幽灵框是半透明强调色压在任意壁纸上，文字直接画上去对比度
        没法保证；用 ``flyout`` 底色垫一层，任何壁纸上都读得清。
        """
        p = theme.p
        inner = rect.adjusted(LABEL_INSET, LABEL_INSET, -LABEL_INSET, -LABEL_INSET)
        avail_w = inner.width() - reserve_right
        if avail_w < SPACE["xxl"] or inner.height() < TYPE["caption"].line:
            return  # 幽灵框太小：只画框，不塞文字（宁可不画，也不要画一坨截断的字）
        pad_x, pad_y = SPACE["sm"], SPACE["xs"]
        text_w = max(1, int(avail_w - 2 * pad_x))
        name_metrics = QFontMetrics(self.f_name)
        # 用 QRect 版 boundingRect：返回按 text_w 折行后的实际宽高
        name_box = name_metrics.boundingRect(
            QRect(0, 0, text_w, 0), Qt.TextFlag.TextWordWrap, box.app_name
        )
        name_h = name_box.height()
        sub_h = TYPE["caption"].line
        chip_h = name_h + sub_h + 2 * pad_y
        if chip_h > inner.height():
            # 高度只够一行：应用名退化成单行省略号，角色小字不画
            sub_h = 0
            name_h = name_metrics.height()
            chip_h = min(inner.height(), name_h + 2 * pad_y)
        name_w = min(text_w, name_box.width())
        sub_w = QFontMetrics(self.f_caption).horizontalAdvance(box.subtitle)
        chip_w = min(avail_w, max(name_w, sub_w) + 2 * pad_x)
        chip = QRectF(inner.left(), inner.top(), chip_w, chip_h)

        painter.save()
        painter.setPen(QPen(QColor(p.flyout_stroke), SIZE["stroke"]))
        painter.setBrush(QColor(p.flyout))
        painter.drawRoundedRect(
            chip.adjusted(0.5, 0.5, -0.5, -0.5), float(GHOST_RADIUS), float(GHOST_RADIUS)
        )
        painter.setClipRect(chip.adjusted(1, 1, -1, -1))
        painter.setPen(QColor(p.text))
        painter.setFont(self.f_name)
        name_rect = QRectF(chip.left() + pad_x, chip.top() + pad_y, chip_w - 2 * pad_x, name_h)
        if sub_h:
            painter.drawText(
                name_rect,
                Qt.TextFlag.TextWordWrap | Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignTop,
                box.app_name,
            )
        else:
            painter.drawText(
                name_rect,
                Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter,
                name_metrics.elidedText(
                    box.app_name, Qt.TextElideMode.ElideRight, int(name_rect.width())
                ),
            )
        if sub_h:
            painter.setFont(self.f_caption)
            painter.setPen(QColor(p.text_secondary))
            painter.drawText(
                QRectF(chip.left() + pad_x, name_rect.bottom(), chip_w - 2 * pad_x, sub_h),
                Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter,
                box.subtitle,
            )
        painter.restore()

    def _paint_unmeasured(self, painter: QPainter, rect: QRectF, theme: Theme) -> None:
        """右上角“未测量”胶囊：包络还是估计值，提醒这个窗口的尺寸没有实测依据。"""
        p = theme.p
        height = float(TYPE["caption"].line)
        width = self._unmeasured_width()
        pill = QRectF(rect.right() - LABEL_INSET - width, rect.top() + LABEL_INSET, width, height)
        painter.save()
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(p.caution_bg))
        painter.drawRoundedRect(pill, height / 2, height / 2)
        painter.setFont(self.f_caption)
        painter.setPen(QColor(p.caution))
        painter.drawText(pill, Qt.AlignmentFlag.AlignCenter, UNMEASURED_LABEL)
        painter.restore()


# --------------------------------------------------------------------------- 底部提示面板


class _HudPanel(FluentWindow):
    """底部提示面板：候选序号、选中窗口、键位说明、“为什么这样排”与应用 / 取消按钮。

    继承 ``FluentWindow`` 是为了拿到 Mica：Win11 上是系统材质，Win10 / 截图环境退回纯色
    ``window``。面板同样不抢焦点（``WindowDoesNotAcceptFocus``），按钮可点但不接受焦点。
    """

    apply_requested = Signal()
    cancel_requested = Signal()

    def __init__(self) -> None:
        super().__init__(None, backdrop=True)
        self.setWindowFlags(hud_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 排布预览")
        self._max_width = HUD_CONTENT_WIDTH + 2 * SPACE["lg"]
        self._content = HUD_CONTENT_WIDTH
        self._selected_full = ""

        self._title_label = text_label(TITLE, "section")
        self._candidate_badge = Badge(CANDIDATE_BADGE.format(index=1, count=1), "accent")
        self._relax_badge = Badge("", "caution")
        self._relax_badge.setVisible(False)
        self._selected_label = text_label("", "caption")
        self._cancel_btn = self._make_button(CANCEL_LABEL, "standard", self.cancel_requested.emit)
        self._apply_btn = self._make_button(APPLY_LABEL, "primary", self.apply_requested.emit)

        head = QHBoxLayout()
        head.setContentsMargins(0, 0, 0, 0)
        head.setSpacing(SPACE["sm"])
        head.addWidget(self._title_label)
        head.addWidget(self._candidate_badge)
        head.addWidget(self._relax_badge)
        head.addStretch(1)
        head.addWidget(self._selected_label)
        head.addWidget(self._cancel_btn)
        head.addWidget(self._apply_btn)

        self._why = self._build_why()
        self._why.setVisible(False)
        self._hints = self._build_hints()

        root = QVBoxLayout(self)
        root.setContentsMargins(SPACE["lg"], SPACE["md"], SPACE["lg"], SPACE["md"])
        root.setSpacing(SPACE["md"])
        root.addLayout(head)
        root.addWidget(self._why)
        root.addWidget(self._hints)
        self._relayout()

    # -- 构造辅助 ----------------------------------------------------------

    @staticmethod
    def _make_button(text: str, variant: str, slot: Callable[[], None]) -> Button:
        btn = Button(text, variant, on_click=slot)
        # 不接受焦点：点击按钮不会把键盘焦点从用户正在用的窗口拉过来，也不会出现焦点框
        btn.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        btn.setCursor(Qt.CursorShape.PointingHandCursor)
        return btn

    def _build_hints(self) -> QWidget:
        """键位说明：每项是“键帽 + 短说明”，各项按列左对齐。

        键帽和说明放在同一个水平布局里（间距 ``xs + xxs``），键帽之间用 ``KeyCaps`` 自带的
        ``xs`` 间距——上一版键帽互相重叠，就是因为把键帽塞进固定宽度的格子里、被布局压到
        最小尺寸；这里按内容定宽，并且面板宽度会跟着这一行的自然宽度走（见 ``_relayout``），
        窄屏时重排成更少的列，绝不挤压键帽。
        """
        host = QWidget()
        grid = QGridLayout(host)
        grid.setContentsMargins(0, 0, 0, 0)
        grid.setHorizontalSpacing(SPACE["md"])
        grid.setVerticalSpacing(SPACE["sm"])
        self._hint_items: list[QWidget] = []
        for row, items in enumerate(KEY_HINTS):
            for col, (combo, label, tip) in enumerate(items):
                item = QWidget()
                item.setToolTip(tip)
                line = QHBoxLayout(item)
                line.setContentsMargins(0, 0, 0, 0)
                line.setSpacing(SPACE["xs"] + SPACE["xxs"])
                caps = KeyCaps(combo)
                caps.setSizePolicy(QSizePolicy.Policy.Fixed, QSizePolicy.Policy.Fixed)
                line.addWidget(caps)
                line.addWidget(text_label(label, "caption"))
                grid.addWidget(item, row, col, Qt.AlignmentFlag.AlignLeft)
                self._hint_items.append(item)
        self._hint_columns = HINT_COLUMNS
        grid.setColumnStretch(HINT_COLUMNS, 1)
        return host

    def _reflow_hints(self, columns: int) -> None:
        """把键位说明重排成 ``columns`` 列（只移动控件，不重建）。"""
        if columns == self._hint_columns:
            return
        grid = self._hints.layout()
        assert isinstance(grid, QGridLayout)
        for item in self._hint_items:
            grid.removeWidget(item)
        for col in range(grid.columnCount()):
            grid.setColumnStretch(col, 0)
        for index, item in enumerate(self._hint_items):
            grid.addWidget(item, index // columns, index % columns, Qt.AlignmentFlag.AlignLeft)
        grid.setColumnStretch(columns, 1)
        self._hint_columns = columns

    def _build_why(self) -> QWidget:
        """“为什么这样排”：求解器的一句解释 + 各代价分项（按数值从大到小）。"""
        host = QWidget()
        grid = QGridLayout(host)
        grid.setContentsMargins(0, 0, 0, 0)
        grid.setHorizontalSpacing(SPACE["md"])
        grid.setVerticalSpacing(SPACE["xs"])
        self._why_text = text_label("", "caption", wrap=True)
        grid.addWidget(self._why_text, 0, 0, 1, WHY_COLUMNS)
        self._cost_grid = QGridLayout()
        self._cost_grid.setContentsMargins(0, 0, 0, 0)
        self._cost_grid.setHorizontalSpacing(SPACE["md"])
        self._cost_grid.setVerticalSpacing(SPACE["xxs"])
        grid.addLayout(self._cost_grid, 1, 0, 1, WHY_COLUMNS)
        self._cost_labels: dict[str, tuple[QWidget, QWidget]] = {
            key: (text_label(name, "caption"), text_label("", "mono"))
            for key, name in COST_LABELS.items()
        }
        self._total_labels = (text_label(TOTAL_COST_LABEL, "section"), text_label("", "mono"))
        return host

    # -- 只读状态（测试用） ------------------------------------------------

    @property
    def why_visible(self) -> bool:
        return not self._why.isHidden()

    @property
    def why_text(self) -> str:
        return self._why_text.text()

    @property
    def candidate_text(self) -> str:
        return self._candidate_badge.text()

    @property
    def selected_text(self) -> str:
        return self._selected_label.text()

    def hint_items(self) -> list[QWidget]:
        """键位说明里的每一项（测试用：检查键帽与文字不重叠）。"""
        return list(self._hint_items)

    # -- 内容 --------------------------------------------------------------

    def set_max_width(self, width: int) -> None:
        """面板允许的最大宽度（工作区宽度减去两侧留白，且不超过页面内容列上限）。"""
        self._max_width = max(1, min(width, HUD_MAX_WIDTH))
        self._relayout()

    def set_content(
        self,
        *,
        index: int,
        count: int,
        candidate: LayoutCandidate | None,
        selected: GhostBox | None,
    ) -> None:
        self._candidate_badge.setText(CANDIDATE_BADGE.format(index=index + 1, count=count))
        relax = candidate.relaxation_level if candidate is not None else 0
        self._relax_badge.setVisible(relax > 0)
        if relax > 0:
            self._relax_badge.setText(f"{RELAX_LABEL} {relax} 级")
        self._selected_full = SELECTED_LABEL.format(name=selected.app_name) if selected else ""
        if candidate is not None:
            self._why_text.setText(candidate.explanation)
            self._fill_costs(candidate)
        self._relayout()

    def set_why_visible(self, visible: bool) -> None:
        self._why.setVisible(visible)
        self._relayout()

    def _fill_costs(self, candidate: LayoutCandidate) -> None:
        """按数值从大到小重排代价分项（只移动控件，不重建）。"""
        grid = self._cost_grid
        items = sorted(candidate.cost_breakdown.items(), key=lambda kv: (-kv[1], kv[0]))
        for name_label, value_label in self._cost_labels.values():
            for widget in (name_label, value_label):
                grid.removeWidget(widget)
                widget.setVisible(False)
        for index, (key, value) in enumerate(items):
            name_label, value_label = self._cost_labels.get(
                key, (text_label(key, "caption"), text_label("", "mono"))
            )
            self._cost_labels[key] = (name_label, value_label)
            value_label.setText(f"{value:.2f}")
            row, col = index // 2, (index % 2) * 2
            grid.addWidget(name_label, row, col, Qt.AlignmentFlag.AlignLeft)
            grid.addWidget(value_label, row, col + 1, Qt.AlignmentFlag.AlignRight)
            name_label.setVisible(True)
            value_label.setVisible(True)
        total_name, total_value = self._total_labels
        for widget in (total_name, total_value):
            grid.removeWidget(widget)
        total_value.setText(f"{candidate.total_cost:.2f}")
        row = (len(items) + 1) // 2
        grid.addWidget(total_name, row, 0, Qt.AlignmentFlag.AlignLeft)
        grid.addWidget(total_value, row, 1, Qt.AlignmentFlag.AlignRight)

    def _relayout(self) -> None:
        """按可用宽度定面板宽度：键位说明放不下就重排成更少的列，文字在这个宽度里换行。

        面板宽度跟着键位说明的自然宽度走（不小于 ``HUD_CONTENT_WIDTH``、不超过可用宽度），
        所以键帽永远不会被布局压到最小尺寸——上一版键帽互相重叠就是这么来的。
        """
        avail = max(1, self._max_width - 2 * SPACE["lg"])
        for columns in (HINT_COLUMNS, 3, 2):
            self._reflow_hints(columns)
            if self._hints.sizeHint().width() <= avail:
                break
        natural = self._hints.sizeHint().width()
        content = min(avail, max(HUD_CONTENT_WIDTH, natural))
        self._content = content
        self._why_text.setFixedWidth(content)
        self.setFixedWidth(content + 2 * SPACE["lg"])
        self._apply_selected()
        self.adjustSize()

    def _apply_selected(self) -> None:
        """“选中：xxx”。应用名极长时省略并把全文放进 tooltip，绝不把标题行撑破。"""
        fixed = (
            self._title_label.sizeHint().width()
            + self._candidate_badge.sizeHint().width()
            + self._cancel_btn.sizeHint().width()
            + self._apply_btn.sizeHint().width()
            + 5 * SPACE["sm"]
        )
        if not self._relax_badge.isHidden():
            fixed += self._relax_badge.sizeHint().width() + SPACE["sm"]
        cap = max(SPACE["xxl"], self._content - fixed)
        metrics = QFontMetrics(self._selected_label.font())
        shown = metrics.elidedText(self._selected_full, Qt.TextElideMode.ElideRight, cap)
        self._selected_label.setText(shown)
        self._selected_label.setToolTip(self._selected_full if shown != self._selected_full else "")

    def place(self, area: Rect) -> None:
        """把面板放到工作区（逻辑坐标）底部居中，离下边 ``SPACE["lg"]``。"""
        self.set_max_width(area.width - 2 * SPACE["lg"])
        self._relayout()
        x = area.x + (area.width - self.width()) // 2
        y = area.y + area.height - self.height() - SPACE["lg"]
        self.move(max(area.x, x), max(area.y, y))

    # -- 绘制 --------------------------------------------------------------

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        """圆角底：Mica 生效时擦成透明让系统材质透出来，否则画纯色 ``window``。

        和 ``FluentWindow`` 的区别只有圆角：面板是无边框浮层，方角会和 Win11 的圆角窗口
        打架；Win11 上圆角由 DWM 负责（``effects.enable_backdrop`` 里设了圆角偏好）。
        """
        del event
        p = self._theme.p
        radius = float(RADIUS["window"])
        body = QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5)
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        if self.backdrop_active:
            painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_Source)
            painter.fillRect(self.rect(), Qt.GlobalColor.transparent)
            painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_SourceOver)
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(QColor(p.layer))
            painter.drawRoundedRect(body, radius, radius)
        else:
            painter.setPen(QPen(QColor(p.flyout_stroke), SIZE["stroke"]))
            painter.setBrush(QColor(p.window))
            painter.drawRoundedRect(body, radius, radius)
        painter.end()


# --------------------------------------------------------------------------- 浮层


class ArrangePreviewOverlay(QWidget, ThemeAware):
    """排布预览浮层：桌面压暗 + 幽灵框 + 底部提示面板。

    Signals:
        accepted (int): 用户按 Enter / 点“应用”，参数是候选序号。
        cancelled (): 用户按 Esc / 点“取消”。
        candidate_changed (int): Tab / Shift+Tab 切换候选后发出，参数是新序号。
        role_change_requested (int, WindowRole): 请求把选中窗口改成指定角色。
        lock_requested (int): 请求锁定选中窗口。
        exclude_requested (int): 请求排除选中窗口。

    角色 / 锁定 / 排除只是**请求**：由调用方重新求解后再 ``show_plan`` 一次。
    """

    accepted = Signal(int)
    cancelled = Signal()
    candidate_changed = Signal(int)
    role_change_requested = Signal(int, WindowRole)
    lock_requested = Signal(int)
    exclude_requested = Signal(int)

    def __init__(self, hotkeys: KeyGrabber | None = None) -> None:
        super().__init__(None, preview_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 排布预览")
        self._hotkeys = hotkeys
        self._grabber: KeyGrabber | None = None
        self._registered: list[str] = []
        self._plan: ArrangePlan | None = None
        self._windows: dict[int, ArrangeWindowInput] = {}
        self._screens: list[ScreenGeom] = []
        self._area: Rect = Rect(0, 0, 0, 0)  # 工作区（逻辑坐标）
        self._index = 0
        self._boxes: tuple[GhostBox, ...] = ()
        self._selected: int | None = None
        self._shown: dict[int, QRectF] = {}  # 当前画在屏幕上的矩形（动画中间态）
        self._trails: dict[int, list[QPointF]] = {}  # 蜂群：每个窗口一个带拖尾的点
        self._from: dict[int, QRectF] = {}
        self._to: dict[int, QRectF] = {}
        self._art = _PreviewArt()
        self._theme = theme_manager().theme
        self._slide = motion.make_animation(self, 0.0, 1.0, speed=SLIDE_SPEED, curve=SLIDE_CURVE)
        self._slide.valueChanged.connect(self._on_slide)
        self._slide.finished.connect(self._clear_trails)
        self._delays_ms: dict[int, float] = {}
        self._slide_ms = float(motion.duration(SLIDE_SPEED))
        self._hud: _HudPanel | None = None
        self._watch_theme()

    # -- 只读状态（测试与日志用） ------------------------------------------

    @property
    def candidate_index(self) -> int:
        return self._index

    @property
    def candidate_count(self) -> int:
        return len(self._plan.candidates) if self._plan is not None else 0

    @property
    def boxes(self) -> tuple[GhostBox, ...]:
        """当前候选的幽灵框（只读）。"""
        return self._boxes

    @property
    def selected_hwnd(self) -> int | None:
        return self._selected

    @property
    def hud(self) -> _HudPanel | None:
        """已创建的提示面板（未创建时为 ``None``）。"""
        return self._hud

    @property
    def registered_hotkeys(self) -> tuple[str, ...]:
        """预览期间已注册的临时热键名。"""
        return tuple(self._registered)

    def current_candidate(self) -> LayoutCandidate | None:
        if self._plan is None or not self._plan.candidates:
            return None
        return self._plan.candidates[self._index]

    def selected_box(self) -> GhostBox | None:
        for box in self._boxes:
            if box.hwnd == self._selected:
                return box
        return None

    def shown_rect(self, hwnd: int) -> QRectF | None:
        """窗口当前画在浮层上的矩形（窗口局部逻辑坐标；动画结束后等于目标矩形）。"""
        return self._shown.get(hwnd)

    # -- 显示 / 隐藏 -------------------------------------------------------

    def show_plan(
        self,
        plan: ArrangePlan,
        windows: Sequence[ArrangeWindowInput],
        work_area: Rect,
        *,
        screens: Sequence[ScreenGeom] | None = None,
    ) -> None:
        """显示一组候选排布。

        Args:
            plan: 求解器输出（``wm.arrange`` 的结果），只读。
            windows: 求解时的窗口输入，用来取应用名和“未测量”标记。
            work_area: 目标显示器工作区（物理像素）；浮层只盖住工作区，不盖任务栏。
            screens: 屏幕几何（逻辑坐标 + 缩放比例）；缺省读当前 Qt 屏幕，测试里可注入。
        """
        if not plan.candidates:
            logger.info("排布预览：没有候选方案，关闭浮层")
            self.hide_preview()
            return
        self._plan = plan
        self._windows = {window.hwnd: window for window in windows}
        self._screens = list(screens) if screens is not None else qt_screens()
        self._area = physical_to_logical_rect(work_area, self._screens)
        self._index = 0
        self._boxes = build_boxes(plan.candidates[0], self._windows)
        self._selected = default_selection(self._boxes)
        self._shown = {box.hwnd: self._map(box.current) for box in self._boxes}
        self.setGeometry(self._area.x, self._area.y, self._area.width, self._area.height)
        self._grab_keys()
        self._sync_hud()
        if not self.isVisible():
            self.show()
        self._start_slide()
        self.update()

    def hide_preview(self) -> None:
        """关闭预览：注销临时热键、停动画、隐藏浮层和提示面板（不留残留）。"""
        self._release_keys()
        self._slide.stop()
        self._plan = None
        self._boxes = ()
        self._shown = {}
        self._from = {}
        self._to = {}
        if self._hud is not None:
            self._hud.hide()
        if self.isVisible():
            self.hide()

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802 - Qt 命名
        """被外部隐藏（例如退出程序）时也要把全局按键还回去。"""
        self._release_keys()
        self._slide.stop()
        super().hideEvent(event)

    # -- 按键 --------------------------------------------------------------

    def handle_key(
        self, key: int, modifiers: Qt.KeyboardModifier = Qt.KeyboardModifier.NoModifier
    ) -> bool:
        """处理一个按键；返回是否认识这个键（热键回调和 ``keyPressEvent`` 都走这里）。"""
        if self._plan is None:
            return False
        action = key_action(key, modifiers)
        if action is None:
            return False
        self._run_action(action)
        return True

    def keyPressEvent(self, event: QKeyEvent) -> None:  # noqa: N802 - Qt 命名
        """兜底：浮层拿得到键盘事件时（Win32 热键注册失败、测试环境）也能操作。"""
        if not self.handle_key(event.key(), event.modifiers()):
            super().keyPressEvent(event)

    def _run_action(self, action: str) -> None:
        if action == "next":
            self.set_candidate(self._index + 1)
        elif action == "prev":
            self.set_candidate(self._index - 1)
        elif action == "accept":
            self._accept()
        elif action == "cancel":
            self._cancel()
        elif action in _DIRECTIONS:
            self._move_selection(action)
        elif action == "primary":
            if self._selected is not None:
                self.role_change_requested.emit(self._selected, WindowRole.PRIMARY)
        elif action == "exclude":
            if self._selected is not None:
                self.exclude_requested.emit(self._selected)
        elif action == "lock":
            if self._selected is not None:
                self.lock_requested.emit(self._selected)
        elif action == "why":
            self._toggle_why()

    def set_candidate(self, index: int) -> None:
        """切到第 ``index`` 个候选（越界回绕）；会发出 ``candidate_changed``。"""
        plan = self._plan
        if plan is None or not plan.candidates:
            return
        count = len(plan.candidates)
        index %= count
        if index == self._index and self._boxes:
            return
        self._index = index
        self._boxes = build_boxes(plan.candidates[index], self._windows)
        if self._selected not in {box.hwnd for box in self._boxes}:
            self._selected = default_selection(self._boxes)
        self._sync_hud()
        self._start_slide()
        self.candidate_changed.emit(index)

    def _move_selection(self, direction: str) -> None:
        if not self._boxes:
            return
        rects = [box.target for box in self._boxes]
        current = next((i for i, box in enumerate(self._boxes) if box.hwnd == self._selected), 0)
        index = neighbor_index(rects, current, direction)
        self._selected = self._boxes[index].hwnd
        self._sync_hud()
        self.update()

    def _toggle_why(self) -> None:
        hud = self._ensure_hud()
        hud.set_why_visible(not hud.why_visible)
        hud.place(self._area)

    def _accept(self) -> None:
        index = self._index
        self.hide_preview()  # 先收掉浮层，再通知调用方去应用
        self.accepted.emit(index)

    def _cancel(self) -> None:
        self.hide_preview()
        self.cancelled.emit()

    # -- 临时热键 ----------------------------------------------------------

    def _ensure_grabber(self) -> KeyGrabber | None:
        if self._grabber is None:
            if self._hotkeys is not None:
                self._grabber = self._hotkeys
            else:
                try:
                    from wm.hotkey import HotkeyManager
                except ImportError:  # pragma: no cover - 依赖缺失时退化为只靠 keyPressEvent
                    logger.warning("全局热键模块不可用，预览只能靠键盘焦点操作")
                    return None
                self._grabber = HotkeyManager()
        return self._grabber

    def _grab_keys(self) -> None:
        """预览期间把单键注册成全局热键（用完立刻注销，见 ``_release_keys``）。"""
        self._release_keys()
        grabber = self._ensure_grabber()
        if grabber is None:
            return
        for name, combo, action, repeat in _KEY_BINDINGS:
            ok = grabber.register(
                name,
                combo,
                lambda action=action: self._run_action(action),
                allow_no_modifier=True,
                repeat=repeat,
            )
            if ok:
                self._registered.append(name)
            else:
                logger.warning("预览热键 %s（%s）注册失败，可能被其他程序占用", name, combo)

    def _release_keys(self) -> None:
        if self._grabber is not None:
            for name in self._registered:
                self._grabber.unregister(name)
        self._registered.clear()

    # -- 提示面板 ----------------------------------------------------------

    def _ensure_hud(self) -> _HudPanel:
        if self._hud is None:
            hud = _HudPanel()
            hud.apply_requested.connect(self._accept)
            hud.cancel_requested.connect(self._cancel)
            self._hud = hud
        return self._hud

    def _sync_hud(self) -> None:
        hud = self._ensure_hud()
        hud.set_content(
            index=self._index,
            count=max(1, self.candidate_count),
            candidate=self.current_candidate(),
            selected=self.selected_box(),
        )
        hud.place(self._area)
        if not hud.isVisible():
            hud.show()

    # -- 动画 / 主题 -------------------------------------------------------

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def _map(self, rect: Rect) -> QRectF:
        """物理像素矩形 → 浮层局部逻辑坐标。"""
        logical = physical_to_logical_rect(rect, self._screens)
        return QRectF(
            logical.x - self._area.x,
            logical.y - self._area.y,
            logical.width,
            logical.height,
        )

    def _start_slide(self) -> None:
        """幽灵框从当前画到的位置滑到新候选的目标位置（真实窗口不动）。"""
        self._from = dict(self._shown)
        self._to = {box.hwnd: self._map(box.target) for box in self._boxes}
        if motion.duration(SLIDE_SPEED) == 0:
            # 系统关闭了动画：直接到终点
            self._shown = dict(self._to)
            self.update()
            return
        # FLIP + 错峰：离目标近的窗口先动（每个窗口晚 24 ms，总延迟封顶 120 ms）
        dist = {
            hwnd: abs(t.x() - self._from.get(hwnd, t).x())
            + abs(t.y() - self._from.get(hwnd, t).y())
            for hwnd, t in self._to.items()
        }
        order = sorted(self._to, key=lambda h: (dist[h], h))
        stagger = motion.rich_motion()
        self._delays_ms = {
            hwnd: (motion.stagger_delay(rank, len(order)) * 1000.0 if stagger else 0.0)
            for rank, hwnd in enumerate(order)
        }
        self._slide_ms = float(motion.duration(SLIDE_SPEED))
        total = self._slide_ms + max(self._delays_ms.values(), default=0.0)
        self._trails.clear()
        self._slide.stop()
        self._slide.setStartValue(0.0)
        self._slide.setEndValue(1.0)
        self._slide.setDuration(round(total))
        self._slide.setEasingCurve(QEasingCurve(QEasingCurve.Type.Linear))  # 缓动在每个窗口内部做
        self._slide.start()

    def _clear_trails(self) -> None:
        self._trails.clear()  # 就地清空：不要换成新字典，否则别处持有的引用会失效
        self.update()

    def _on_slide(self, value: object) -> None:
        if not isinstance(value, float):
            return
        elapsed = value * self._slide.duration()
        curve = motion.easing(SLIDE_CURVE)
        for hwnd, target in self._to.items():
            start = self._from.get(hwnd, target)
            local = (elapsed - self._delays_ms.get(hwnd, 0.0)) / max(1.0, self._slide_ms)
            k = curve.valueForProgress(min(1.0, max(0.0, local)))
            self._shown[hwnd] = QRectF(
                start.x() + (target.x() - start.x()) * k,
                start.y() + (target.y() - start.y()) * k,
                start.width() + (target.width() - start.width()) * k,
                start.height() + (target.height() - start.height()) * k,
            )
            if 0.0 < local < 1.0 and motion.rich_motion():
                trail = self._trails.setdefault(hwnd, [])
                trail.append(self._shown[hwnd].center())
                del trail[:-_TRAIL_LEN]
        self.update()

    # -- 绘制 --------------------------------------------------------------

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        if not self._boxes:
            return
        painter = QPainter(self)
        try:
            # 先压暗桌面，再画幽灵框
            painter.fillRect(self.rect(), QColor(with_alpha(self._theme.p.shadow, DIM_ALPHA)))
            boxes = [(box, self._shown.get(box.hwnd, self._map(box.target))) for box in self._boxes]
            self._art.paint(painter, boxes, self._selected, self._theme)
            self._paint_swarm(painter)
        finally:
            painter.end()  # 绘制中途抛异常也必须结束画笔，否则整屏浮层会黑屏卡死

    def _paint_swarm(self, painter: QPainter) -> None:
        """蜂群：每个正在移动的窗口带一个强调色小点和渐隐拖尾，到位后消失。"""
        if not self._trails:
            return
        base = QColor(self._theme.accent.fill)
        painter.save()
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setPen(Qt.PenStyle.NoPen)
        for trail in self._trails.values():
            n = len(trail)
            for i in range(1, n):  # 先画一条渐粗渐亮的连线，拖尾才看得清走向
                age = i / n
                line = QColor(base)
                line.setAlphaF(0.55 * age)
                pen = QPen(line, 1.0 + 3.0 * age)
                pen.setCapStyle(Qt.PenCapStyle.RoundCap)  # 注意 QPen 构造函数没有 cap= 关键字
                painter.setPen(pen)
                painter.drawLine(trail[i - 1], trail[i])
            painter.setPen(Qt.PenStyle.NoPen)
            for i, pt in enumerate(trail):
                age = (i + 1) / n  # 越新越亮越大
                c = QColor(base)
                c.setAlphaF(0.95 * age)
                painter.setBrush(c)
                r = _TRAIL_RADIUS * (0.4 + 0.6 * age)
                painter.drawEllipse(pt, r, r)
        painter.restore()


# --------------------------------------------------------------------------- 图库 / 演示

# 演示用的内置场景（任务 38 建议的“黄金用例”）
DEMO_SCENARIO = "01_golden_tianzi.json"


def demo_plan() -> tuple[ArrangePlan, tuple[ArrangeWindowInput, ...], Rect]:
    """图库 / 演示用：加载内置场景并调用求解器（纯 Python，不依赖 Windows 和真实窗口）。"""
    from wm.arrange.bench import DEFAULT_SCENARIOS_DIR, load_scenario
    from wm.arrange.search import solve

    spec = load_scenario(DEFAULT_SCENARIOS_DIR / DEMO_SCENARIO)
    return solve(spec.request), spec.request.windows, spec.request.work_area


def _mark_unmeasured(
    windows: Sequence[ArrangeWindowInput],
) -> tuple[ArrangeWindowInput, ...]:
    """图库用：把一个窗口的包络标成“未测量”，让截图里能看到角标。

    只改窗口输入里的 ``source``（预览据此画角标），几何仍然全部来自求解结果。
    """
    if not windows:
        return tuple(windows)
    # 选一个不是主角的窗口（通常是最早没被能力 A 测过的那个），角标不会落在提示面板后面
    target = next((w for w in windows if w.role is not WindowRole.PRIMARY), windows[0])
    return tuple(
        replace(w, envelope=replace(w.envelope, source=EnvelopeSource.ESTIMATED))
        if w.hwnd == target.hwnd
        else w
        for w in windows
    )


class _PreviewCanvas(QWidget, ThemeAware):
    """图库画布：模拟桌面上的窗口 → 压暗 → 幽灵框 → 底部提示面板（全部假数据）。"""

    def __init__(
        self,
        size: tuple[int, int],
        *,
        candidate_index: int = 0,
        why: bool = False,
        unmeasured: bool = False,
    ) -> None:
        super().__init__()
        self.setFixedSize(size[0], size[1])
        self._plan, windows, self._work_area = demo_plan()
        if unmeasured:
            windows = _mark_unmeasured(windows)
        self._index = candidate_index % max(1, len(self._plan.candidates))
        by_hwnd = {window.hwnd: window for window in windows}
        self._boxes = build_boxes(self._plan.candidates[self._index], by_hwnd)
        self._selected = default_selection(self._boxes)
        self._theme: Theme | None = None
        self._art = _PreviewArt()
        self._hud = _HudPanel()
        self._hud.setParent(self, Qt.WindowType.Widget)
        self._hud.set_content(
            index=self._index,
            count=len(self._plan.candidates),
            candidate=self._plan.candidates[self._index],
            selected=next((b for b in self._boxes if b.hwnd == self._selected), None),
        )
        self._hud.set_why_visible(why)
        self._place_hud()
        self._watch_theme()

    # -- 物理像素 → 画布坐标 ----------------------------------------------

    def _area_rect(self) -> QRectF:
        """工作区在画布里的矩形：等比缩放后居中（画布模拟整块屏幕）。"""
        scale = min(
            self.width() / max(1, self._work_area.width),
            self.height() / max(1, self._work_area.height),
        )
        width = self._work_area.width * scale
        height = self._work_area.height * scale
        return QRectF((self.width() - width) / 2, (self.height() - height) / 2, width, height)

    def _map(self, rect: Rect) -> QRectF:
        area = self._area_rect()
        scale = area.width() / max(1, self._work_area.width)
        return QRectF(
            area.x() + (rect.x - self._work_area.x) * scale,
            area.y() + (rect.y - self._work_area.y) * scale,
            rect.width * scale,
            rect.height * scale,
        )

    def _place_hud(self) -> None:
        """提示面板按真实逻辑摆位：底部居中、离下边 ``SPACE["lg"]``。

        图库里画布模拟的是整块屏幕（含任务栏那一条），所以贴画布底边；真实运行时贴的是工作区
        底边（见 ``_HudPanel.place``）。这样小画布上面板不会盖住幽灵框左上角的标签。
        """
        self._hud.place(Rect(0, 0, self.width(), self.height()))
        self._hud.show()

    # -- 绘制 --------------------------------------------------------------

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        theme = self._theme
        if theme is None:
            return
        p = theme.p
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.fillRect(self.rect(), QColor(p.window))
        for box in self._boxes:
            self._paint_mock_window(painter, self._map(box.current), theme)
        painter.fillRect(self._area_rect(), QColor(with_alpha(p.shadow, DIM_ALPHA)))
        self._art.paint(
            painter,
            [(box, self._map(box.target)) for box in self._boxes],
            self._selected,
            theme,
        )
        painter.end()

    @staticmethod
    def _paint_mock_window(painter: QPainter, rect: QRectF, theme: Theme) -> None:
        """模拟排布前的真实窗口：卡片底 + 标题栏分隔线（只用主题色）。

        标题栏里不写文字：幽灵框的标签就在左上角，写了会和标签叠在一起，截图里分不清是谁的字。
        """
        p = theme.p
        radius = float(RADIUS["window"])
        painter.save()
        painter.setPen(QPen(QColor(p.card_stroke), SIZE["stroke"]))
        painter.setBrush(QColor(p.control_active))
        painter.drawRoundedRect(rect.adjusted(0.5, 0.5, -0.5, -0.5), radius, radius)
        bar_h = float(SIZE["control_h"])
        painter.fillRect(
            QRectF(rect.left(), rect.top() + bar_h, rect.width(), float(SIZE["stroke"])),
            QColor(p.divider),
        )
        painter.restore()


def preview_canvas(
    size: tuple[int, int],
    *,
    candidate_index: int = 0,
    why: bool = False,
    unmeasured: bool = False,
) -> QWidget:
    """图库用：按给定画布尺寸渲染一张排布预览（不建真实浮层、不注册热键）。

    尺寸档位由 ``scripts/ui_gallery.py`` 决定（截图需求属于图库脚本），这里只提供渲染器。
    ``unmeasured=True`` 会把一个窗口标成“未测量”，让截图里能看到角标。
    """
    return _PreviewCanvas(size, candidate_index=candidate_index, why=why, unmeasured=unmeasured)


__all__ = [
    "CANDIDATE_BADGE",
    "COST_LABELS",
    "DIM_ALPHA",
    "GHOST_RADIUS",
    "KEY_HINTS",
    "ROLE_LABELS",
    "UNMEASURED_LABEL",
    "ArrangePreviewOverlay",
    "GhostBox",
    "KeyGrabber",
    "app_display_name",
    "app_qualifier",
    "build_boxes",
    "default_selection",
    "demo_plan",
    "hud_window_flags",
    "key_action",
    "neighbor_index",
    "preview_canvas",
    "preview_window_flags",
]


# ---------------------------------------------------------------------------
# 接入点：供 ``wm.arrange.runner`` 的 ``preview_handler`` 使用
# ---------------------------------------------------------------------------

_ACTIVE_OVERLAY: ArrangePreviewOverlay | None = None


def show_arrange_preview(
    plan: ArrangePlan,
    request: ArrangeRequest,
    on_confirm: Callable[[LayoutCandidate], None],
    on_cancel: Callable[[], None],
    *,
    hotkeys: KeyGrabber | None = None,
) -> ArrangePreviewOverlay:
    """显示排布预览浮层；用户按 Enter 时用选中的候选回调 ``on_confirm``，Esc 回调 ``on_cancel``。

    同一时间只保留一个浮层：再次调用会先关闭上一个（视为取消，不回调）。
    ``hotkeys`` 传应用共用的 ``HotkeyManager``，预览期间 Tab/Enter/Esc 才能在不抢焦点时生效。
    """
    global _ACTIVE_OVERLAY
    if _ACTIVE_OVERLAY is not None:
        _ACTIVE_OVERLAY.hide_preview()
        _ACTIVE_OVERLAY.deleteLater()
    overlay = ArrangePreviewOverlay(hotkeys=hotkeys)
    candidates = plan.candidates

    def _accepted(index: int) -> None:
        if 0 <= index < len(candidates):
            on_confirm(candidates[index])

    overlay.accepted.connect(_accepted)
    overlay.cancelled.connect(on_cancel)
    _ACTIVE_OVERLAY = overlay
    overlay.show_plan(plan, request.windows, request.work_area)
    return overlay
