"""排布预览图库：用模拟场景渲染，不启动真实浮层。"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import replace

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import (
    QColor,
    QPainter,
    QPaintEvent,
    QPen,
)
from PySide6.QtWidgets import QWidget

from wm.types import (
    ArrangePlan,
    ArrangeWindowInput,
    EnvelopeSource,
    Rect,
    WindowRole,
)
from wm.ui._arrange_preview_card import _PreviewArt
from wm.ui._arrange_preview_common import (
    build_boxes,
    default_selection,
    dim_alpha,
)
from wm.ui._arrange_preview_panel import _HudPanel
from wm.ui.theme import Theme, with_alpha
from wm.ui.tokens import RADIUS, SIZE
from wm.ui.widgets import ThemeAware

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
        painter.fillRect(self._area_rect(), QColor(with_alpha(p.shadow, dim_alpha())))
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
