"""“偏好学习”设置页：总开关持久化、暂停、摘要、清除（二次确认）、问卷导入。"""

from __future__ import annotations

import os
from pathlib import Path
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest  # noqa: E402
from PySide6.QtWidgets import QApplication, QFileDialog  # noqa: E402
from test_learn_observe import make_obs  # noqa: E402
from test_settings_window import FakeBackend, qapp  # noqa: E402,F401

from wm.app_panel import AppPanelBackend  # noqa: E402
from wm.learn import Learner  # noqa: E402
from wm.settings import Settings, load_settings, save_settings  # noqa: E402
from wm.ui import texts  # noqa: E402
from wm.ui.settings_window import SettingsWindow  # noqa: E402
from wm.ui.widgets import ConfirmDialog  # noqa: E402


class LearnBackend(FakeBackend):
    """在假后端上加上 LearningBackend 的四个方法。"""

    def __init__(self) -> None:
        super().__init__()
        self.summary: dict[str, Any] = {
            "observations": 12,
            "alpha": 1.0,
            "paused_until": 0.0,
            "recent": [
                {"ts": 1.0, "kind": "from_scratch", "gain": 1.0, "app_ids": ["a.exe", "b.exe"]}
            ],
        }
        self.paused_for: list[float] = []
        self.cleared = 0
        self.imported: list[str] = []

    def learning_summary(self) -> dict[str, Any]:
        return self.summary

    def pause_learning(self, seconds: float) -> None:
        self.paused_for.append(seconds)

    def clear_learning(self) -> None:
        self.cleared += 1

    def import_survey(self, path: str) -> int:
        self.imported.append(path)
        return 7


@pytest.fixture
def backend() -> LearnBackend:
    return LearnBackend()


@pytest.fixture
def window(qapp: QApplication, backend: LearnBackend) -> Any:  # noqa: F811
    win = SettingsWindow(backend, backdrop=False)
    win.navigate("learning", animate=False)
    yield win
    win.hide()
    win.deleteLater()


def test_settings_default_on_and_persisted(tmp_path: Path) -> None:
    assert Settings().observe_enabled is True
    path = tmp_path / "s.json"
    save_settings(Settings(observe_enabled=False), path)
    assert load_settings(path).observe_enabled is False
    path.write_text('{"observe_enabled": "oops-not-bool-but-truthy"}', encoding="utf-8")
    assert load_settings(path).observe_enabled is True


def test_toggle_goes_through_apply(window: SettingsWindow, backend: LearnBackend) -> None:
    assert window._learning.observe_check.isChecked()
    window._learning.observe_check.setChecked(False)
    assert window.has_unapplied_changes
    window._autosave.flush()
    assert backend.applied[-1].observe_enabled is False


def test_summary_shown_with_numbers_and_apps(window: SettingsWindow) -> None:
    page = window._learning
    assert "12 条" in page.count_card.description_label.text()
    assert "a.exe、b.exe" in page.recent_label.text()
    assert "强度 1.0" in page.recent_label.text()


def test_pause_button_pauses_one_hour(window: SettingsWindow, backend: LearnBackend) -> None:
    window._learning.pause_btn.click()
    assert backend.paused_for == [float(texts.LEARN_PAUSE_SECONDS)]


def test_pause_button_resumes_when_paused(window: SettingsWindow, backend: LearnBackend) -> None:
    import time

    backend.summary["paused_until"] = time.time() + 1800
    window.refresh_learning()
    assert window._learning.paused
    window._learning.pause_btn.click()
    assert backend.paused_for == [0.0]


