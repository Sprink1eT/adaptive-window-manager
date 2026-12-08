"""托盘右键菜单的 Fluent 化：无边框透明圆角、带图标，并跟随主题。

对外函数：

- ``menu_icon(name)``：按当前主题文字色渲染一个菜单图标（16 px，高分屏自动选清晰档）。
- ``set_action_icon(action, name)``：给菜单项配图标，并记住图标名，主题切换时自动换色。
- ``style_menu(menu)``：让一个 ``QMenu`` 变成 Win11 风格（圆角由全局样式表 ``QMenu`` 规则绘制）。
- ``gallery_screens()``：图库用的离线渲染（见 ``wm.ui.gallery_screens``）。

为什么必须同时设置 ``FramelessWindowHint | NoDropShadowWindowHint``
与 ``WA_TranslucentBackground``：
Qt 在 Win11 上若保留系统弹窗阴影（``NoDropShadowWindowHint=False``）或缺少 ``FramelessWindowHint``，
``WA_TranslucentBackground`` 透出的圆角外侧会被系统原生阴影/非客户区底框填成黑色直角矩形。
因此必须关闭原生阴影并启用无边框透明背景，让样式表 ``QMenu`` 的 ``border-radius`` 干净生效，
并在 Win11 上同步请求 DWM 圆角属性作为兜底。
"""

from __future__ import annotations

import sys
from collections.abc import Callable

from PySide6.QtCore import QEvent, QObject, QPointF, QRectF, Qt
from PySide6.QtGui import QAction, QColor, QIcon, QKeySequence, QPainter, QPaintEvent, QPixmap
from PySide6.QtWidgets import QMenu, QWidget

from wm.ui import effects, icons
from wm.ui.theme import Theme, flatten
from wm.ui.theme_manager import current_theme, theme_manager
from wm.ui.tokens import RADIUS, SIZE, SPACE

# 菜单项上记录图标名的动态属性；主题切换时据此重新上色
ICON_PROPERTY = "awmIcon"
_STYLED_FLAG = "awmMenuStyled"

# Win11 DWM 圆角属性常量（DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2）
_DWMWA_WINDOW_CORNER_PREFERENCE = 33
_DWMWCP_ROUND = 2


def _menu_icon_color(theme: Theme) -> str:
    """菜单图标用主文字色，压平到不透明（图标渲染不吃半透明色）。"""
    return flatten(theme.p.text, flatten(theme.p.flyout, theme.p.window))


def menu_icon(name: str, theme: Theme | None = None) -> QIcon:
    """渲染一个菜单图标（16 px）。"""
    t = theme or current_theme()
    return icons.icon(name, _menu_icon_color(t), SIZE["icon"])


def set_action_icon(action: QAction, name: str) -> None:
    """给菜单项设置图标并记住名字（之后主题切换会自动换色）。"""
    action.setProperty(ICON_PROPERTY, name)
    action.setIcon(menu_icon(name))


def _refresh_icons(menu: QMenu, theme: Theme) -> None:
    for action in menu.actions():
        name = action.property(ICON_PROPERTY)
        if isinstance(name, str) and name:
            action.setIcon(menu_icon(name, theme))


def _set_dwm_round_corner(hwnd: int) -> bool:
    """请求 Win11 系统窗口圆角属性（仅在 Win32 调用，失败静默返回 False）。"""
    import ctypes
    from ctypes import wintypes

    windll = getattr(ctypes, "windll", None)
    if windll is None:
        return False
    try:
        data = ctypes.c_int(_DWMWCP_ROUND)
        result = windll.dwmapi.DwmSetWindowAttribute(
            wintypes.HWND(hwnd),
            wintypes.DWORD(_DWMWA_WINDOW_CORNER_PREFERENCE),
            ctypes.byref(data),
            ctypes.sizeof(data),
        )
        return bool(result == 0)
    except Exception:
        return False


def _apply_dwm_round_corner(menu: QMenu) -> bool:
    """在 Win11 上为已创建原生窗口句柄的菜单同步设置 DWM 圆角属性。"""
    if sys.platform != "win32" or not effects.mica_supported():
        return False
    if not menu.testAttribute(Qt.WidgetAttribute.WA_WState_Created):
        return False
    try:
        hwnd = int(menu.winId())
    except Exception:
        return False
    return hwnd > 0 and _set_dwm_round_corner(hwnd)


class _MenuIconWatcher(QObject):
    """主题变化时给菜单项重新上色，并在菜单创建/显示时补设 Win11 DWM 圆角；生命周期跟随菜单。"""

    def __init__(self, menu: QMenu) -> None:
        super().__init__(menu)
        self._menu = menu
        theme_manager().changed.connect(self.on_changed)
        menu.installEventFilter(self)

    def on_changed(self, theme: object) -> None:
        if isinstance(theme, Theme):
            _refresh_icons(self._menu, theme)

    def eventFilter(self, watched: QObject, event: QEvent) -> bool:  # noqa: N802
        if watched is self._menu and event.type() in (
            QEvent.Type.Show,
            QEvent.Type.WinIdChange,
        ):
            _apply_dwm_round_corner(self._menu)
        return False


