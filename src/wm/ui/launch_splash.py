"""启动时的静态品牌浮层。"""

from __future__ import annotations

import contextlib
import json
import logging
import sys
import time
from typing import Final

from PySide6.QtCore import Qt, QTimer, QVariantAnimation
from PySide6.QtGui import QKeyEvent, QMouseEvent
from PySide6.QtWidgets import QApplication, QLabel, QVBoxLayout, QWidget

from wm import __version__, autostart
from wm.settings import Settings, default_settings_path, load_settings, save_settings
from wm.ui import motion
from wm.ui.app_icon import render_app_icon
from wm.ui.theme import transparency_enabled
from wm.ui.tokens import SIZE, SPACE

logger = logging.getLogger(__name__)
_FADE_MS: Final = 300
_TIMEOUT_MS: Final = 6000
_ICON_SIZE: Final = SIZE["stack_preview_h"]


def should_show(first: bool, upgraded: bool, always: bool, autostarted: bool) -> bool:
    """开机自启优先于所有显示条件。"""
    return not autostarted and any((first, upgraded, always))


class LaunchSplash(QWidget):
    def __init__(self) -> None:
        super().__init__(
            None,
            Qt.WindowType.Tool
            | Qt.WindowType.FramelessWindowHint
            | Qt.WindowType.WindowStaysOnTopHint
            | Qt.WindowType.WindowDoesNotAcceptFocus,
        )
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        self.setAttribute(Qt.WidgetAttribute.WA_DeleteOnClose)
        self.setAccessibleName("正在启动")
        label = QLabel(self)
        label.setPixmap(render_app_icon(_ICON_SIZE))
        layout = QVBoxLayout(self)
        layout.setContentsMargins(*([SPACE["xs"]] * 4))
        layout.addWidget(label)
        self.adjustSize()
        screen = QApplication.primaryScreen()
        if screen is not None:
            self.move(screen.availableGeometry().center() - self.rect().center())
        self._animated = motion.rich_motion() and transparency_enabled()
        self._shown_at = time.monotonic()
        self._ending = False
        self._ready = False
        self._fade = QVariantAnimation(self)
        self._fade.setDuration(_FADE_MS)
        self._fade.valueChanged.connect(self.setWindowOpacity)
        self._fade.finished.connect(self._fade_finished)
        self._timeout = QTimer(self)
        self._timeout.setSingleShot(True)
        self._timeout.timeout.connect(self._timed_out)
        self.setWindowOpacity(0.0 if self._animated else 1.0)
        self.show()
        self._timeout.start(_TIMEOUT_MS)
        if self._animated:
            self._animate(0.0, 1.0)

    def _animate(self, start: float, end: float) -> None:
        self._fade.stop()
        self._fade.setStartValue(start)
        self._fade.setEndValue(end)
        self._fade.start()

    def finish(self) -> None:
        if self._ending:
            return
        if (time.monotonic() - self._shown_at) * 1000 >= _TIMEOUT_MS:
            self._timed_out()
            return
        self._ready = True
        if not self._animated:
            self.close()
        elif self._fade.state() != QVariantAnimation.State.Running:
            self._ending = True
            self._animate(self.windowOpacity(), 0.0)

    def _fade_finished(self) -> None:
        if self._ending:
            self.close()
        elif self._ready:
            self._ending = True
            self._animate(self.windowOpacity(), 0.0)

    def _timed_out(self) -> None:
        logger.warning("启动浮层超时，强制结束")
        self._fade.stop()
        self._ending = True
        if self._animated:
            self._animate(self.windowOpacity(), 0.0)
        else:
            self.close()

    def mousePressEvent(self, event: QMouseEvent) -> None:
        self.close()
        event.accept()

    def keyPressEvent(self, event: QKeyEvent) -> None:
        if event.key() == Qt.Key.Key_Escape:
            self.close()
            event.accept()
        else:
            super().keyPressEvent(event)


def _settings_writable() -> bool:
    """损坏或不可读取的设置文件不能被启动动画覆盖。"""
    try:
        data = default_settings_path().read_text(encoding="utf-8")
        if not isinstance(json.loads(data), dict):
            raise ValueError("设置文件不是 JSON 对象")
    except FileNotFoundError:
        return True
    except (OSError, UnicodeError, ValueError):
        logger.warning("设置文件无法读取或解析，跳过开场动画版本写入", exc_info=True)
        return False
    return True


def start_launch_splash() -> LaunchSplash | None:
    autostart.migrate_legacy_command()
    writable = _settings_writable()
    settings = load_settings() if writable else Settings()
    previous = settings.launch_animation_version
    if not should_show(
        not previous,
        bool(previous and previous != __version__),
        settings.launch_animation_always,
        autostart.AUTOSTART_ARGUMENT in sys.argv[1:],
    ):
        return None
    splash = LaunchSplash()
    settings.launch_animation_version = __version__
    if writable:
        try:
            save_settings(settings)
        except OSError:
            logger.warning("保存开场动画版本失败", exc_info=True)
    QApplication.processEvents()
    return splash


def finish_launch_splash(splash: LaunchSplash | None) -> None:
    if splash is not None:
        with contextlib.suppress(RuntimeError):
            splash.finish()
