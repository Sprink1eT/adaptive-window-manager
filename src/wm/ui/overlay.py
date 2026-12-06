"""探测浮层：围在目标窗口外面的强调色圆角边框 + 光晕，以及角落的进度胶囊。

这个窗口必须做到三点，否则会干扰探测：

1. **鼠标穿透**（``Qt.WindowTransparentForInput``，对应 Win32 ``WS_EX_TRANSPARENT``）：
   用户的点击直接落到下面的窗口上。
2. **不抢焦点**（``Qt.WindowDoesNotAcceptFocus`` → ``WS_EX_NOACTIVATE``，再加
   ``WA_ShowWithoutActivating``）：目标窗口保持前台和键盘焦点，截图与 UIA 读的都是它。
3. **不在任务栏出现**（``Qt.Tool``）。

视觉（Fluent 2，全部颜色来自当前主题）：

- **边框**：目标窗口外侧 2 px 强调色描边，内圆角 = Win11 窗口圆角 8 px，正好“套”在窗口外面；
  再往外 4 层逐渐变淡的强调色光晕（每层 2 px），在任何壁纸上都看得见，又不像粗框那样压迫。
- **呼吸**：探测中边框和光晕的不透明度在 0.65 ↔ 1.0 之间缓慢往返，表示“正在工作”。
  系统关闭动画时不呼吸；窗口隐藏时计时器停止，不空转。
- **进度胶囊**：浮出层底色 + 柔和阴影，左侧自绘转动的弧（不确定进度），
  ``正在测量`` 用半粗字重，其余信息用次要色，末尾画 ``[Esc] 取消`` 键帽。
  胶囊优先放在窗口外左上方，靠近屏幕边缘时按 ``geometry.place_card`` 的规则翻到内侧。
- **微调模式**（``caption=None``）：实线边框不呼吸，顶边中点贴宽度标签、右边中点贴高度标签。

整个窗口的范围 = 边框光晕 ∪ 胶囊（含阴影余量）∪ 尺寸标签；窗口本身全透明，只在这些位置画东西。
所有输入坐标都是物理像素，内部用 ``geometry.physical_to_logical_rect`` 换成 Qt 逻辑坐标。
为了省 CPU，动画只按 30 帧 / 秒刷新，而且只重画边框那一圈和胶囊（浮层可能和窗口一样大，
分层窗口每次刷新都要把脏区上传给系统合成器）。
"""

from __future__ import annotations

import math
from dataclasses import dataclass

from PySide6.QtCore import QElapsedTimer, QPointF, QRect, QRectF, Qt, QTimer
from PySide6.QtGui import (
    QColor,
    QFont,
    QFontMetrics,
    QHideEvent,
    QPainter,
    QPainterPath,
    QPaintEvent,
    QPen,
    QRegion,
    QShowEvent,
)
from PySide6.QtWidgets import QWidget

from wm.types import Rect
from wm.ui import motion
from wm.ui.geometry import find_screen, physical_to_logical_rect, place_card, qt_screens
from wm.ui.texts import CANCEL_KEY, CANCEL_LABEL, split_progress_caption
from wm.ui.theme import Theme
from wm.ui.theme_manager import base_font, current_theme
from wm.ui.tokens import ELEVATION, MONO_FAMILIES, MOTION, RADIUS, SIZE, SPACE, TYPE
from wm.ui.widgets import ThemeAware, paint_shadow

BORDER_WIDTH = SIZE["focus_stroke"]  # 边框粗细 2 px（逻辑像素，Qt 会按缩放比例放大）
FRAME_RADIUS = RADIUS["window"]  # 边框内圆角 = Win11 窗口圆角
GLOW_LAYERS = 4  # 光晕层数
GLOW_STEP = SPACE["xxs"]  # 每层光晕宽 2 px
HALO = BORDER_WIDTH + GLOW_LAYERS * GLOW_STEP  # 边框 + 光晕总宽（目标窗口外侧）
PULSE_REACH = 28  # 完成回响的细环最远扩到目标窗口外 28 px（浮层窗口要留出这圈）
# 每层光晕相对边框的不透明度（由内向外渐隐）
_GLOW_ALPHA = (0.30, 0.16, 0.07, 0.025)

