"""系统托盘图标与右键菜单模块。

负责在 Windows 通知区域常驻托盘图标，提供一键适配当前窗口、暂停/恢复、
打开配置库（阶段 1 置灰）、设置（阶段 1 置灰）与退出等入口。

注意：点击托盘图标时 Windows 会先把焦点切换到任务栏（``Shell_TrayWnd``）或溢出面板，
因此本模块在菜单弹出前通过 ``wm.winapi`` 的前台窗口查询与 Z-order 枚举回退机制
捕获最近一个可见业务窗口的 ``hwnd``，零轮询且避免重复封装 Win32 API。
"""

from __future__ import annotations

import logging
import sys
from collections.abc import Callable
from typing import Final

from PySide6.QtCore import QObject, QRectF, Qt, Signal
from PySide6.QtGui import QAction, QColor, QIcon, QPainter, QPen, QPixmap
from PySide6.QtWidgets import QMenu, QSystemTrayIcon

from wm import winapi

logger = logging.getLogger(__name__)

# 托盘默认提示文案与菜单文案常量
DEFAULT_TOOLTIP: Final[str] = "自适应窗口管理器"
PAUSED_TOOLTIP: Final[str] = "自适应窗口管理器（已暂停）"

MENU_TEXT_FIT: Final[str] = "一键适配当前窗口"
MENU_TEXT_PAUSE: Final[str] = "暂停"
MENU_TEXT_RESUME: Final[str] = "恢复"
MENU_TEXT_LIBRARY: Final[str] = "已记住的尺寸…"
MENU_TEXT_SETTINGS: Final[str] = "设置与状态…"
MENU_TEXT_QUIT: Final[str] = "退出"

# 托盘图标多尺寸列表，保证在 100%/125%/150%/200% DPI 下均清晰锐利
_ICON_SIZES: Final[tuple[int, ...]] = (16, 24, 32, 64)

TargetWindowFinder = Callable[[], int | None]


def _capture_target_window_hwnd() -> int | None:
    """捕获托盘菜单弹出前最近一次活动的目标窗口句柄（零轮询）。

    优先调用 ``wm.winapi.get_foreground_window()``；若焦点已被任务栏、托盘溢出面板
    或本进程抢走（返回 ``None``），则回退遍历 ``wm.winapi.list_visible_windows()``，
    依次跳过最小化、置顶（``WS_EX_TOPMOST``）与不可激活浮层（``WS_EX_NOACTIVATE``）窗口，
    返回 Z-order 最靠前的首个合格业务窗口句柄。
    """
    if sys.platform != "win32":
        return None

    fg = winapi.get_foreground_window()
    if fg is not None:
        return fg.hwnd

    for win in winapi.list_visible_windows():
        if (
            winapi.is_window_minimized(win.hwnd)
            or winapi.is_window_topmost(win.hwnd)
            or winapi.is_window_noactivate(win.hwnd)
        ):
            continue
        return win.hwnd
    return None


