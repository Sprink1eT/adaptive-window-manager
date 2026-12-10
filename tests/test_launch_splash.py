from itertools import product

import pytest

from wm.ui.launch_splash import should_show


@pytest.mark.parametrize(
    "first,upgraded,always,autostarted", list(product((False, True), repeat=4))
)
def test_should_show(first: bool, upgraded: bool, always: bool, autostarted: bool) -> None:
    assert should_show(first, upgraded, always, autostarted) == (
        not autostarted and (first or upgraded or always)
    )


def test_start_persists_version_and_skips_autostart(
    tmp_path: object, monkeypatch: pytest.MonkeyPatch
) -> None:
    import sys
    from pathlib import Path

    from PySide6.QtWidgets import QApplication

    from wm import __version__
    from wm.settings import load_settings
    from wm.ui import launch_splash as splash

    assert isinstance(tmp_path, Path)
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    monkeypatch.setattr(splash.autostart, "migrate_legacy_command", lambda: None)
    monkeypatch.setattr(splash.motion, "rich_motion", lambda: False)
    monkeypatch.setattr(sys, "argv", ["wm", "--autostart"])
    app = QApplication.instance() or QApplication([])
    assert splash.start_launch_splash() is None
    monkeypatch.setattr(sys, "argv", ["wm"])
    widget = splash.start_launch_splash()
    assert widget is not None and widget.isVisible()
    assert widget.accessibleName() == "正在启动"
    assert load_settings().launch_animation_version == __version__
    widget.finish()
    assert not widget.isVisible()
    assert splash.start_launch_splash() is None
    from wm.settings import save_settings

    settings = load_settings()
    settings.launch_animation_always = True
    save_settings(settings)
    widget2 = splash.start_launch_splash()
    assert widget2 is not None and widget2.isVisible()
    widget2.finish()
    monkeypatch.setattr(sys, "argv", ["wm", "--autostart"])
    assert splash.start_launch_splash() is None
    app.processEvents()


def test_timeout_after_blocked_initialization(monkeypatch: pytest.MonkeyPatch) -> None:
    from PySide6.QtWidgets import QApplication

    from wm.ui import launch_splash as splash

    app = QApplication.instance() or QApplication([])
    monkeypatch.setattr(splash.motion, "rich_motion", lambda: False)
    widget = splash.LaunchSplash()
    widget._shown_at -= 7
    widget.finish()
    assert not widget.isVisible()
    app.processEvents()


def test_click_and_escape_close_splash(monkeypatch: pytest.MonkeyPatch) -> None:
    from PySide6.QtCore import Qt
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication

    from wm.ui import launch_splash as splash

    app = QApplication.instance() or QApplication([])
    monkeypatch.setattr(splash.motion, "rich_motion", lambda: False)
    widget = splash.LaunchSplash()
    QTest.mouseClick(widget, Qt.MouseButton.LeftButton)
    assert not widget.isVisible()
    widget2 = splash.LaunchSplash()
    QTest.keyClick(widget2, Qt.Key.Key_Escape)
    assert not widget2.isVisible()
    app.processEvents()


@pytest.mark.parametrize("contents", [b"{broken", b"\xff\xfe", b"[1, 2]"])
def test_corrupt_settings_are_not_overwritten(
    tmp_path: object,
    monkeypatch: pytest.MonkeyPatch,
    contents: bytes,
    caplog: pytest.LogCaptureFixture,
) -> None:
    import sys
    from pathlib import Path

    from PySide6.QtWidgets import QApplication

    from wm.ui import launch_splash as splash

    assert isinstance(tmp_path, Path)
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    monkeypatch.setattr(splash.autostart, "migrate_legacy_command", lambda: None)
    monkeypatch.setattr(splash.motion, "rich_motion", lambda: False)
    monkeypatch.setattr(sys, "argv", ["wm"])
    path = tmp_path / "AdaptiveWM" / "settings.json"
    path.parent.mkdir()
    path.write_bytes(contents)
    app = QApplication.instance() or QApplication([])
    widget = splash.start_launch_splash()
    assert widget is not None
    widget.finish()
    app.processEvents()
    assert path.read_bytes() == contents
    assert "跳过开场动画版本写入" in caplog.text


def test_animated_splash_fades_in_then_out(monkeypatch: pytest.MonkeyPatch) -> None:
    from PySide6.QtCore import QVariantAnimation
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication
    from shiboken6 import isValid

    from wm.ui import launch_splash as splash

    app = QApplication.instance() or QApplication([])
    app.setQuitOnLastWindowClosed(False)
    monkeypatch.setattr(splash.motion, "rich_motion", lambda: True)
    monkeypatch.setattr(splash, "transparency_enabled", lambda: True)
    widget = splash.LaunchSplash()
    assert widget._fade.state() == QVariantAnimation.State.Running
    assert widget._fade.startValue() == 0.0
    assert widget._fade.endValue() == 1.0
    widget.finish()
    QTest.qWait(350)
    assert widget._ending
    assert widget._fade.endValue() == 0.0
    QTest.qWait(400)
    assert not isValid(widget) or not widget.isVisible()


def test_reduced_transparency_skips_animation(monkeypatch: pytest.MonkeyPatch) -> None:
    from PySide6.QtCore import QVariantAnimation
    from PySide6.QtWidgets import QApplication

    from wm.ui import launch_splash as splash

    app = QApplication.instance() or QApplication([])
    monkeypatch.setattr(splash.motion, "rich_motion", lambda: True)
    monkeypatch.setattr(splash, "transparency_enabled", lambda: False)
    widget = splash.LaunchSplash()
    assert widget.isVisible()
    assert widget._fade.state() == QVariantAnimation.State.Stopped
    widget.finish()
    assert not widget.isVisible()
    app.processEvents()