def style_menu(menu: QMenu) -> None:
    """把 ``menu`` 变成 Fluent 风格：无边框去系统阴影 + 透明背景（圆角生效）+ 图标随主题。

    重复调用安全。菜单项的图标请用 ``set_action_icon`` 设置。
    """
    if menu.property(_STYLED_FLAG):
        _refresh_icons(menu, current_theme())
        return
    menu.setProperty(_STYLED_FLAG, True)
    # 同时设置 FramelessWindowHint 与 NoDropShadowWindowHint，消除 Win11 透明圆角外围的黑框
    menu.setWindowFlags(
        menu.windowFlags()
        | Qt.WindowType.FramelessWindowHint
        | Qt.WindowType.NoDropShadowWindowHint
    )
    menu.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
    menu.setSeparatorsCollapsible(True)

    # 监听器是菜单的子对象，连接的是它的方法：菜单销毁时 Qt 自动断开
    # （连接普通函数 / lambda 不会自动断开，会一直持有菜单并在销毁后回调）
    _MenuIconWatcher(menu)
    _apply_dwm_round_corner(menu)
    _refresh_icons(menu, current_theme())


# --------------------------------------------------------------------------- 图库


class _MenuShot(QWidget):
    """把离线渲染好的菜单位图摆在窗口底色上，附带一点留白（模拟菜单浮在桌面上）。"""

    def __init__(self, shot: QPixmap, theme: Theme) -> None:
        super().__init__()
        self._shot = shot
        self._theme = theme
        pad = SPACE["xxl"]
        dpr = shot.devicePixelRatio()
        self._pad = pad
        self.resize(round(shot.width() / dpr) + 2 * pad, round(shot.height() / dpr) + 2 * pad)

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.fillRect(self.rect(), QColor(self._theme.p.window))
        # 近似系统阴影：菜单下方偏移的一层柔和阴影
        from wm.ui.widgets.flyout import paint_shadow

        dpr = self._shot.devicePixelRatio()
        w, h = self._shot.width() / dpr, self._shot.height() / dpr
        rect = QRectF(self._pad, self._pad, w, h)
        blur, dy, strength = 20, 4.0, 0.55
        paint_shadow(
            painter, rect, float(RADIUS["flyout"]), blur, dy, self._theme.p.shadow, strength
        )
        painter.drawPixmap(QPointF(self._pad, self._pad), self._shot)
        painter.end()


def _build_sample_menu() -> QMenu:
    """按托盘菜单的结构搭一个假菜单（文案与 ``wm.tray`` 的 ``MENU_TEXT_*`` 保持一致）。

    这里不直接 import ``wm.tray``：它依赖 ``wm.winapi``，在 Linux 图库环境里无法导入。
    """
    menu = QMenu()
    style_menu(menu)
    # (文字, 图标, 快捷键提示, 是否只读)；None = 分隔线。分组与 TrayController 一致
    rows: list[tuple[str, str, str, bool] | None] = [
        ("当前窗口：notepad", "info", "", True),
        None,
        ("一键适配当前窗口", "resize", "Ctrl+Alt+F", False),
        ("排布当前桌面", "layers", "Ctrl+Alt+L", False),
        ("撤销上一步", "undo", "Ctrl+Alt+Z", False),
        ("暂停", "pause", "", False),
        None,
        ("已记住的尺寸…", "library", "", False),
        ("设置与状态…", "settings", "", False),
        ("重新查看引导", "sparkle", "", False),
        None,
        ("退出", "power", "", False),
    ]
    for row in rows:
        if row is None:
            menu.addSeparator()
            continue
        text, icon_name, hint, readonly = row
        action = menu.addAction(text)
        set_action_icon(action, icon_name)
        action.setEnabled(not readonly)
        if hint:
            action.setShortcutContext(Qt.ShortcutContext.WidgetShortcut)
            action.setShortcut(QKeySequence(hint))
    return menu


def _render_menu(menu: QMenu) -> QPixmap:
    """把菜单离线渲染成位图。

    优先 ``menu.grab()``（不需要真正弹出）；``QMenu`` 没显示过时尺寸可能是默认值，
    所以先 ``ensurePolished`` 并按 ``sizeHint`` 定尺寸。
    """
    menu.ensurePolished()
    menu.resize(menu.sizeHint())
    return menu.grab()


def _make_gallery_widget() -> QWidget:
    menu = _build_sample_menu()
    shot = _render_menu(menu)
    widget = _MenuShot(shot, current_theme())
    widget._keepalive = menu  # type: ignore[attr-defined]  # 保持引用，避免菜单提前销毁
    return widget


def gallery_screens() -> dict[str, Callable[[], QWidget]]:
    """图库注册：``{"tray-menu": 渲染器}``。"""
    return {"tray-menu": _make_gallery_widget}


__all__ = ["ICON_PROPERTY", "gallery_screens", "menu_icon", "set_action_icon", "style_menu"]