def create_tray_icon(*, paused: bool = False) -> QIcon:
    """使用 ``QPainter`` 动态绘制托盘图标，不依赖任何外部图片文件。

    绘制包含外框与内部“内容适配窗口”示意的矢量风格图标，生成多尺寸位图以适配高 DPI；
    暂停状态使用灰度配色并叠加双竖线暂停徽标，便于在通知区域一眼区分状态。

    Args:
        paused: ``False`` 绘制正常启用图标（蓝白主题），``True`` 绘制暂停灰色图标。

    Returns:
        包含多档像素尺寸的 ``QIcon`` 对象。
    """
    icon = QIcon()
    bg_color = QColor("#7A7A7A") if paused else QColor("#0078D4")
    border_color = QColor("#555555") if paused else QColor("#005A9E")
    inner_fill = QColor("#E2E2E2") if paused else QColor("#FFFFFF")
    accent_color = QColor("#B0B0B0") if paused else QColor("#7CC4FA")

    for size in _ICON_SIZES:
        pixmap = QPixmap(size, size)
        pixmap.fill(Qt.GlobalColor.transparent)

        painter = QPainter(pixmap)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)

        margin = max(1.0, size * 0.08)
        radius = max(2.0, size * 0.18)
        outer = QRectF(margin, margin, size - 2 * margin, size - 2 * margin)

        # 外层圆角窗口底板
        painter.setPen(QPen(border_color, max(1.0, size * 0.06)))
        painter.setBrush(bg_color)
        painter.drawRoundedRect(outer, radius, radius)

        # 内部“适配后内容区”示意矩形
        inner_left = outer.left() + outer.width() * 0.16
        inner_top = outer.top() + outer.height() * 0.28
        inner_w = outer.width() * 0.68
        inner_h = outer.height() * 0.54
        inner_rect = QRectF(inner_left, inner_top, inner_w, inner_h)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(inner_fill)
        painter.drawRoundedRect(inner_rect, max(1.0, radius * 0.4), max(1.0, radius * 0.4))

        # 内部右下角缩放指示块或暂停双竖条
        if paused:
            bar_w = max(1.5, size * 0.10)
            bar_h = max(4.0, size * 0.34)
            gap = max(1.5, size * 0.08)
            start_x = inner_rect.center().x() - bar_w - gap * 0.5
            start_y = inner_rect.center().y() - bar_h * 0.5
            painter.setBrush(border_color)
            painter.drawRoundedRect(QRectF(start_x, start_y, bar_w, bar_h), 0.8, 0.8)
            painter.drawRoundedRect(QRectF(start_x + bar_w + gap, start_y, bar_w, bar_h), 0.8, 0.8)
        else:
            # 顶部标题栏横条点缀 + 右下角目标尺寸高亮块
            bar_h = max(1.2, outer.height() * 0.09)
            painter.setBrush(accent_color)
            painter.drawRoundedRect(
                QRectF(
                    inner_left,
                    outer.top() + outer.height() * 0.12,
                    inner_w * 0.55,
                    bar_h,
                ),
                0.8,
                0.8,
            )
            fit_w = inner_w * 0.52
            fit_h = inner_h * 0.56
            painter.drawRoundedRect(
                QRectF(
                    inner_rect.left() + inner_w * 0.08,
                    inner_rect.top() + inner_h * 0.14,
                    fit_w,
                    fit_h,
                ),
                max(0.8, radius * 0.25),
                max(0.8, radius * 0.25),
            )

        painter.end()
        icon.addPixmap(pixmap)

    return icon