BREATH_MIN = 0.65  # 呼吸最暗时的不透明度
# 周期不是交互动效，不在 MOTION 四档里：用 slow 的整数倍派生，保持同一节奏
_BREATH_PERIOD_MS = MOTION["slow"] * 6  # 2.4 s 一呼一吸，接近平静呼吸
_SPIN_PERIOD_MS = MOTION["slow"] * 3  # 转圈 1.2 s 一周
_FRAME_MS = 1000 // 30  # 动画刷新 30 帧 / 秒

CAPSULE_H = SIZE["control_h"]  # 进度胶囊高 32
_SPINNER = SIZE["icon"]  # 转圈直径 16
_CAP_H = TYPE["caption"].line + SPACE["xs"]  # 键帽 / 尺寸标签高 20
_CAPSULE_GAP = SPACE["lg"]  # 胶囊与边框外沿的距离（光晕 8 px + 留白 8 px）
_BOUNDS_MARGIN = SPACE["sm"]  # 胶囊离屏幕边缘至少 8 px


def overlay_window_flags() -> Qt.WindowType:
    """浮层窗口标志（单独成函数，方便测试断言）。"""
    return (
        Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.WindowStaysOnTopHint
        | Qt.WindowType.Tool
        | Qt.WindowType.WindowTransparentForInput
        | Qt.WindowType.WindowDoesNotAcceptFocus
        | Qt.WindowType.NoDropShadowWindowHint
    )


def _font(style: str, *, mono: bool = False) -> QFont:
    """按字阶令牌构造字体（自绘文字不走样式表，所以在这里取令牌）。"""
    ts = TYPE[style]
    font = base_font()
    if mono:
        font.setFamilies(list(MONO_FAMILIES))
    font.setPixelSize(ts.size)
    font.setWeight(QFont.Weight(ts.weight))
    return font


def _advance(metrics: QFontMetrics, text: str) -> int:
    return metrics.horizontalAdvance(text) if text else 0


def _capsule_elevation() -> tuple[int, float, float]:
    """胶囊阴影：取浮出层阴影的一半扩散和偏移。

    胶囊只有 32 px 高，套用卡片的 24 px 扩散会变成一团灰雾；Fluent 里小尺寸浮出物
    （工具提示）的阴影本来就比卡片浅一级，所以从同一个令牌按比例派生，而不另起数值。
    """
    blur, dy, strength = ELEVATION["flyout"]
    return blur // 2, dy / 2, strength


def _shadow_margin() -> tuple[int, int, int, int]:
    """胶囊阴影需要的外圈 (左, 上, 右, 下)：阴影向下偏移，所以下边更多。"""
    blur, dy, _s = _capsule_elevation()
    return blur + 1, max(0, math.floor(blur - dy)) + 1, blur + 1, math.ceil(blur + dy) + 1


@dataclass(frozen=True)
class OverlayLayout:
    """浮层各部分的位置（同一坐标系：屏幕逻辑坐标或窗口局部坐标）。

    Attributes:
        window: 浮层窗口矩形（= 下面各部分的并集）。
        target: 目标窗口矩形（边框的内沿）。
        capsule: 进度胶囊；不显示时为 ``None``。
        width_tag: 微调模式顶边中点的宽度标签。
        height_tag: 微调模式右边中点的高度标签。
    """

    window: QRect
    target: QRectF
    capsule: QRectF | None = None
    width_tag: QRectF | None = None
    height_tag: QRectF | None = None

    def ring(self) -> QRectF:
        """边框 + 光晕的外沿。"""
        return self.target.adjusted(-HALO, -HALO, HALO, HALO)

    def translated(self, dx: float, dy: float) -> OverlayLayout:
        def mv(r: QRectF | None) -> QRectF | None:
            return None if r is None else r.translated(dx, dy)

        target = self.target.translated(dx, dy)
        return OverlayLayout(
            window=self.window.translated(round(dx), round(dy)),
            target=target,
            capsule=mv(self.capsule),
            width_tag=mv(self.width_tag),
            height_tag=mv(self.height_tag),
        )


def _clamp_into(rect: QRectF, bounds: QRectF) -> QRectF:
    x = min(max(rect.x(), bounds.left()), max(bounds.left(), bounds.right() - rect.width()))
    y = min(max(rect.y(), bounds.top()), max(bounds.top(), bounds.bottom() - rect.height()))
    return QRectF(x, y, rect.width(), rect.height())


