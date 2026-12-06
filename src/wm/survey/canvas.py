"""排布画布：把工作区等比缩放进控件，窗口画成按角色着色的圆角矩形。

- 可拖动、可从边 / 角缩放，吸附 8 px 网格与邻居边缘；
- 拖动时画出触发吸附的参考线，并常驻显示边距线；
- 窗口窄于最小可用宽度（包络第 0 档）或与其他窗口重叠时画红并写出原因
  （重叠是允许的，只做标记）；
- 只读模式用于第二步展示候选方案。
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from PySide6.QtCore import QPointF, QRectF, QSizeF, Qt, Signal
from PySide6.QtGui import (
    QColor,
    QCursor,
    QFontMetrics,
    QMouseEvent,
    QPainter,
    QPaintEvent,
    QPen,
)
from PySide6.QtWidgets import QSizePolicy, QWidget

from wm.survey.logic import (
    Issue,
    ViewTransform,
    apply_resize_delta,
    snap_move,
    snap_resize,
    validate_window,
)
from wm.types import Rect, WindowRole
from wm.ui.theme import DEFAULT_ACCENT, Theme, is_dark_mode, read_accent_color
from wm.ui.tokens import RADIUS, SPACE

_HANDLE_PX = 7  # 边缘缩放热区（逻辑像素）
_RADIUS = float(RADIUS["card"])

# 角色配色：(亮色填充, 亮色边框, 暗色填充, 暗色边框)
_ROLE_COLORS: dict[WindowRole, tuple[str, str, str, str]] = {
    WindowRole.PRIMARY: ("#DBEAFE", "#2563EB", "#1E3A8A", "#60A5FA"),
    WindowRole.COMPANION: ("#D1FAE5", "#059669", "#064E3B", "#34D399"),
    WindowRole.REFERENCE: ("#FEF3C7", "#D97706", "#78350F", "#FBBF24"),
    WindowRole.AMBIENT: ("#E5E7EB", "#6B7280", "#374151", "#9CA3AF"),
    WindowRole.EXCLUDED: ("#F3F4F6", "#9CA3AF", "#1F2937", "#6B7280"),
}


def _overlap_area(a: QRectF, b: QRectF) -> float:
    inter = a.intersected(b)
    if inter.isEmpty():
        return 0.0
    return float(inter.width() * inter.height())


def place_label_rect(
    inner: QRectF,
    size: QSizeF,
    occupied: Sequence[QRectF],
    *,
    gap: float = float(SPACE["xs"]),
) -> QRectF:
    """在 ``inner`` 内为标签块寻找尽量不与 ``occupied`` 重叠的位置。"""
    w = min(size.width(), inner.width())
    h = min(size.height(), inner.height())
    candidates: list[tuple[float, float]] = [(inner.left(), inner.top())]
    for occ in sorted(occupied, key=lambda r: r.bottom()):
        candidates.append((inner.left(), occ.bottom() + gap))
    for occ in sorted(occupied, key=lambda r: r.right()):
        candidates.append((occ.right() + gap, inner.top()))
    candidates.extend(
        [
            (inner.left(), inner.bottom() - h),
            (inner.right() - w, inner.top()),
            (inner.right() - w, inner.bottom() - h),
        ]
    )
    best_rect: QRectF | None = None
    best_area = float("inf")
    for x, y in candidates:
        if (
            x < inner.left() - 0.5
            or y < inner.top() - 0.5
            or x + w > inner.right() + 0.5
            or y + h > inner.bottom() + 0.5
        ):
            continue
        cand = QRectF(x, y, w, h)
        area = sum(_overlap_area(cand, occ) for occ in occupied)
        if area == 0.0:
            return cand
        if area < best_area:
            best_area = area
            best_rect = cand
    return best_rect if best_rect is not None else QRectF(inner.left(), inner.top(), w, h)


@dataclass
class CanvasWindow:
    """画布上的一个窗口。``locked`` 的窗口（固定 / 排除角色）不可拖动。"""

    hwnd: int
    label: str
    role: WindowRole
    min_width: int
    rect: Rect
    home: Rect
    locked: bool = False


@dataclass
class _Drag:
    hwnd: int
    handle: str  # "" 表示移动，否则 l/r/t/b 的组合
    origin: Rect
    start_x: float
    start_y: float
    moved: bool = False


@dataclass
class _Guides:
    xs: tuple[int, ...] = ()
    ys: tuple[int, ...] = ()


class SurveyCanvas(QWidget):
    """排布画布控件。

    Signals:
        changed: 任一窗口的矩形变化后发出（拖动过程中也发）。
        drag_finished: 一次有效拖动 / 缩放松手后发出（用于统计拖动次数）。
    """

    changed = Signal()
    drag_finished = Signal()

    def __init__(self, *, editable: bool = True, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._editable = editable
        self._work = Rect(0, 0, 1920, 1080)
        self._windows: list[CanvasWindow] = []  # 列表顺序即 Z 序，末尾在最上
        self._obstacles: list[Rect] = []
        self._margin = 8
        self._gap = 8
        self._drag: _Drag | None = None
        self._guides = _Guides()
        self._dark = False
        self._accent = DEFAULT_ACCENT
        self._theme = Theme.build(self._dark, self._accent)
        self.setMouseTracking(True)
        self.setMinimumSize(320, 180)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Expanding)
        self.refresh_theme()

    # ---- 场景 -----------------------------------------------------------

    def refresh_theme(self) -> None:
        """重新读取系统亮 / 暗主题与强调色。"""
        self._dark = is_dark_mode()
        self._accent = read_accent_color()
        self._theme = Theme.build(self._dark, self._accent)
        self.update()

    def set_scene(
        self,
        work: Rect,
        windows: list[CanvasWindow],
        obstacles: list[Rect] | None = None,
        *,
        margin: int = 8,
        gap: int = 8,
    ) -> None:
        self._work = work
        self._windows = list(windows)
        self._obstacles = list(obstacles or [])
        self._margin = margin
        self._gap = gap
        self._drag = None
        self._guides = _Guides()
        self.update()
        self.changed.emit()

    def rects(self) -> dict[int, Rect]:
        """当前每个窗口的矩形（工作区像素坐标）。"""
        return {w.hwnd: w.rect for w in self._windows}

    def reset(self) -> None:
        """全部窗口回到 ``current_rect``。"""
        for w in self._windows:
            w.rect = w.home
        self._guides = _Guides()
        self.update()
        self.changed.emit()

    def apply_rects(self, rects: dict[int, Rect]) -> None:
        """恢复一组已有排布（用于“上一个”回看）；未知窗口忽略。"""
        for w in self._windows:
            if w.hwnd in rects and not w.locked:
                w.rect = rects[w.hwnd]
        self.update()
        self.changed.emit()

    def issues(self) -> dict[int, list[Issue]]:
        """每个窗口当前的违规提示。"""
        rects = self.rects()
        names = {w.hwnd: w.label for w in self._windows}
        return {
            w.hwnd: validate_window(w.rect, w.min_width, rects, names, self_hwnd=w.hwnd)
            for w in self._windows
        }

    # ---- 坐标 -----------------------------------------------------------

    def _view(self) -> ViewTransform:
        return ViewTransform.fit(self._work, float(self.width()), float(self.height()))

    def _screen_rect(self, rect: Rect, v: ViewTransform) -> QRectF:
        x, y = v.to_view(rect.x, rect.y)
        return QRectF(x, y, rect.width * v.scale, rect.height * v.scale)

    def _hit(self, pos: QPointF) -> tuple[CanvasWindow, str] | None:
        """从最上层往下找命中的窗口，返回 (窗口, 缩放柄)。"""
        v = self._view()
        for win in reversed(self._windows):
            r = self._screen_rect(win.rect, v)
            outer = r.adjusted(-_HANDLE_PX / 2, -_HANDLE_PX / 2, _HANDLE_PX / 2, _HANDLE_PX / 2)
            if not outer.contains(pos):
                continue
            # 窗口很小时，热区不能吃掉整个窗口，至少留出中间可拖动
            hp = min(float(_HANDLE_PX), r.width() / 3, r.height() / 3)
            handle = ""
            if pos.x() <= r.left() + hp:
                handle += "l"
            elif pos.x() >= r.right() - hp:
                handle += "r"
            if pos.y() <= r.top() + hp:
                handle += "t"
            elif pos.y() >= r.bottom() - hp:
                handle += "b"
            return win, handle
        return None

    # ---- 鼠标 -----------------------------------------------------------

    @staticmethod
    def _cursor_for(handle: str) -> Qt.CursorShape:
        if handle in ("l", "r"):
            return Qt.CursorShape.SizeHorCursor
        if handle in ("t", "b"):
            return Qt.CursorShape.SizeVerCursor
        if handle in ("lt", "rb"):
            return Qt.CursorShape.SizeFDiagCursor
        if handle in ("rt", "lb"):
            return Qt.CursorShape.SizeBDiagCursor
        return Qt.CursorShape.SizeAllCursor

    def mousePressEvent(self, event: QMouseEvent) -> None:
        if not self._editable or event.button() != Qt.MouseButton.LeftButton:
            return
        hit = self._hit(event.position())
        if hit is None or hit[0].locked:
            return
        win, handle = hit
        self._windows.remove(win)
        self._windows.append(win)  # 点击置顶
        wx, wy = self._view().to_work(event.position().x(), event.position().y())
        self._drag = _Drag(win.hwnd, handle, win.rect, wx, wy)
        self.update()

    def mouseMoveEvent(self, event: QMouseEvent) -> None:
        if not self._editable:
            return
        if self._drag is None:
            hit = self._hit(event.position())
            if hit is None or hit[0].locked:
                self.unsetCursor()
            else:
                self.setCursor(QCursor(self._cursor_for(hit[1])))
            return
        d = self._drag
        win = next(w for w in self._windows if w.hwnd == d.hwnd)
        v = self._view()
        wx, wy = v.to_work(event.position().x(), event.position().y())
        dx, dy = round(wx - d.start_x), round(wy - d.start_y)
        others = [w.rect for w in self._windows if w.hwnd != d.hwnd] + self._obstacles
        threshold = max(4, round(10 / v.scale))  # 吸附距离固定约 10 个屏幕像素
        if d.handle:
            raw = apply_resize_delta(d.origin, d.handle, dx, dy)
            res = snap_resize(
                raw,
                d.handle,
                others,
                self._work,
                margin=self._margin,
                gap=self._gap,
                threshold=threshold,
            )
        else:
            raw = Rect(d.origin.x + dx, d.origin.y + dy, d.origin.width, d.origin.height)
            res = snap_move(
                raw, others, self._work, margin=self._margin, gap=self._gap, threshold=threshold
            )
        if res.rect != win.rect:
            win.rect = res.rect
            d.moved = True
            self.changed.emit()
        self._guides = _Guides(res.guides_x, res.guides_y)
        self.update()

    def mouseReleaseEvent(self, event: QMouseEvent) -> None:
        if self._drag is None:
            return
        moved = self._drag.moved
        self._drag = None
        self._guides = _Guides()
        self.update()
        if moved:
            self.drag_finished.emit()

    # ---- 绘制 -----------------------------------------------------------

    def _palette(self) -> tuple[QColor, QColor, QColor]:
        """(控件背景, 工作区背景, 文字色)。"""
        p = self._theme.p
        return QColor(p.window), QColor(p.flyout), QColor(p.text)

    def paintEvent(self, event: QPaintEvent) -> None:
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        bg, work_bg, text = self._palette()
        p.fillRect(self.rect(), bg)
        v = self._view()
        work_rect = self._screen_rect(self._work, v)
        p.setPen(QPen(QColor(self._theme.p.card_stroke), 1))
        p.setBrush(work_bg)
        p.drawRoundedRect(work_rect, 6, 6)

        # 边距线：工作区内缩 margin 的虚线框
        m = self._margin * v.scale
        dash = QPen(QColor(self._theme.p.divider), 1, Qt.PenStyle.DashLine)
        p.setPen(dash)
        p.setBrush(Qt.BrushStyle.NoBrush)
        p.drawRect(work_rect.adjusted(m, m, -m, -m))

        for ob in self._obstacles:
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(QColor(self._theme.p.control_alt))
            p.drawRoundedRect(
                self._screen_rect(ob, v), float(RADIUS["control"]), float(RADIUS["control"])
            )

        issues = self.issues()
        for win in self._windows:
            self._paint_window_box(p, win, v, issues.get(win.hwnd, []))

        # 标签按从上到下 Z 序摆放，优先保住顶层窗口标签，底层重叠窗口自动错开位置
        occupied: list[QRectF] = []
        for win in reversed(self._windows):
            placed = self._paint_window_label(p, win, v, issues.get(win.hwnd, []), text, occupied)
            if placed is not None:
                occupied.append(placed)

        accent = QColor(self._accent)
        p.setPen(QPen(accent, 1, Qt.PenStyle.DashLine))
        for gx in self._guides.xs:
            sx, _ = v.to_view(gx, 0)
            p.drawLine(QPointF(sx, work_rect.top()), QPointF(sx, work_rect.bottom()))
        for gy in self._guides.ys:
            _, sy = v.to_view(0, gy)
            p.drawLine(QPointF(work_rect.left(), sy), QPointF(work_rect.right(), sy))
        p.end()

    def _paint_window_box(
        self,
        p: QPainter,
        win: CanvasWindow,
        v: ViewTransform,
        issues: list[Issue],
    ) -> None:
        light_fill, light_edge, dark_fill, dark_edge = _ROLE_COLORS.get(
            win.role, _ROLE_COLORS[WindowRole.AMBIENT]
        )
        fill = QColor(dark_fill if self._dark else light_fill)
        edge = QColor(dark_edge if self._dark else light_edge)
        if issues:
            bad = QColor(self._theme.p.critical)
            fill, edge = QColor(bad), QColor(bad)
            fill.setAlpha(70 if not self._dark else 110)
        r = self._screen_rect(win.rect, v)
        p.setBrush(fill)
        p.setPen(QPen(edge, 2 if issues else 1.5))
        p.drawRoundedRect(r, _RADIUS, _RADIUS)
        if win.locked:
            p.setPen(QPen(edge, 1, Qt.PenStyle.DotLine))
            p.drawRoundedRect(r.adjusted(3, 3, -3, -3), _RADIUS - 2, _RADIUS - 2)

    def _paint_window_label(
        self,
        p: QPainter,
        win: CanvasWindow,
        v: ViewTransform,
        issues: list[Issue],
        text: QColor,
        occupied: Sequence[QRectF],
    ) -> QRectF | None:
        r = self._screen_rect(win.rect, v)
        pad = float(SPACE["xs"])
        inner = r.adjusted(SPACE["sm"], SPACE["xs"] + 2, -SPACE["sm"], -(SPACE["xs"] + 2))

        title_font = p.font()
        title_font.setPointSizeF(max(8.0, self.font().pointSizeF()))
        title_font.setBold(True)
        title_fm = QFontMetrics(title_font)
        if inner.width() < 24 or inner.height() < title_fm.height():
            return None

        body_font = p.font()
        body_font.setPointSizeF(title_font.pointSizeF())
        body_font.setBold(False)
        body_fm = QFontMetrics(body_font)

        max_text_w = max(1.0, inner.width() - 2 * pad)
        title_text = title_fm.elidedText(win.label, Qt.TextElideMode.ElideRight, int(max_text_w))
        size_text = f"{win.rect.width}×{win.rect.height}"
        issue_texts = [
            body_fm.elidedText(issue.message, Qt.TextElideMode.ElideRight, int(max_text_w))
            for issue in issues
        ]

        # 计算标签块所需宽高，确保能包住标题与可见辅助信息
        block_w = min(
            inner.width(),
            max(
                [title_fm.horizontalAdvance(title_text), body_fm.horizontalAdvance(size_text)]
                + [body_fm.horizontalAdvance(t) for t in issue_texts]
            )
            + 2 * pad,
        )
        block_h = title_fm.height() + 2 * pad
        show_size = inner.height() >= block_h + body_fm.height()
        if show_size:
            block_h += body_fm.height()
        shown_issues: list[str] = []
        for it in issue_texts:
            if block_h + body_fm.height() > inner.height():
                break
            shown_issues.append(it)
            block_h += body_fm.height()

        box = place_label_rect(inner, QSizeF(block_w, block_h), occupied)
        p.save()
        p.setClipRect(inner)

        # 绘制半透明背景胶囊，避免重叠窗口下的文字相互干扰
        capsule_bg = QColor(self._theme.p.flyout)
        capsule_bg.setAlpha(235)
        p.setBrush(capsule_bg)
        p.setPen(QPen(QColor(self._theme.p.flyout_stroke), 1))
        p.drawRoundedRect(box, float(RADIUS["control"]), float(RADIUS["control"]))

        tx = box.left() + pad
        ty = box.top() + pad
        bad_color = QColor(self._theme.p.critical)
        p.setFont(title_font)
        p.setPen(bad_color if issues and not self._dark else text)
        p.drawText(QPointF(tx, ty + title_fm.ascent()), title_text)
        ty += title_fm.height()

        p.setFont(body_font)
        if show_size:
            p.setPen(QColor(self._theme.p.text_secondary))
            p.drawText(QPointF(tx, ty + body_fm.ascent()), size_text)
            ty += body_fm.height()
        for it in shown_issues:
            p.setPen(bad_color)
            p.drawText(QPointF(tx, ty + body_fm.ascent()), it)
            ty += body_fm.height()
        p.restore()
        return box
