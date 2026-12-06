"""调查界面测试（Qt offscreen；PySide6 无法加载时整体跳过）。"""

from __future__ import annotations

import os
from pathlib import Path

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
try:
    from PySide6.QtCore import QEvent, QPointF, QRectF, QSizeF, Qt
    from PySide6.QtGui import QMouseEvent
    from PySide6.QtWidgets import QApplication
except ImportError as exc:  # libEGL 等缺失时 PySide6 导入失败
    pytest.skip(f"PySide6 不可用: {exc}", allow_module_level=True)

from wm.survey.canvas import CanvasWindow, SurveyCanvas, place_label_rect
from wm.survey.scenarios import select_scenarios
from wm.survey.store import SurveyStore
from wm.survey.window import SurveyWindow
from wm.types import Rect, WindowRole


@pytest.fixture(scope="module")
def app() -> QApplication:
    return QApplication.instance() or QApplication([])  # type: ignore[return-value]


def _mouse(kind: QEvent.Type, x: float, y: float) -> QMouseEvent:
    return QMouseEvent(
        kind,
        QPointF(x, y),
        Qt.MouseButton.LeftButton,
        Qt.MouseButton.LeftButton,
        Qt.KeyboardModifier.NoModifier,
    )


def test_canvas_drag_snaps_and_flags(app: QApplication) -> None:
    canvas = SurveyCanvas()
    canvas.resize(800, 450)
    work = Rect(0, 0, 1600, 900)
    wins = [
        CanvasWindow(
            1, "A", WindowRole.PRIMARY, 900, Rect(100, 100, 400, 300), Rect(100, 100, 400, 300)
        ),
        CanvasWindow(
            2, "B", WindowRole.AMBIENT, 200, Rect(800, 100, 300, 300), Rect(800, 100, 300, 300)
        ),
    ]
    canvas.set_scene(work, wins)
    assert [i.kind for i in canvas.issues()[1]] == ["narrow"]
    drags: list[int] = []
    canvas.drag_finished.connect(lambda: drags.append(1))
    from wm.survey.logic import ViewTransform

    v = ViewTransform.fit(work, 800, 450)
    sx, sy = v.to_view(300, 250)
    canvas.mousePressEvent(_mouse(QEvent.Type.MouseButtonPress, sx, sy))
    ex, ey = v.to_view(373, 321)
    canvas.mouseMoveEvent(_mouse(QEvent.Type.MouseMove, ex, ey))
    canvas.mouseReleaseEvent(_mouse(QEvent.Type.MouseButtonRelease, ex, ey))
    r = canvas.rects()[1]
    assert r.x % 8 == 0 and r.y % 8 == 0 and r != Rect(100, 100, 400, 300)
    assert drags == [1]
    canvas.reset()
    assert canvas.rects()[1] == Rect(100, 100, 400, 300)
    canvas.grab()  # 触发一次完整绘制，确认不抛异常


def test_place_label_rect_avoids_overlap_and_renders(app: QApplication) -> None:
    inner = QRectF(0, 0, 300, 200)
    occ = [QRectF(0, 0, 120, 40)]
    placed = place_label_rect(inner, QSizeF(120, 40), occ)
    assert inner.contains(placed)
    assert not placed.intersects(occ[0])

    canvas = SurveyCanvas()
    canvas.resize(800, 450)
    work = Rect(0, 0, 1600, 900)
    wins = [
        CanvasWindow(
            1,
            "底层窗口",
            WindowRole.PRIMARY,
            400,
            Rect(100, 100, 700, 500),
            Rect(100, 100, 700, 500),
        ),
        CanvasWindow(
            2,
            "顶层窗口",
            WindowRole.COMPANION,
            400,
            Rect(120, 110, 600, 450),
            Rect(120, 110, 600, 450),
        ),
    ]
    canvas.set_scene(work, wins)
    canvas.grab()


def test_window_flow(app: QApplication, tmp_path: Path) -> None:
    store = SurveyStore(tmp_path / "r.jsonl")
    scenarios = select_scenarios("tester")[:2]
    win = SurveyWindow(scenarios, store, "tester")
    win.resize(900, 600)
    # 初始窗口互不重叠
    init_rects = list(win._canvas.rects().values())
    from wm.arrange.geom import rects_overlap

    for i, a in enumerate(init_rects):
        for b in init_rects[i + 1 :]:
            assert not rects_overlap(a, b)

    win._submit()  # 第 1 步：直接用初始排布提交
    assert win._step == 2
    # 候选预览画布最小尺寸已放大
    canvases = win._cmp.findChildren(SurveyCanvas)
    assert canvases and all(c.minimumWidth() >= 420 and c.minimumHeight() >= 250 for c in canvases)

    win._submit()  # 没选就提交：应被拒绝
    assert win._step == 2 and win._error.text()
    win._group.button(0).click()  # 补选后红色校验提示立即消失
    assert win._error.text() == ""

    win._submit()  # 没打分就提交：应被拒绝
    assert win._step == 2 and win._error.text()
    for r in win._ratings:
        r.setCurrentIndex(4)  # 补全评分后提示立即消失
    assert win._error.text() == ""

    win._submit()
    assert win._step == 1 and win._index == 1
    win._skip()
    rows = store.read_all()
    assert len(rows) == 2
    assert rows[0].favourite == 0 and rows[0].ratings and rows[1].skipped
    assert win._index == 2