def compute_layout(
    target: Rect,
    bounds: Rect,
    capsule_size: tuple[int, int] | None,
    tag_widths: tuple[int, int] | None,
) -> OverlayLayout:
    """算出浮层各部分的位置（屏幕逻辑坐标；纯计算，便于测试）。

    Args:
        target: 目标窗口（逻辑坐标）。
        bounds: 屏幕范围（逻辑坐标），胶囊和标签不出这个范围。
        capsule_size: 胶囊 (宽, 高)；``None`` 表示不显示胶囊。
        tag_widths: 微调尺寸标签 (宽度标签宽, 高度标签宽)；``None`` 表示不显示。
    """
    t = QRectF(target.x, target.y, target.width, target.height)
    parts: list[QRectF] = [t.adjusted(-PULSE_REACH, -PULSE_REACH, PULSE_REACH, PULSE_REACH)]
    capsule: QRectF | None = None
    if capsule_size is not None:
        cw, ch = capsule_size
        border = Rect(
            target.x - BORDER_WIDTH,
            target.y - BORDER_WIDTH,
            target.width + BORDER_WIDTH * 2,
            target.height + BORDER_WIDTH * 2,
        )
        m = _BOUNDS_MARGIN
        inner = Rect(bounds.x + m, bounds.y + m, bounds.width - 2 * m, bounds.height - 2 * m)
        spot = place_card(border, cw, ch, inner, gap=_CAPSULE_GAP)
        capsule = QRectF(spot.x, spot.y, spot.width, spot.height)
        left, top, right, bottom = _shadow_margin()
        parts.append(capsule.adjusted(-left, -top, right, bottom))
    width_tag = height_tag = None
    if tag_widths is not None:
        b = QRectF(bounds.x, bounds.y, bounds.width, bounds.height)
        line = BORDER_WIDTH / 2  # 标签中线压在边框中线上
        ww, hw = tag_widths
        width_tag = _clamp_into(
            QRectF(t.center().x() - ww / 2, t.top() - line - _CAP_H / 2, ww, _CAP_H), b
        )
        height_tag = _clamp_into(
            QRectF(t.right() + line - hw / 2, t.center().y() - _CAP_H / 2, hw, _CAP_H), b
        )
        parts += [width_tag, height_tag]
    whole = parts[0]
    for part in parts[1:]:
        whole = whole.united(part)
    return OverlayLayout(whole.toAlignedRect(), t, capsule, width_tag, height_tag)


PULSE_MS = 700  # 完成回响总时长
_PROBE_COUNT = 3  # 探针点个数（相位互差 1/3 圈）
_PROBE_TAIL = 6  # 每个点的拖尾段数
_PROBE_TAIL_STEP = 7.0  # 拖尾段间距（逻辑像素）
_PROBE_RADIUS = 3.0
_PROBE_PERIOD_MS = MOTION["slow"] * 5  # 巡游一圈 2 s


def _point_on_rect(rect: QRectF, dist: float) -> QPointF:
    """沿矩形周长（顺时针，从左上角出发）走 ``dist`` 后的点。"""
    w, h = rect.width(), rect.height()
    d = dist % (2 * (w + h))
    if d < w:
        return QPointF(rect.left() + d, rect.top())
    d -= w
    if d < h:
        return QPointF(rect.right(), rect.top() + d)
    d -= h
    if d < w:
        return QPointF(rect.right() - d, rect.bottom())
    d -= w
    return QPointF(rect.left(), rect.bottom() - d)


