"""导航栏：真实鼠标点击时始终只有一项选中，一次点击就切页（回归：像多选、要点两次）。"""

from __future__ import annotations

import os

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PySide6.QtCore import Qt  # noqa: E402
from PySide6.QtTest import QTest  # noqa: E402
from test_settings_window import qapp  # noqa: E402,F401

from wm.ui.widgets import NavRail  # noqa: E402


def _rail() -> NavRail:
    rail = NavRail()
    for key in ("a", "b", "c", "d"):
        rail.add_item(key, "overview", key)
    rail.show()
    return rail


def _checked(rail: NavRail) -> list[str]:
    return [k for k in "abcd" if rail.button(k).isChecked()]


def test_click_switches_in_one_click_and_stays_single(qapp: object) -> None:  # noqa: F811
    rail = _rail()
    changed: list[str] = []
    rail.currentChanged.connect(changed.append)
    for key in ("c", "a", "d", "b", "a"):  # 先后往前往后点
        QTest.mouseClick(rail.button(key), Qt.MouseButton.LeftButton)
        assert _checked(rail) == [key]
    assert changed == ["c", "a", "d", "b", "a"]
    QTest.mouseClick(rail.button("a"), Qt.MouseButton.LeftButton)  # 点已选中的：不取消
    assert _checked(rail) == ["a"]
    rail.hide()
