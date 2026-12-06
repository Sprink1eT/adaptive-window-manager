"""调查主窗口：第 1 步自己排布，第 2 步揭晓求解器 Top-3 并打分。

候选方案在第 1 步提交之前不生成、不显示，避免“锚定效应”——
看过系统答案之后，人很难再画出真正属于自己的排布。
"""

from __future__ import annotations

import random
import time
from dataclasses import dataclass
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QApplication,
    QButtonGroup,
    QComboBox,
    QFileDialog,
    QGridLayout,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QRadioButton,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

from wm.arrange.bench import ScenarioSpec
from wm.arrange.search import solve
from wm.survey.canvas import CanvasWindow, SurveyCanvas
from wm.survey.logic import from_normalized, to_normalized
from wm.survey.scenarios import non_overlapping_initial_rects, select_scenarios, window_label
from wm.survey.store import (
    IDENTITY_CHOICES,
    SurveyResponse,
    SurveyStore,
    default_survey_dir,
    load_or_create_participant,
)
from wm.types import LayoutCandidate, Rect, WindowRole
from wm.ui.theme import Theme, css, is_dark_mode, read_accent_color
from wm.ui.tokens import RADIUS, SPACE

_ERR_NO_CHOICE = "请先选出你最喜欢的方案，或选“都不如我的”。"
_ERR_NO_RATING = "请给每个方案打分（1–5）。"

INSTRUCTION_STEP1 = "请按你最习惯的方式排布这些窗口，不用考虑对错。可拖动窗口，也可拖边缘缩放。"
INSTRUCTION_STEP2 = (
    "下面是系统给出的候选排布。请选出你最喜欢的一个，并给每个方案打 1–5 分；"
    "如果觉得自己的更好，选“都不如我的”。"
)
RATING_CHOICES = (
    "请评分",
    "1 分 · 很差",
    "2 分 · 较差",
    "3 分 · 一般",
    "4 分 · 不错",
    "5 分 · 很好",
)


def build_canvas_windows(spec: ScenarioSpec) -> list[CanvasWindow]:
    """场景里的窗口转成画布窗口；排除角色或锁定的窗口不可拖动。"""
    rects = non_overlapping_initial_rects(spec)
    out = []
    for w in spec.request.windows:
        rect = rects.get(w.hwnd, w.current_rect)
        out.append(
            CanvasWindow(
                hwnd=w.hwnd,
                label=window_label(w),
                role=w.role,
                min_width=w.envelope.tiers[0].width if w.envelope.tiers else w.envelope.min_size[0],
                rect=rect,
                home=rect,
                locked=w.pinned or w.role is WindowRole.EXCLUDED,
            )
        )
    return out


def candidate_rects(cand: LayoutCandidate) -> dict[int, Rect]:
    """候选布局里每个窗口的矩形。"""
    return {p.hwnd: p.rect for p in cand.placements}


@dataclass
class _Pending:
    """第 1 步已提交、等待第 2 步的作答。"""

    response: SurveyResponse
    candidates: tuple[LayoutCandidate, ...]
    order: tuple[int, ...] = ()  # 展示顺序（元素是求解器候选下标），随机打乱以避免位置偏差


def stylesheet(dark: bool, accent: str) -> str:
    """跟随系统亮 / 暗主题的样式表；留足内边距，125% / 150% 缩放下文字不被裁切。"""
    t = Theme.build(dark, accent)
    p, a = t.p, t.accent
    return f"""
    QWidget {{ color: {css(p.text)}; }}
    SurveyWindow {{ background: {css(p.window)}; }}
    QLabel#title {{ font-size: 15pt; font-weight: 600; }}
    QLabel#hint {{ color: {css(p.text_secondary)}; }}
    QLabel#error {{ color: {css(p.critical)}; }}
    QPushButton {{
        background: {css(p.control)}; border: 1px solid {css(p.control_stroke)};
        border-radius: {RADIUS["control"]}px;
        padding: 7px 18px; min-height: 1.4em;
    }}
    QPushButton:hover {{ background: {css(p.control_hover)}; }}
    QPushButton:disabled {{ color: {css(p.text_secondary)}; }}
    QPushButton#primary {{
        background: {css(a.fill)}; color: {css(a.on_fill)}; border: none; font-weight: 600;
    }}
    QComboBox {{ padding: 5px 10px; min-height: 1.4em; }}
    """