class _OverlayArt:
    """浮层的全部绘制（窗口和图库预览共用一份代码，保证截图就是真实效果）。"""

    def __init__(self) -> None:
        self.f_strong = _font("body_strong")
        self.f_body = _font("body")
        self.f_caption = _font("caption")
        self.f_mono = _font("caption", mono=True)
        self.lead = ""
        self.rest = ""
        self.cancel = False
        self.tags: tuple[str, str] | None = None

    # -- 测量 --------------------------------------------------------------

    def _keycap_w(self) -> int:
        return _advance(QFontMetrics(self.f_mono), CANCEL_KEY) + SPACE["sm"] * 2

    def set_caption(self, caption: str) -> tuple[int, int]:
        """设置胶囊文字，返回胶囊 (宽, 高)；宽度按字体实测，保证不截断。"""
        self.lead, self.rest, self.cancel = split_progress_caption(caption)
        w = SPACE["md"] + _SPINNER + SPACE["sm"]
        w += _advance(QFontMetrics(self.f_strong), self.lead)
        w += _advance(QFontMetrics(self.f_body), self.rest)
        if self.cancel:
            w += SPACE["lg"] + self._keycap_w() + SPACE["xs"]
            w += _advance(QFontMetrics(self.f_caption), CANCEL_LABEL)
        w += SPACE["lg"]  # 右侧留白比左侧多一点：胶囊右端是圆的，视觉上才平衡
        return math.ceil(w), CAPSULE_H

    def set_tags(self, width_text: str, height_text: str) -> tuple[int, int]:
        self.tags = (width_text, height_text)
        fm = QFontMetrics(self.f_caption)
        pad = SPACE["sm"] * 2
        return _advance(fm, width_text) + pad, _advance(fm, height_text) + pad

    # -- 绘制 --------------------------------------------------------------

    def paint(
        self,
        painter: QPainter,
        layout: OverlayLayout,
        theme: Theme,
        *,
        breath: float,
        phase_ms: float,
        spinning: bool,
    ) -> None:
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setRenderHint(QPainter.RenderHint.TextAntialiasing, True)
        self._paint_frame(painter, layout.target, theme, breath)
        if spinning and layout.capsule is not None:
            self._paint_probes(painter, layout.target, theme, phase_ms)
        if layout.capsule is not None:
            self._paint_capsule(painter, layout.capsule, theme, phase_ms, spinning)
        if self.tags is not None:
            for rect, text in ((layout.width_tag, self.tags[0]), (layout.height_tag, self.tags[1])):
                if rect is not None:
                    self._paint_tag(painter, rect, text, theme)

    def paint_pulse(self, painter: QPainter, target: QRectF, theme: Theme, t: float) -> None:
        """完成回响：两圈强调色环从边框先后向外扩到 ``PULSE_REACH``，边扩边淡（像声呐的“叮”）。"""
        painter.save()
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setBrush(Qt.BrushStyle.NoBrush)
        for delay in (0.0, 0.25):
            u = (t - delay) / (1.0 - delay)
            if u <= 0.0:
                continue
            u = min(1.0, u)
            grow = BORDER_WIDTH + (PULSE_REACH - BORDER_WIDTH - 2) * u
            c = QColor(theme.accent.fill)
            c.setAlphaF(1.0 * (1.0 - u) ** 1.5)
            painter.setPen(QPen(c, BORDER_WIDTH + 1.5 * (1.0 - u)))
            r = FRAME_RADIUS + grow
            painter.drawRoundedRect(target.adjusted(-grow, -grow, grow, grow), r, r)
        painter.restore()

    def _paint_probes(
        self, painter: QPainter, target: QRectF, theme: Theme, phase_ms: float
    ) -> None:
        """探针点：几个强调色小点沿边框巡游（拖着渐隐的尾巴），表达“正在逐边测量”。"""
        ring = target.adjusted(-1, -1, 1, 1)
        perimeter = 2 * (ring.width() + ring.height())
        if perimeter <= 0:
            return
        base = QColor(theme.accent.fill)
        painter.save()
        painter.setPen(Qt.PenStyle.NoPen)
        for k in range(_PROBE_COUNT):
            head = (phase_ms / _PROBE_PERIOD_MS + k / _PROBE_COUNT) % 1.0
            for j in range(_PROBE_TAIL):
                u = (head - j * _PROBE_TAIL_STEP / perimeter) % 1.0
                pt = _point_on_rect(ring, u * perimeter)
                c = QColor(base)
                c.setAlphaF(1.0 - j / _PROBE_TAIL)
                painter.setBrush(c)
                r = _PROBE_RADIUS * (1.0 - 0.6 * j / _PROBE_TAIL)
                painter.drawEllipse(pt, r, r)
        painter.restore()

    def _paint_frame(self, painter: QPainter, target: QRectF, theme: Theme, breath: float) -> None:
        """边框画笔中心线落在目标外 1 px，正好填满 2 px 宽的一圈；光晕再一层层往外。"""
        accent = QColor(theme.accent.fill)
        painter.save()
        painter.setBrush(Qt.BrushStyle.NoBrush)
        for i, alpha in enumerate(_GLOW_ALPHA):
            grow = BORDER_WIDTH + GLOW_STEP * i + GLOW_STEP / 2
            c = QColor(accent)
            c.setAlphaF(alpha * breath)
            painter.setPen(QPen(c, GLOW_STEP))
            r = FRAME_RADIUS + grow
            painter.drawRoundedRect(target.adjusted(-grow, -grow, grow, grow), r, r)
        c = QColor(accent)
        c.setAlphaF(breath)
        painter.setPen(QPen(c, BORDER_WIDTH))
        half = BORDER_WIDTH / 2
        r = FRAME_RADIUS + half
        painter.drawRoundedRect(target.adjusted(-half, -half, half, half), r, r)
        painter.restore()

    def _paint_capsule(
        self, painter: QPainter, rect: QRectF, theme: Theme, phase_ms: float, spinning: bool
    ) -> None:
        p = theme.p
        radius = rect.height() / 2
        blur, dy, strength = _capsule_elevation()
        paint_shadow(painter, rect, radius, blur, dy, p.shadow, strength)
        painter.save()
        painter.setPen(QPen(QColor(p.flyout_stroke), SIZE["stroke"]))
        painter.setBrush(QColor(p.flyout))
        painter.drawRoundedRect(rect.adjusted(0.5, 0.5, -0.5, -0.5), radius - 0.5, radius - 0.5)

        # 转动的弧：位置匀速转，弧长在 60°–260° 之间伸缩（Fluent ProgressRing 的不确定态）
        x = rect.left() + SPACE["md"]
        cy = rect.center().y()
        stroke = SIZE["focus_stroke"]
        ring = QRectF(x, cy - _SPINNER / 2, _SPINNER, _SPINNER).adjusted(
            stroke / 2, stroke / 2, -stroke / 2, -stroke / 2
        )
        if spinning:
            angle = (phase_ms / _SPIN_PERIOD_MS) * 360.0
            span = 60.0 + 200.0 * (0.5 - 0.5 * math.cos(math.pi * phase_ms / _SPIN_PERIOD_MS))
        else:
            angle, span = 0.0, 270.0  # 动画关闭：画一段静止的弧，仍然读作“进行中”
        pen = QPen(QColor(theme.accent.fill), stroke)
        pen.setCapStyle(Qt.PenCapStyle.RoundCap)
        painter.setPen(pen)
        painter.drawArc(ring, int((90.0 - angle) * 16), int(-span * 16))
        x += _SPINNER + SPACE["sm"]

        # 文字：状态（半粗）+ 其余信息（次要色）
        x = self._draw_text(painter, x, rect, self.lead, self.f_strong, p.text)
        x = self._draw_text(painter, x, rect, self.rest, self.f_body, p.text_secondary)

        if self.cancel:
            x += SPACE["lg"]
            cap = QRectF(x, cy - _CAP_H / 2, self._keycap_w(), _CAP_H)
            self._paint_keycap(painter, cap, theme)
            x = cap.right() + SPACE["xs"]
            self._draw_text(painter, x, rect, CANCEL_LABEL, self.f_caption, p.text_secondary)
        painter.restore()

    @staticmethod
    def _draw_text(
        painter: QPainter, x: float, row: QRectF, text: str, font: QFont, color: str
    ) -> float:
        if not text:
            return x
        painter.setFont(font)
        painter.setPen(QColor(color))
        w = QFontMetrics(font).horizontalAdvance(text)
        box = QRectF(x, row.top(), w + 1, row.height())
        painter.drawText(box, Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter, text)
        return x + w

    def _paint_keycap(self, painter: QPainter, cap: QRectF, theme: Theme) -> None:
        """键帽：控件底色 + 细描边 + 底边加深 1 px（和样式表里的 ``QLabel#KeyCap`` 一致）。"""
        p = theme.p
        r = float(RADIUS["control"])
        body = cap.adjusted(0.5, 0.5, -0.5, -0.5)
        painter.setPen(QPen(QColor(p.control_stroke), SIZE["stroke"]))
        painter.setBrush(QColor(p.control))
        painter.drawRoundedRect(body, r, r)
        clip = QPainterPath()
        clip.addRoundedRect(cap, r, r)
        painter.save()
        painter.setClipPath(clip)
        painter.fillRect(
            QRectF(cap.left(), cap.bottom() - SIZE["stroke"] * 2, cap.width(), SIZE["stroke"]),
            QColor(p.control_stroke),
        )
        painter.restore()
        painter.setFont(self.f_mono)
        painter.setPen(QColor(p.text))
        painter.drawText(cap, Qt.AlignmentFlag.AlignCenter, CANCEL_KEY)

    def _paint_tag(self, painter: QPainter, rect: QRectF, text: str, theme: Theme) -> None:
        """尺寸标签：强调色胶囊 + ``on_fill`` 字（和边框同色，读作“这条边的长度”）。"""
        a = theme.accent
        painter.save()
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(a.fill))
        radius = rect.height() / 2
        painter.drawRoundedRect(rect, radius, radius)
        painter.setFont(self.f_caption)
        painter.setPen(QColor(a.on_fill))
        painter.drawText(rect, Qt.AlignmentFlag.AlignCenter, text)
        painter.restore()