class TrayController(QObject):
    """系统托盘图标与右键菜单控制器。

    封装 ``QSystemTrayIcon`` 与中文右键菜单，在菜单弹出前自动捕获最近目标窗口句柄，
    供应用入口（``wm.app``）通过 Qt 信号与热键管理、窗口适配逻辑对接。

    使用提示：上层创建 ``QApplication`` 后应设置
    ``app.setQuitOnLastWindowClosed(False)``，以免无主窗口时应用自动退出。

    Signals:
        fit_requested (int): 点击“一键适配当前窗口”时发射，参数为菜单弹出前捕获的
            目标窗口 ``hwnd``；若未能找到合法目标窗口则为 ``0``。
        pause_toggled (bool): 点击“暂停 / 恢复”后发射，参数为切换后的暂停状态
            （``True`` 表示已暂停，``False`` 表示已恢复）。
        quit_requested (): 点击“退出”时发射。
    """

    fit_requested = Signal(int)
    pause_toggled = Signal(bool)
    quit_requested = Signal()
    settings_requested = Signal()

    def __init__(
        self,
        parent: QObject | None = None,
        *,
        tooltip: str = DEFAULT_TOOLTIP,
        paused_tooltip: str = PAUSED_TOOLTIP,
        target_window_finder: TargetWindowFinder | None = None,
    ) -> None:
        """初始化托盘图标、动态图标资源与右键菜单。

        Args:
            parent: 可选的父级 ``QObject``。
            tooltip: 正常状态下的托盘悬停提示文案。
            paused_tooltip: 暂停状态下的托盘悬停提示文案。
            target_window_finder: 可选的目标窗口捕获函数（供单元测试注入 mock），
                默认使用本模块的轻量 Win32 Z-order 捕获函数。
        """
        super().__init__(parent)
        self._tooltip = tooltip
        self._paused_tooltip = paused_tooltip
        self._target_window_finder: TargetWindowFinder = (
            target_window_finder or _capture_target_window_hwnd
        )
        self._paused: bool = False
        self._last_target_hwnd: int | None = None
        self._captured_before_menu: bool = False

        # 预生成正常与暂停两套动态矢量图标，切换状态时零开销
        self._active_icon = create_tray_icon(paused=False)
        self._paused_icon = create_tray_icon(paused=True)

        self._menu = QMenu()
        self._fit_action = QAction(MENU_TEXT_FIT, self._menu)
        self._pause_action = QAction(MENU_TEXT_PAUSE, self._menu)
        self._library_action = QAction(MENU_TEXT_LIBRARY, self._menu)
        self._settings_action = QAction(MENU_TEXT_SETTINGS, self._menu)
        self._quit_action = QAction(MENU_TEXT_QUIT, self._menu)

        # “配置库”和“设置”共用同一个面板（面板里有“已记住的尺寸”页）

        self._menu.addAction(self._fit_action)
        self._menu.addAction(self._pause_action)
        self._menu.addSeparator()
        self._menu.addAction(self._library_action)
        self._menu.addAction(self._settings_action)
        self._menu.addSeparator()
        self._menu.addAction(self._quit_action)

        self._tray_icon = QSystemTrayIcon(self._active_icon, self)
        self._tray_icon.setToolTip(self._tooltip)
        self._tray_icon.setContextMenu(self._menu)

        # 绑定信号：在右键激活与菜单即将弹出前捕获目标窗口，确保零轮询
        self._tray_icon.activated.connect(self._on_tray_activated)
        self._menu.aboutToShow.connect(self._on_menu_about_to_show)
        self._menu.aboutToHide.connect(self._on_menu_about_to_hide)
        self._fit_action.triggered.connect(self._on_fit_triggered)
        self._pause_action.triggered.connect(self._on_pause_triggered)
        self._quit_action.triggered.connect(self._on_quit_triggered)
        self._library_action.triggered.connect(self.settings_requested)
        self._settings_action.triggered.connect(self.settings_requested)

    @property
    def paused(self) -> bool:
        """返回当前托盘所反映的暂停状态。"""
        return self._paused

    @property
    def last_target_hwnd(self) -> int | None:
        """返回最近一次在菜单弹出前捕获的目标窗口句柄（未捕获时为 ``None``）。"""
        return self._last_target_hwnd

    @property
    def tray_icon(self) -> QSystemTrayIcon:
        """底层 ``QSystemTrayIcon`` 实例。"""
        return self._tray_icon

    @property
    def menu(self) -> QMenu:
        """托盘右键 ``QMenu`` 实例。"""
        return self._menu

    @property
    def fit_action(self) -> QAction:
        """“一键适配当前窗口”菜单项。"""
        return self._fit_action

    @property
    def pause_action(self) -> QAction:
        """“暂停 / 恢复”菜单项。"""
        return self._pause_action

    @property
    def library_action(self) -> QAction:
        """“打开配置库”菜单项（阶段 1 默认禁用）。"""
        return self._library_action

    @property
    def settings_action(self) -> QAction:
        """“设置”菜单项（阶段 1 默认禁用）。"""
        return self._settings_action

    @property
    def quit_action(self) -> QAction:
        """“退出”菜单项。"""
        return self._quit_action

    def show(self) -> None:
        """在系统通知区域显示托盘图标。"""
        self._tray_icon.show()

    def hide(self) -> None:
        """隐藏托盘图标。"""
        self._tray_icon.hide()

    def show_message(
        self,
        title: str,
        message: str,
        duration_ms: int = 3000,
    ) -> None:
        """通过托盘弹出系统通知气泡（例如快捷键被占用提示或操作反馈）。

        Args:
            title: 通知标题。
            message: 通知正文。
            duration_ms: 显示时长，单位：毫秒。
        """
        self._tray_icon.showMessage(
            title,
            message,
            QSystemTrayIcon.MessageIcon.Information,
            duration_ms,
        )

    def set_paused(self, paused: bool) -> None:
        """同步更新托盘暂停状态、菜单文案、图标样式与悬停提示。

        本方法用于外部状态同步，不会重复发射 ``pause_toggled`` 信号，避免信号回环。

        Args:
            paused: ``True`` 切换为灰色暂停图标与“恢复”文案；``False`` 恢复正常图标与“暂停”文案。
        """
        new_state = bool(paused)
        self._paused = new_state
        if new_state:
            self._pause_action.setText(MENU_TEXT_RESUME)
            self._tray_icon.setIcon(self._paused_icon)
            self._tray_icon.setToolTip(self._paused_tooltip)
        else:
            self._pause_action.setText(MENU_TEXT_PAUSE)
            self._tray_icon.setIcon(self._active_icon)
            self._tray_icon.setToolTip(self._tooltip)

    def _capture_target_window(self) -> int | None:
        """调用捕获函数记录当前最近目标窗口句柄。"""
        try:
            hwnd = self._target_window_finder()
        except Exception:
            logger.exception("捕获托盘菜单弹出前的目标窗口失败")
            hwnd = None
        self._last_target_hwnd = hwnd if hwnd and hwnd > 0 else None
        return self._last_target_hwnd

    def _on_tray_activated(self, reason: QSystemTrayIcon.ActivationReason) -> None:
        """在右键激活托盘图标瞬间提前捕获目标窗口句柄。"""
        if reason == QSystemTrayIcon.ActivationReason.DoubleClick:
            self.settings_requested.emit()
            return
        if reason == QSystemTrayIcon.ActivationReason.Context and not self._menu.isVisible():
            self._capture_target_window()
            self._captured_before_menu = True

    def _on_menu_about_to_show(self) -> None:
        """右键菜单弹出前确保已捕获目标窗口句柄。"""
        if self._captured_before_menu:
            self._captured_before_menu = False
            if self._last_target_hwnd is not None:
                return
        self._capture_target_window()

    def _on_menu_about_to_hide(self) -> None:
        """菜单关闭时复位捕获标记，避免信号时序差异留下过期状态。"""
        self._captured_before_menu = False

    def _on_fit_triggered(self) -> None:
        """响应“一键适配当前窗口”点击，将先前捕获的目标窗口句柄传出。"""
        hwnd = self._last_target_hwnd
        if hwnd is None:
            hwnd = self._capture_target_window()
        self.fit_requested.emit(hwnd if hwnd is not None else 0)

    def _on_pause_triggered(self) -> None:
        """响应“暂停 / 恢复”点击，切换状态并通知上层。"""
        self.set_paused(not self._paused)
        self.pause_toggled.emit(self._paused)

    def _on_quit_triggered(self) -> None:
        """响应“退出”点击。"""
        self.quit_requested.emit()