class SurveyWindow(QWidget):
    """调查主窗口。"""

    def __init__(
        self,
        scenarios: list[ScenarioSpec],
        store: SurveyStore,
        participant_id: str,
    ) -> None:
        super().__init__()
        self.setAttribute(Qt.WidgetAttribute.WA_StyledBackground, True)
        self.setWindowTitle("排布偏好调查")
        self.resize(1280, 880)
        self.setMinimumSize(840, 620)
        self._scenarios = scenarios
        self._store = store
        self._pid = participant_id
        self._index = 0
        self._step = 1
        self._started = time.monotonic()
        self._drags = 0
        self._pending: _Pending | None = None
        self._answers: dict[str, SurveyResponse] = {}
        self._build_ui()
        self.setStyleSheet(stylesheet(is_dark_mode(), read_accent_color()))
        self._load(0)

    # ---- 界面搭建 -------------------------------------------------------

    def _build_ui(self) -> None:
        root = QVBoxLayout(self)
        root.setContentsMargins(24, 20, 24, 20)
        root.setSpacing(12)

        top = QHBoxLayout()
        self._title = QLabel("")
        self._title.setObjectName("title")
        top.addWidget(self._title, 1)
        top.addWidget(QLabel("我的身份"))
        self._identity = QComboBox()
        self._identity.setEditable(True)
        self._identity.addItems(IDENTITY_CHOICES)
        self._identity.setCurrentIndex(-1)
        self._identity.setPlaceholderText("可选，可自己填写")
        top.addWidget(self._identity)
        self._export_btn = QPushButton("导出")
        self._export_btn.clicked.connect(self._export)
        top.addWidget(self._export_btn)
        root.addLayout(top)

        self._hint = QLabel("")
        self._hint.setObjectName("hint")
        self._hint.setWordWrap(True)
        root.addWidget(self._hint)

        self._pages = QStackedWidget()
        root.addWidget(self._pages, 1)

        # 第 1 页：自己排布
        self._canvas = SurveyCanvas()
        self._canvas.drag_finished.connect(self._on_drag)
        self._pages.addWidget(self._canvas)

        # 第 2 页：候选对比
        self._cmp = QWidget()
        self._cmp_grid = QGridLayout(self._cmp)
        self._cmp_grid.setContentsMargins(0, 0, 0, 0)
        self._cmp_grid.setSpacing(SPACE["md"])
        self._pages.addWidget(self._cmp)

        # 第 3 页：完成
        self._done = QLabel("全部完成，感谢参与！\n可以点右上角“导出”查看并分享结果文件。")
        self._done.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._pages.addWidget(self._done)

        self._error = QLabel("")
        self._error.setObjectName("error")
        root.addWidget(self._error)

        bar = QHBoxLayout()
        self._reset_btn = QPushButton("重置")
        self._reset_btn.clicked.connect(self._canvas.reset)
        self._prev_btn = QPushButton("上一个")
        self._prev_btn.clicked.connect(self._prev)
        self._skip_btn = QPushButton("跳过")
        self._skip_btn.clicked.connect(self._skip)
        self._next_btn = QPushButton("提交并下一步")
        self._next_btn.setObjectName("primary")
        self._next_btn.clicked.connect(self._submit)
        bar.addWidget(self._reset_btn)
        bar.addStretch(1)
        for b in (self._prev_btn, self._skip_btn, self._next_btn):
            bar.addWidget(b)
        root.addLayout(bar)

    # ---- 状态流转 -------------------------------------------------------

    def _on_drag(self) -> None:
        self._drags += 1

    def _spec(self) -> ScenarioSpec:
        return self._scenarios[self._index]

    def _load(self, index: int) -> None:
        """进入第 index 个场景的第 1 步。"""
        self._index = index
        self._step = 1
        self._pending = None
        self._error.setText("")
        if index >= len(self._scenarios):
            self._pages.setCurrentWidget(self._done)
            self._title.setText("完成")
            self._hint.setText("")
            for b in (self._reset_btn, self._prev_btn, self._skip_btn, self._next_btn):
                b.setEnabled(b is self._prev_btn and bool(self._scenarios))
            return
        spec = self._spec()
        req = spec.request
        self._canvas.set_scene(
            req.work_area,
            build_canvas_windows(spec),
            list(req.obstacles),
            margin=req.margin,
            gap=req.gap,
        )
        prior = self._answers.get(spec.name)
        if prior is not None:
            self._canvas.apply_rects(from_normalized(prior.user_rects, req.work_area))
        self._drags = 0
        self._started = time.monotonic()
        self._title.setText(f"场景 {index + 1}/{len(self._scenarios)} · {spec.title}")
        self._hint.setText(INSTRUCTION_STEP1)
        self._pages.setCurrentWidget(self._canvas)
        for b in (self._reset_btn, self._skip_btn):
            b.setEnabled(True)
        self._prev_btn.setEnabled(index > 0)
        self._next_btn.setEnabled(True)
        self._next_btn.setText("提交并下一步")

    def _identity_text(self) -> str:
        return self._identity.currentText().strip()

    def _submit(self) -> None:
        if self._step == 1:
            self._submit_step1()
        else:
            self._submit_step2()

    def _submit_step1(self) -> None:
        """提交自己的排布，然后生成并揭晓候选。"""
        spec = self._spec()
        req = spec.request
        resp = SurveyResponse(
            participant_id=self._pid,
            scenario=spec.name,
            identity=self._identity_text(),
            user_rects=to_normalized(self._canvas.rects(), req.work_area),
            seconds=time.monotonic() - self._started,
            drags=self._drags,
            weights=req.weights.to_dict(),
        )
        plan = solve(req)
        cands = plan.candidates[:3]
        resp.candidates = [to_normalized(candidate_rects(c), req.work_area) for c in cands]
        if not cands:  # 求解器给不出方案：只记录用户排布
            self._finish(resp)
            return
        order = list(range(len(cands)))
        random.Random(f"{self._pid}:{spec.name}").shuffle(order)  # 确定性打乱，便于复现
        self._pending = _Pending(resp, cands, tuple(order))
        self._show_step2()

    def _show_step2(self) -> None:
        assert self._pending is not None
        spec = self._spec()
        req = spec.request
        self._step = 2
        self._error.setText("")
        self._hint.setText(INSTRUCTION_STEP2)
        while self._cmp_grid.count():
            item = self._cmp_grid.takeAt(0)
            widget = item.widget() if item is not None else None
            if widget is not None:
                widget.deleteLater()

        self._group = QButtonGroup(self)
        self._ratings: list[QComboBox] = []
        base = build_canvas_windows(spec)

        def make_canvas(rects: dict[int, Rect]) -> SurveyCanvas:
            c = SurveyCanvas(editable=False)
            c.setMinimumSize(420, 250)
            wins = [
                CanvasWindow(
                    w.hwnd, w.label, w.role, w.min_width, rects.get(w.hwnd, w.rect), w.rect, False
                )
                for w in base
            ]
            c.set_scene(req.work_area, wins, list(req.obstacles), margin=req.margin, gap=req.gap)
            return c

        mine = QLabel("你的排布")
        mine.setObjectName("hint")
        self._cmp_grid.addWidget(mine, 0, 0)
        self._cmp_grid.addWidget(
            make_canvas(from_normalized(self._pending.response.user_rects, req.work_area)), 1, 0
        )
        names = "ABC"
        for pos, i in enumerate(self._pending.order):
            cand = self._pending.candidates[i]
            col = (pos + 1) % 2
            row = ((pos + 1) // 2) * 2
            head = QHBoxLayout()
            radio = QRadioButton(f"方案 {names[pos]}")
            self._group.addButton(radio, i)  # id 用求解器下标，分析时无需再换算
            rating = QComboBox()
            rating.addItems(RATING_CHOICES)
            rating.currentIndexChanged.connect(lambda _: self._on_step2_input_changed())
            self._ratings.append(rating)
            head.addWidget(radio)
            head.addStretch(1)
            head.addWidget(rating)
            holder = QWidget()
            holder.setLayout(head)
            head.setContentsMargins(0, 0, 0, 0)
            self._cmp_grid.addWidget(holder, row, col)
            self._cmp_grid.addWidget(make_canvas(candidate_rects(cand)), row + 1, col)
        self._none = QRadioButton("都不如我的")
        self._group.addButton(self._none, -2)
        self._group.idClicked.connect(lambda _: self._on_step2_input_changed())
        self._cmp_grid.addWidget(self._none, 4, 0, 1, 2)
        self._cmp_grid.setColumnStretch(0, 1)
        self._cmp_grid.setColumnStretch(1, 1)
        self._cmp_grid.setRowStretch(1, 1)
        self._cmp_grid.setRowStretch(3, 1)
        self._pages.setCurrentWidget(self._cmp)
        self._reset_btn.setEnabled(False)
        self._next_btn.setText("提交并下一个")

    def _on_step2_input_changed(self) -> None:
        """补选了缺失选项后立即清除红色校验提示。"""
        if self._step != 2 or not self._error.text():
            return
        choice = self._group.checkedId()
        shown = [r.currentIndex() for r in self._ratings]
        if (
            (choice != -1 and 0 not in shown)
            or (choice != -1 and self._error.text() == _ERR_NO_CHOICE)
            or (0 not in shown and self._error.text() == _ERR_NO_RATING)
        ):
            self._error.setText("")

    def _submit_step2(self) -> None:
        assert self._pending is not None
        choice = self._group.checkedId()
        if choice == -1:
            self._error.setText(_ERR_NO_CHOICE)
            return
        shown = [r.currentIndex() for r in self._ratings]  # 按展示顺序
        if 0 in shown:
            self._error.setText(_ERR_NO_RATING)
            return
        resp = self._pending.response
        ratings = [0] * len(shown)
        for pos, i in enumerate(self._pending.order):
            ratings[i] = shown[pos]  # 还原成求解器顺序
        resp.ratings = ratings
        resp.none_better = choice == -2
        resp.favourite = None if choice == -2 else choice
        self._finish(resp)

    def _finish(self, resp: SurveyResponse) -> None:
        self._store.append(resp)
        self._answers[resp.scenario] = resp
        self._load(self._index + 1)

    def _skip(self) -> None:
        spec = self._spec()
        self._store.append(
            SurveyResponse(
                participant_id=self._pid,
                scenario=spec.name,
                identity=self._identity_text(),
                skipped=True,
            )
        )
        self._load(self._index + 1)

    def _prev(self) -> None:
        self._load(max(0, self._index - 1))

    def _export(self) -> None:
        path, _ = QFileDialog.getSaveFileName(
            self, "导出调查结果", str(Path.home() / "survey_export.json"), "JSON (*.json)"
        )
        if path:
            n = self._store.export_json(Path(path))
            self._error.setText(f"已导出 {n} 条记录到 {path}（文件只在本地，可自行查看）。")


def run(argv: list[str] | None = None, store_path: Path | None = None) -> int:
    """启动调查界面。"""
    import sys

    app = QApplication.instance() or QApplication(argv if argv is not None else sys.argv)
    directory = store_path.parent if store_path else default_survey_dir()
    pid = load_or_create_participant(directory)
    store = SurveyStore(store_path)
    win = SurveyWindow(select_scenarios(pid), store, pid)
    win.show()
    return int(app.exec())