def test_clear_requires_confirmation(
    window: SettingsWindow, backend: LearnBackend, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(ConfirmDialog, "ask", staticmethod(lambda *a, **k: False))
    window._learning.clear_btn.click()
    assert backend.cleared == 0
    monkeypatch.setattr(ConfirmDialog, "ask", staticmethod(lambda *a, **k: True))
    window._learning.clear_btn.click()
    assert backend.cleared == 1


def test_import_uses_chosen_file(
    window: SettingsWindow, backend: LearnBackend, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(QFileDialog, "getOpenFileName", staticmethod(lambda *a, **k: ("", "")))
    window._learning.import_btn.click()
    assert backend.imported == []
    monkeypatch.setattr(
        QFileDialog, "getOpenFileName", staticmethod(lambda *a, **k: ("/x/survey.jsonl", ""))
    )
    window._learning.import_btn.click()
    assert backend.imported == ["/x/survey.jsonl"]


def test_plain_backend_disables_actions(qapp: QApplication) -> None:  # noqa: F811
    win = SettingsWindow(FakeBackend(), backdrop=False)
    try:
        assert not win._learning.clear_btn.isEnabled()
    finally:
        win.deleteLater()


def test_format_helpers() -> None:
    assert texts.format_learn_item("undo", 0.5, ["a.exe"]) == "a.exe · 撤销了自动排布 · 强度 0.5"
    assert "等" in texts.format_learn_item("x", 1, ["a", "b", "c", "d"])
    assert texts.format_pause_until(100.0, 200.0) == ""
    assert "30 分钟" in texts.format_pause_until(2000.0, 200.0)


def test_app_panel_backend_drives_real_learner(tmp_path: Path) -> None:
    learner = Learner(tmp_path / "l.db", clock=lambda: 100.0)
    panel = AppPanelBackend(
        store=None,  # type: ignore[arg-type]
        history=None,  # type: ignore[arg-type]
        settings=Settings(),
        db_path="x",
        log_path=tmp_path / "a.log",
        settings_path=None,
        hotkey_status=lambda: [],
        is_paused=lambda: False,
        is_probing=lambda: False,
        set_paused=lambda p: None,
        apply_settings=lambda s: [],
        list_windows=lambda: [],
        start_reprobe=lambda w: False,
        get_learner=lambda: learner,
    )
    assert learner.record_observation(make_obs(), now=100.0)
    assert panel.learning_summary()["observations"] == 1
    panel.pause_learning(3600)
    assert not learner.observing(now=100.0)
    assert not learner.record_observation(make_obs(2.0), now=100.0)
    panel.pause_learning(0)
    assert learner.observing(now=100.0)
    panel.clear_learning()
    assert panel.learning_summary()["observations"] == 0
    learner.close()


def test_panel_backend_without_learner_raises(tmp_path: Path) -> None:
    panel = AppPanelBackend(
        store=None,  # type: ignore[arg-type]
        history=None,  # type: ignore[arg-type]
        settings=Settings(),
        db_path="x",
        log_path=tmp_path / "a.log",
        settings_path=None,
        hotkey_status=lambda: [],
        is_paused=lambda: False,
        is_probing=lambda: False,
        set_paused=lambda p: None,
        apply_settings=lambda s: [],
        list_windows=lambda: [],
        start_reprobe=lambda w: False,
    )
    with pytest.raises(RuntimeError):
        panel.clear_learning()


def test_format_learn_count_shows_survey_samples() -> None:
    assert texts.format_learn_count(
        0, 1.0, 30
    ) == "0 条 · 问卷等其他样本 30 条 · 已采信 100%".replace(" · ", texts.SEP)
    assert "问卷" not in texts.format_learn_count(5, 0.5, 5)
    assert "问卷" not in texts.format_learn_count(5, 0.5)


def test_summary_relayouts_scroll_range(qapp: QApplication) -> None:  # noqa: F811
    """窄窗口下摘要变长后，滚动范围要跟着变，否则末尾卡片被底栏遮住一半。"""
    win = SettingsWindow(LearnBackend(), backdrop=False)
    win.resize(620, 560)
    win._stack.setCurrentWidget(win._learning)
    win.show()
    qapp.processEvents()
    page = win._learning
    page.set_summary({"observations": 0, "alpha": 0.0, "recent": [], "paused_until": 0.0}, 0.0)
    before = page.verticalScrollBar().maximum()
    recent = [{"kind": "manual", "gain": 1.0, "app_ids": ["a.exe", "b.exe", "c.exe", "d.exe"]}] * 5
    page.set_summary({"observations": 0, "alpha": 0.0, "recent": recent, "paused_until": 0.0}, 0.0)
    qapp.processEvents()
    assert page.verticalScrollBar().maximum() > before
    clear = page.clear_card
    bottom = clear.mapTo(page.viewport(), clear.rect().bottomLeft()).y()
    page.verticalScrollBar().setValue(page.verticalScrollBar().maximum())
    qapp.processEvents()
    assert clear.mapTo(page.viewport(), clear.rect().bottomLeft()).y() <= page.viewport().height()
    assert bottom > 0
    win.hide()
