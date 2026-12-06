"""偏好学习页：隐式学习总开关、暂停、最近学到了什么、导入问卷、一键清除。

总开关走和其他设置一样的“应用”流程（持久化到 settings）；暂停 / 导入 / 清除是即时动作，
由窗口转给后端。页面本身只负责摆控件与显示，不碰学习器，方便离屏测试。
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from PySide6.QtWidgets import QWidget

from wm.ui import texts
from wm.ui.tokens import SPACE
from wm.ui.widgets import Button, Card, InfoBar, Page, SettingCard, ToggleSwitch, text_label


class LearningPage(Page):
    """偏好学习页。"""

    def __init__(
        self,
        *,
        on_changed: Callable[[], None],
        on_pause: Callable[[], None],
        on_import: Callable[[], None],
        on_clear: Callable[[], None],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(texts.LEARN_PAGE_TITLE, texts.LEARN_PAGE_SUBTITLE, parent)
        self._paused = False
        self.add(InfoBar("neutral", "", texts.LEARN_PRIVACY))

        self.section("观察")
        self.observe_check = ToggleSwitch(True)
        self.observe_check.toggled.connect(lambda _c: on_changed())
        toggle = SettingCard(texts.LEARN_TOGGLE_TITLE, texts.LEARN_TOGGLE_DESC, icon="sparkle")
        toggle.title_label.setWordWrap(True)
        toggle.add_control(self.observe_check)
        self.add(toggle)
        self.spacing(SPACE["xs"])

        self.pause_btn = Button(texts.LEARN_PAUSE_BTN, icon="pause", on_click=on_pause)
        self.pause_card = SettingCard(texts.LEARN_PAUSE_TITLE, texts.LEARN_PAUSE_IDLE, icon="clock")
        self.pause_card.add_control(self.pause_btn)
        self.add(self.pause_card)

        self.section("已学到的内容")
        self.count_card = SettingCard(texts.LEARN_COUNT_TITLE, "-", icon="library")
        self.add(self.count_card)
        self.spacing(SPACE["xs"])
        recent = Card(padding=SPACE["lg"])
        recent.body.setSpacing(SPACE["sm"])
        recent.body.addWidget(text_label(texts.LEARN_RECENT_TITLE))
        self.recent_label = text_label(texts.LEARN_RECENT_EMPTY, "secondary", wrap=True)
        recent.body.addWidget(self.recent_label)
        self.add(recent)

        self.section("数据")
        self.import_btn = Button(texts.LEARN_IMPORT_BTN, icon="file", on_click=on_import)
        self.import_card = SettingCard(texts.LEARN_IMPORT_TITLE, texts.LEARN_IMPORT_DESC, "file")
        self.import_card.title_label.setWordWrap(True)
        self.import_card.add_control(self.import_btn)
        self.add(self.import_card)
        self.spacing(SPACE["xs"])
        self.clear_btn = Button(texts.LEARN_CLEAR_BTN, "danger", icon="trash", on_click=on_clear)
        self.clear_card = SettingCard(texts.LEARN_CLEAR_TITLE, texts.LEARN_CLEAR_DESC, "trash")
        self.clear_card.title_label.setWordWrap(True)
        self.clear_card.add_control(self.clear_btn)
        self.add(self.clear_card)

    def set_available(self, available: bool) -> None:
        """后端没有学习器时，动作按钮置灰并提示。"""
        for btn in (self.pause_btn, self.import_btn, self.clear_btn):
            btn.setEnabled(available)
        if not available:
            self.count_card.set_description(texts.LEARN_UNAVAILABLE)

    def set_summary(self, summary: dict[str, Any], now: float) -> None:
        """用 ``Learner.recent_summary()`` 刷新统计、最近记录与暂停状态。"""
        self.count_card.set_description(
            texts.format_learn_count(
                int(summary.get("observations", 0)),
                float(summary.get("alpha", 0.0)),
                int(summary["samples"]) if "samples" in summary else None,
            )
        )
        items = [
            texts.format_learn_item(r["kind"], float(r["gain"]), r.get("app_ids", []))
            for r in summary.get("recent", [])
        ]
        self.recent_label.setText("\n".join(items) if items else texts.LEARN_RECENT_EMPTY)
        note = texts.format_pause_until(float(summary.get("paused_until", 0.0)), now)
        self._paused = bool(note)
        self.pause_card.set_description(note or texts.LEARN_PAUSE_IDLE)
        self.pause_btn.setText(
            texts.LEARN_PAUSE_RESUME_BTN if self._paused else texts.LEARN_PAUSE_BTN
        )
        self.relayout()  # 描述 / 最近记录的行数会变，窄窗口下要刷新滚动范围

    @property
    def paused(self) -> bool:
        return self._paused


__all__ = ["LearningPage"]
