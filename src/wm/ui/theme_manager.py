"""主题管理器：全应用唯一的“当前主题”持有者。

职责：

1. 持有当前 ``Theme``，系统切换亮 / 暗、强调色时更新，并发出 ``changed`` 信号通知组件。
2. ``install(app)``：给整个 ``QApplication`` 设置基础样式（Fusion）、字体、调色板和全局样式表。
   用 Fusion 而不是系统原生样式，是因为各 Windows 版本的原生样式差异很大，
   Fusion + 我们自己的样式表才能在 Win10 / Win11、亮 / 暗下得到完全一致的外观。
3. ``set_override``：图库脚本 / 测试里强制指定亮暗和强调色。

所有组件都通过 ``theme_manager().theme`` 读颜色，并连接 ``changed`` 信号重绘 / 重设图标。
"""

from __future__ import annotations

import logging

from PySide6.QtCore import QObject, Signal
from PySide6.QtGui import QColor, QFont, QGuiApplication, QPalette
from PySide6.QtWidgets import QApplication

from wm.ui import qss
from wm.ui.theme import Theme, flatten, is_dark_mode, read_accent_color
from wm.ui.tokens import FONT_FAMILIES, TYPE

logger = logging.getLogger(__name__)


def base_font() -> QFont:
    """应用基础字体：Segoe UI Variable → 微软雅黑 UI → 系统回退，正文 14 px。"""
    font = QFont()
    font.setFamilies(list(FONT_FAMILIES))
    font.setPixelSize(TYPE["body"].size)
    font.setStyleStrategy(QFont.StyleStrategy.PreferAntialias)
    return font


def build_qpalette(theme: Theme) -> QPalette:
    """让没被样式表覆盖到的原生部件（对话框图标、文本选区等）也和主题一致。"""
    p, a = theme.p, theme.accent
    window = QColor(flatten(p.window, p.window))
    text = QColor(flatten(p.text, p.window))
    base = QColor(flatten(p.control, p.window))
    pal = QPalette()
    roles = {
        QPalette.ColorRole.Window: window,
        QPalette.ColorRole.WindowText: text,
        QPalette.ColorRole.Base: base,
        QPalette.ColorRole.AlternateBase: window,
        QPalette.ColorRole.Text: text,
        QPalette.ColorRole.Button: base,
        QPalette.ColorRole.ButtonText: text,
        QPalette.ColorRole.ToolTipBase: QColor(flatten(p.flyout, p.window)),
        QPalette.ColorRole.ToolTipText: text,
        QPalette.ColorRole.Highlight: QColor(a.fill),
        QPalette.ColorRole.HighlightedText: QColor(a.on_fill),
        QPalette.ColorRole.PlaceholderText: QColor(flatten(p.text_tertiary, p.window)),
        QPalette.ColorRole.Link: QColor(a.text),
    }
    for role, color in roles.items():
        pal.setColor(role, color)
    pal.setColor(
        QPalette.ColorGroup.Disabled,
        QPalette.ColorRole.Text,
        QColor(flatten(p.text_disabled, p.window)),
    )
    return pal


class ThemeManager(QObject):
    """见模块文档。信号 ``changed(Theme)`` 在主线程发出。"""

    changed = Signal(object)

    def __init__(self) -> None:
        super().__init__()
        self._override_dark: bool | None = None
        self._override_accent: str | None = None
        self._app: QApplication | None = None
        self._theme = self._read_theme()

    # -- 读取 ---------------------------------------------------------------

    @property
    def theme(self) -> Theme:
        return self._theme

    def _read_theme(self) -> Theme:
        try:
            dark = self._override_dark if self._override_dark is not None else is_dark_mode()
            accent = self._override_accent or read_accent_color()
        except Exception:  # 配色失败绝不能让界面起不来
            logger.debug("读取系统主题失败，使用亮色默认主题", exc_info=True)
            dark, accent = False, "#0078D4"
        return Theme.build(dark, accent)

    # -- 更新 ---------------------------------------------------------------

    def refresh(self) -> bool:
        """重新读取系统设置；有变化时更新样式表并发出 ``changed``，返回是否有变化。"""
        new = self._read_theme()
        if new == self._theme:
            return False
        self._theme = new
        self._apply()
        self.changed.emit(new)
        return True

    def set_override(self, *, dark: bool | None = None, accent: str | None = None) -> None:
        """强制指定亮暗 / 强调色（``None`` 表示跟随系统）；图库与测试使用。"""
        self._override_dark = dark
        self._override_accent = accent
        self._theme = self._read_theme()
        self._apply()
        self.changed.emit(self._theme)

    def install(self, app: QApplication) -> None:
        """给应用安装基础样式 / 字体 / 样式表，并开始监听系统主题变化。"""
        self._app = app
        app.setStyle("Fusion")
        app.setFont(base_font())
        self._theme = self._read_theme()
        self._apply()
        hints = QGuiApplication.styleHints()
        scheme_changed = getattr(hints, "colorSchemeChanged", None)
        if scheme_changed is not None:
            scheme_changed.connect(lambda *_: self.refresh())
        # 强调色变化时 Windows 会通知调色板更新，顺带刷新
        app.paletteChanged.connect(lambda *_: self.refresh())

    def _apply(self) -> None:
        app = self._app or QApplication.instance()
        if not isinstance(app, QApplication):
            return
        app.setPalette(build_qpalette(self._theme))
        app.setStyleSheet(qss.build_stylesheet(self._theme))


_manager: ThemeManager | None = None


def theme_manager() -> ThemeManager:
    """全局单例（第一次调用时创建；调用前必须已有 ``QGuiApplication``）。"""
    global _manager
    if _manager is None:
        _manager = ThemeManager()
    return _manager


def current_theme() -> Theme:
    """当前主题的快捷方式。"""
    return theme_manager().theme


def ensure_installed(app: QApplication) -> ThemeManager:
    """程序入口调用：安装主题（重复调用安全）。"""
    mgr = theme_manager()
    if mgr._app is not app:  # noqa: SLF001 - 同包内部协作
        mgr.install(app)
    return mgr


__all__ = [
    "ThemeManager",
    "base_font",
    "build_qpalette",
    "current_theme",
    "ensure_installed",
    "theme_manager",
]