class ProbeOverlay(QWidget, ThemeAware):
    """探测 / 微调时围住目标窗口的透明置顶浮层。"""

    def __init__(self) -> None:
        super().__init__(None, overlay_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setWindowTitle("自适应窗口管理器 - 探测浮层")
        self._caption: str | None = None
        self._theme = current_theme()
        self._art = _OverlayArt()
        self._layout: OverlayLayout | None = None  # 窗口局部坐标
        self._breath = 1.0
        self._phase_ms = 0.0
        self._clock = QElapsedTimer()
        self._frame_timer = QTimer(self)
        self._frame_timer.setInterval(_FRAME_MS)
        self._frame_timer.timeout.connect(self._on_frame)
        # 动画：边框跟随（四边弹簧）+ 淡入淡出
        self._bounds: Rect | None = None
        self._capsule_size: tuple[int, int] | None = None
        self._tag_widths: tuple[int, int] | None = None
        self._spring: motion.RectSpring | None = None
        self._pulse = motion.make_animation(self, 0.0, 1.0, speed="slow", curve="decelerate")
        self._pulse.valueChanged.connect(self._on_pulse)
        self._pulse_t = 0.0  # 0 = 没有回响；(0, 1] = 进行中
        self._clock_id: int | None = None
        self._fade = motion.make_animation(self, 0.0, 1.0, speed="fast")
        self._fade.valueChanged.connect(self._on_fade)
        self._fade.finished.connect(self._on_fade_finished)
        self._fading_out = False
        self._watch_theme()

    # -- 只读状态（测试用） ------------------------------------------------

    @property
    def caption(self) -> str | None:
        """当前胶囊文字（``None`` 表示只画边框，即微调模式）。"""
        return self._caption

    @property
    def breathing(self) -> bool:
        """呼吸 / 转圈动画是否在跑。"""
        return self._frame_timer.isActive()

    @property
    def breath(self) -> float:
        """当前边框不透明度系数（0.65–1.0）。"""
        return self._breath

    @property
    def size_tags(self) -> tuple[str, str] | None:
        """微调模式的 (宽度, 高度) 标签文字。"""
        return self._art.tags

    def _to_global(self, rect: QRectF | None) -> QRect | None:
        if rect is None:
            return None
        return rect.translated(self.x(), self.y()).toAlignedRect()

    def capsule_rect(self) -> QRect | None:
        """进度胶囊在屏幕上的矩形（逻辑坐标，不含阴影）。"""
        return None if self._layout is None else self._to_global(self._layout.capsule)

    def tag_rects(self) -> tuple[QRect | None, QRect | None]:
        if self._layout is None:
            return None, None
        return self._to_global(self._layout.width_tag), self._to_global(self._layout.height_tag)

    # -- 公共操作 ----------------------------------------------------------

    def show_target(self, rect: Rect, caption: str | None) -> None:
        """在物理像素矩形 ``rect`` 外画边框，并在角落显示 ``caption``（``None`` = 微调模式）。"""
        self._caption = caption
        screens = qt_screens()
        target = physical_to_logical_rect(rect, screens)
        screen = find_screen(rect.x + rect.width // 2, rect.y + rect.height // 2, screens)
        bounds = (
            Rect(screen.x, screen.y, screen.width, screen.height)
            if screen is not None
            else Rect(
                target.x - HALO, target.y - HALO, target.width + HALO * 2, target.height + HALO * 2
            )
        )
        capsule_size: tuple[int, int] | None = None
        tag_widths: tuple[int, int] | None = None
        if caption:
            capsule_size = self._art.set_caption(caption)
            self._art.tags = None
        else:
            # 标签写物理像素，与卡片标题里的 1280×860 一致
            tag_widths = self._art.set_tags(str(rect.width), str(rect.height))
        self._bounds = bounds
        self._capsule_size = capsule_size
        self._tag_widths = tag_widths
        goal = (target.x, target.y, target.x + target.width, target.y + target.height)
        goal_f = (float(goal[0]), float(goal[1]), float(goal[2]), float(goal[3]))
        self._pulse.stop()  # 新一轮探测打断了回响
        self._pulse_t = 0.0
        was_visible = self.isVisible() and not self._fading_out
        if was_visible and self._spring is not None and motion.rich_motion():
            far = max(abs(a - b) for a, b in zip(self._spring.value, goal_f, strict=True)) > 60
            self._spring.retarget(goal_f, stagger=far)
            if not self._spring.at_rest and self._clock_id is None:
                self._clock_id = motion.FrameClock.shared().subscribe(self._on_spring_frame)
            self._apply_target(self._spring.value)
        else:
            self._spring = motion.RectSpring(goal_f)
            self._apply_target(goal_f)
        if not self.isVisible() or self._fading_out:
            self._begin_fade_in()
        self._sync_animation()
        self.update()

    def finish_pulse(self) -> bool:
        """完成回响：原有边框和胶囊在前半程淡掉，两圈细环向外扩散，放完后隐藏。

        结果卡片由调用方立即显示，这里只负责“探测完成”的反馈，不推迟任何结果。

        Returns:
            是否开始了动画；浮层不可见或系统关动画时返回 ``False``（调用方照常淡出）。
        """
        if not self.isVisible() or self._layout is None or not motion.rich_motion():
            return False
        self._fade.stop()  # 取消 hide_animated 已经开始的整体淡出：回响要自己掌握不透明度
        self._fading_out = False
        self.setWindowOpacity(1.0)
        self._pulse.stop()
        self._pulse.setDuration(PULSE_MS)
        self._pulse.start()
        return True

    def hide_animated(self, speed: str = "fast") -> None:
        """淡出后隐藏（系统关动画时等同 ``hide()``）。"""
        if not self.isVisible():
            return
        if self._fading_out:
            if speed != "fast":  # 已在淡出：只允许“回响”把它拉长，保证回响放得完
                self._fade.setDuration(motion.duration(speed))
            return
        if motion.duration("fast") == 0:
            self.hide()
            return
        self._fading_out = True
        self._fade.stop()
        self._fade.setStartValue(self.windowOpacity())
        self._fade.setEndValue(0.0)
        self._fade.setDuration(motion.duration(speed))
        self._fade.setEasingCurve(motion.easing("accelerate"))
        self._fade.start()

    def _begin_fade_in(self) -> None:
        self._fading_out = False
        self._fade.stop()
        if motion.duration("fast") == 0:
            self.setWindowOpacity(1.0)
            self.show()
            return
        if not self.isVisible():
            self.setWindowOpacity(0.0)
        self._fade.setStartValue(self.windowOpacity())
        self._fade.setEndValue(1.0)
        self._fade.setDuration(motion.duration("fast"))
        self._fade.setEasingCurve(motion.easing("decelerate"))
        self.show()
        self._fade.start()

    def _on_pulse(self, value: object) -> None:
        self._pulse_t = float(value)  # type: ignore[arg-type]
        if self._pulse_t >= 1.0:
            self._pulse_t = 0.0
            self.hide()
            self.setWindowOpacity(1.0)
            return
        self.update()

    def _on_fade(self, value: object) -> None:
        self.setWindowOpacity(float(value))  # type: ignore[arg-type]

    def _on_fade_finished(self) -> None:
        if self._fading_out:
            self._fading_out = False
            self.hide()
            self.setWindowOpacity(1.0)

    def _apply_target(self, edges: tuple[float, float, float, float]) -> None:
        """按给定的四条边（屏幕逻辑坐标）重算布局并摆放窗口。"""
        assert self._bounds is not None
        left, top, right, bottom = (round(v) for v in edges)
        interim = Rect(left, top, max(1, right - left), max(1, bottom - top))
        layout = compute_layout(interim, self._bounds, self._capsule_size, self._tag_widths)
        self._layout = layout.translated(-layout.window.x(), -layout.window.y())
        self.setGeometry(layout.window)
        self.update()

    def _on_spring_frame(self, dt: float) -> None:
        if self._spring is None or not self.isVisible():
            self._release_clock()
            return
        self._apply_target(self._spring.step(dt))
        if self._spring.at_rest:
            self._release_clock()

    def _release_clock(self) -> None:
        if self._clock_id is not None:
            motion.FrameClock.shared().unsubscribe(self._clock_id)
            self._clock_id = None

    # -- 主题 / 动画 -------------------------------------------------------

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def _wants_animation(self) -> bool:
        return self.isVisible() and self._caption is not None and motion.animations_enabled()

    def _sync_animation(self) -> None:
        if self._wants_animation():
            if not self._frame_timer.isActive():
                self._clock.start()
                self._frame_timer.start()
        else:
            self._stop_animation()

    def _stop_animation(self) -> None:
        self._frame_timer.stop()
        self._breath = 1.0
        self._phase_ms = 0.0

    def _on_frame(self) -> None:
        if not self._wants_animation():
            self._stop_animation()
            self.update()
            return
        t = float(self._clock.elapsed())
        self._phase_ms = t
        # 余弦从 1.0 开始：刚出现时最亮，然后慢慢“呼气”到 0.65 再回来
        wave = 0.5 + 0.5 * math.cos(2 * math.pi * t / _BREATH_PERIOD_MS)
        self._breath = BREATH_MIN + (1.0 - BREATH_MIN) * wave
        self.update(self._dirty_region())

    def _dirty_region(self) -> QRegion:
        """只重画边框那一圈和胶囊，窗口中间（目标窗口内容上方）不动。"""
        if self._layout is None:
            return QRegion(self.rect())
        lay = self._layout
        ring = QRegion(lay.ring().toAlignedRect().adjusted(-1, -1, 1, 1))
        inset = FRAME_RADIUS + BORDER_WIDTH
        inner = lay.target.adjusted(inset, inset, -inset, -inset).toAlignedRect()
        region = ring.subtracted(QRegion(inner)) if inner.isValid() else ring
        if lay.capsule is not None:
            region = region.united(QRegion(lay.capsule.toAlignedRect().adjusted(-1, -1, 1, 1)))
        return region

    def showEvent(self, event: QShowEvent) -> None:  # noqa: N802 - Qt 命名
        super().showEvent(event)
        self._sync_animation()

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802 - Qt 命名
        self._stop_animation()  # 隐藏后不空转
        self._release_clock()
        self._fade.stop()
        self._fading_out = False
        super().hideEvent(event)

    # -- 绘制 --------------------------------------------------------------

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        if self._layout is None:
            return
        painter = QPainter(self)
        if self._pulse_t > 0.0:
            painter.setOpacity(max(0.0, 1.0 - 2.0 * self._pulse_t))  # 原有边框和胶囊前半程淡掉
        self._art.paint(
            painter,
            self._layout,
            self._theme,
            breath=self._breath,
            phase_ms=self._phase_ms,
            spinning=self.breathing,
        )
        painter.setOpacity(1.0)
        if self._pulse_t > 0.0:
            self._art.paint_pulse(painter, self._layout.target, self._theme, self._pulse_t)
        painter.end()

    @staticmethod
    def render_preview(
        painter: QPainter,
        target: QRect,
        caption: str | None,
        bounds: QRect,
        *,
        size_text: tuple[str, str] | None = None,
        theme: Theme | None = None,
    ) -> OverlayLayout:
        """图库 / 文档用：把浮层画到任意画布上（坐标就是画布坐标，不建窗口）。

        Args:
            painter: 目标画笔。
            target: 模拟的“被测窗口”矩形（画布坐标）。
            caption: 胶囊文字；``None`` 画微调模式（尺寸标签）。
            bounds: 模拟的屏幕范围（画布坐标）。
            size_text: 微调模式标签文字，缺省用 ``target`` 的宽高。
            theme: 主题，缺省用当前主题。
        """
        art = _OverlayArt()
        t = Rect(target.x(), target.y(), target.width(), target.height())
        b = Rect(bounds.x(), bounds.y(), bounds.width(), bounds.height())
        capsule_size = art.set_caption(caption) if caption else None
        tag_widths = None
        if caption is None:
            w_text, h_text = size_text or (str(target.width()), str(target.height()))
            tag_widths = art.set_tags(w_text, h_text)
        layout = compute_layout(t, b, capsule_size, tag_widths)
        # 固定相位：弧长约 200°，像动画中的某一帧
        art.paint(
            painter,
            layout,
            theme or current_theme(),
            breath=1.0,
            phase_ms=_SPIN_PERIOD_MS * 0.6,
            spinning=caption is not None,
        )
        return layout


__all__ = [
    "BORDER_WIDTH",
    "BREATH_MIN",
    "FRAME_RADIUS",
    "HALO",
    "OverlayLayout",
    "ProbeOverlay",
    "compute_layout",
    "overlay_window_flags",
]