def _describe_hwnd_for_selftest(hwnd: int) -> str:
    """自测入口辅助：通过 ``wm.winapi.get_window_info`` 读取窗口信息便于终端核对。"""
    if sys.platform != "win32" or hwnd <= 0:
        return f"hwnd={hwnd}"
    try:
        info = winapi.get_window_info(hwnd)
    except (OSError, ValueError):
        return f"hwnd=0x{hwnd:X}"
    return (
        f"hwnd=0x{info.hwnd:X} process={info.process_name!r} "
        f"class={info.class_name!r} title={info.title!r}"
    )


def _run_self_test() -> int:
    """最小可运行托盘 + 全局热键自测入口，便于执行任务 03 手动测试清单。"""
    from PySide6.QtWidgets import QApplication

    from wm.hotkey import DEFAULT_HOTKEYS, HotkeyManager

    winapi.enable_dpi_awareness()
    app = QApplication(sys.argv)
    app.setQuitOnLastWindowClosed(False)

    hotkeys = HotkeyManager(app)
    tray = TrayController()

    def _make_cb(action_name: str, combo_str: str) -> Callable[[], None]:
        def _cb() -> None:
            target = _capture_target_window_hwnd() or 0
            print(
                f"[热键触发] {action_name} ({combo_str}) -> {_describe_hwnd_for_selftest(target)}",
                flush=True,
            )

        return _cb

    failed: list[str] = []
    for name, combo in DEFAULT_HOTKEYS.items():
        ok = hotkeys.register(name, combo, _make_cb(name, combo))
        status = "成功" if ok else "失败（可能被占用）"
        print(f"[热键注册] {name}: {combo} -> {status}", flush=True)
        if not ok:
            failed.append(f"{name} ({combo})")

    def _on_fit(hwnd: int) -> None:
        print(
            f"[托盘一键适配] 目标窗口: {_describe_hwnd_for_selftest(hwnd)}",
            flush=True,
        )

    def _on_pause(paused: bool) -> None:
        hotkeys.set_paused(paused)
        print(f"[状态切换] {'已暂停' if paused else '已恢复'}", flush=True)

    def _on_quit() -> None:
        print("[退出] 正在注销热键并退出托盘...", flush=True)
        hotkeys.unregister_all()
        tray.hide()
        app.quit()

    tray.fit_requested.connect(_on_fit)
    tray.pause_toggled.connect(_on_pause)
    tray.quit_requested.connect(_on_quit)
    tray.show()

    if failed:
        tray.show_message("快捷键占用提示", f"以下快捷键注册失败: {', '.join(failed)}")

    print("托盘已启动（右键托盘图标测试菜单，或按默认快捷键测试；点“退出”结束）。", flush=True)
    try:
        return int(app.exec())
    finally:
        hotkeys.unregister_all()


if __name__ == "__main__":
    raise SystemExit(_run_self_test())
