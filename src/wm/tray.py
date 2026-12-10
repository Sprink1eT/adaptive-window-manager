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

from PySide6.QtCore import QObject, QRect, QSize, Qt, QTimer, Signal
from PySide6.QtGui import (
    QAction,
    QGuiApplication,
    QIcon,
    QIconEngine,
    QKeySequence,
    QPainter,
    QPixmap,
)
from PySide6.QtWidgets import QMenu, QSystemTrayIcon

from wm import winapi
from wm.settings import DEFAULT_HOTKEYS, load_settings
from wm.ui import notify
from wm.ui.app_icon import render_app_icon
from wm.ui.tray_menu import set_action_icon, style_menu

logger = logging.getLogger(__name__)

# 托盘默认提示文案与菜单文案常量
# 无统一通知渲染器时的系统气泡图标：错误 / 警告各用系统对应图标，其余（成功、信息）用普通信息图标。
_BALLOON_ICONS: Final[dict[notify.Kind, QSystemTrayIcon.MessageIcon]] = {
    notify.Kind.ERROR: QSystemTrayIcon.MessageIcon.Critical,
    notify.Kind.WARNING: QSystemTrayIcon.MessageIcon.Warning,
}

DEFAULT_TOOLTIP: Final[str] = "自适应窗口管理器"
PAUSED_TOOLTIP: Final[str] = "自适应窗口管理器（已暂停）"

MENU_TEXT_FIT: Final[str] = "一键适配当前窗口"
MENU_TEXT_ARRANGE: Final[str] = "排布当前桌面"
MENU_TEXT_UNDO: Final[str] = "撤销上一步"
MENU_TEXT_TARGET_PREFIX: Final[str] = "当前窗口：{name}"
MENU_TEXT_TARGET_NONE: Final[str] = "未检测到目标窗口"
MENU_TEXT_PAUSE: Final[str] = "暂停"
MENU_TEXT_RESUME: Final[str] = "恢复"
MENU_TEXT_LIBRARY: Final[str] = "已记住的尺寸…"
MENU_TEXT_SETTINGS: Final[str] = "设置与状态…"
MENU_TEXT_ONBOARDING: Final[str] = "重新查看引导"
MENU_TEXT_QUIT: Final[str] = "退出"
MENU_TEXT_CAPSULE_SHOW: Final[str] = "显示边缘条"
MENU_TEXT_CAPSULE_HIDE: Final[str] = "隐藏边缘条"

# Windows 通知区小图标的逻辑边长（100% 缩放下的 SM_CXSMICON），实际槽位是它乘当前缩放。
TRAY_LOGICAL_ICON_SIZE: Final[int] = 16
# 改缩放后延迟这么久再重设图标：切换瞬间 Qt 仍按旧的系统度量取位图，立即重设拿不到新尺寸。
ICON_REFRESH_DELAY_MS: Final[int] = 800

TargetWindowFinder = Callable[[], int | None]
TargetWindowNamer = Callable[[int], str]

_TARGET_NAME_MAX: Final[int] = 20


def _describe_target_window(hwnd: int) -> str:
    """把句柄翻译成菜单里展示的简短名称（进程名优先，其次标题，查不到返回空串）。"""
    if sys.platform != "win32":
        return ""
    for win in winapi.list_visible_windows():
        if win.hwnd != hwnd:
            continue
        proc = win.process_name.strip()
        if proc:
            return proc[:-4] if proc.lower().endswith(".exe") and len(proc) > 4 else proc
        title = win.title.strip()
        if len(title) > _TARGET_NAME_MAX:
            return f"{title[:_TARGET_NAME_MAX]}…"
        return title
    return ""


def _load_hotkey_hints() -> dict[str, str]:
    """读取当前生效的快捷键，供菜单右侧展示；读不到设置文件时退回默认值。"""
    try:
        return dict(load_settings().hotkeys)
    except Exception:
        logger.exception("读取快捷键设置失败，菜单提示改用默认值")
        return dict(DEFAULT_HOTKEYS)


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


class _TrayIconEngine(QIconEngine):
    """托盘专用图标引擎：始终按通知区槽位的物理边长渲染。

    Qt 的托盘路径向图标请求的是 ``scaledPixmap(SM_CXSMICON, scale=当前缩放)``，也就是把槽位的
    物理边长再乘一次缩放（125% 要 25 px、150% 要 36 px），Shell 收到后又要缩回 20 px / 24 px 的
    槽位，图标因此发虚；改缩放后 Qt 手上的 ``SM_CXSMICON`` 还会滞后。所以这里不按请求尺寸渲染，
    一律按 ``16 × 当前缩放`` 出图，并让位图的逻辑尺寸仍等于 Qt 请求的边长（靠 devicePixelRatio
    折算），这样 Qt 不会再缩放一次，交给 Shell 的位图正好与槽位 1:1 对应。
    """

    def __init__(self, paused: bool = False) -> None:
        super().__init__()
        self._paused = paused

    def _slot_pixmap(self, requested: QSize) -> QPixmap:
        """按当前主屏缩放渲染槽位大小的位图，并让逻辑尺寸对齐 Qt 的请求边长。"""
        screen = QGuiApplication.primaryScreen()
        scale = screen.devicePixelRatio() if screen is not None else 1.0
        pixels = round(TRAY_LOGICAL_ICON_SIZE * scale)
        pixmap = render_app_icon(pixels, paused=self._paused)
        side = requested.width()
        if side > 0:
            pixmap.setDevicePixelRatio(pixels / side)
        return pixmap

    def pixmap(
        self,
        size: QSize,
        mode: QIcon.Mode = QIcon.Mode.Normal,
        state: QIcon.State = QIcon.State.Off,
    ) -> QPixmap:
        return self._slot_pixmap(size)

    def scaledPixmap(
        self,
        size: QSize,
        mode: QIcon.Mode,
        state: QIcon.State,
        scale: float,
    ) -> QPixmap:
        return self._slot_pixmap(size)

    def actualSize(
        self,
        size: QSize,
        mode: QIcon.Mode = QIcon.Mode.Normal,
        state: QIcon.State = QIcon.State.Off,
    ) -> QSize:
        return size

    def paint(
        self,
        painter: QPainter,
        rect: QRect,
        mode: QIcon.Mode = QIcon.Mode.Normal,
        state: QIcon.State = QIcon.State.Off,
    ) -> None:
        painter.drawPixmap(rect, self._slot_pixmap(rect.size()))

    def clone(self) -> QIconEngine:
        return _TrayIconEngine(self._paused)

    def key(self) -> str:
        return "tray-slot-size"

    def isNull(self) -> bool:
        return False


def create_tray_icon(*, paused: bool = False) -> QIcon:
    """返回托盘图标（按通知区槽位的物理像素边长渲染，适配 100%/125%/150%/200% 缩放）。

    图形由 ``wm.ui.app_icon`` 统一绘制（托盘、窗口标题栏、任务栏共用同一个品牌图形），
    不依赖任何外部图片文件；暂停状态保留原有形状，改用低饱和灰色调。

    Args:
        paused: ``False`` 为正常启用图标（品牌蓝），``True`` 为暂停灰色图标。

    Returns:
        始终按当前缩放给出槽位尺寸位图的 ``QIcon`` 对象。
    """
    return QIcon(_TrayIconEngine(paused=paused))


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
        onboarding_requested (): 点击“重新查看引导”时发射。
        quit_requested (): 点击“退出”时发射。
    """

    fit_requested = Signal(int)
    arrange_requested = Signal()
    pause_toggled = Signal(bool)
    quit_requested = Signal()
    settings_requested = Signal()
    undo_requested = Signal()
    onboarding_requested = Signal()
    capsule_toggled = Signal(bool)

    def __init__(
        self,
        parent: QObject | None = None,
        *,
        tooltip: str = DEFAULT_TOOLTIP,
        paused_tooltip: str = PAUSED_TOOLTIP,
        target_window_finder: TargetWindowFinder | None = None,
        target_window_namer: TargetWindowNamer | None = None,
        hotkey_hints_loader: Callable[[], dict[str, str]] | None = None,
    ) -> None:
        """初始化托盘图标、动态图标资源与右键菜单。

        Args:
            parent: 可选的父级 ``QObject``。
            tooltip: 正常状态下的托盘悬停提示文案。
            paused_tooltip: 暂停状态下的托盘悬停提示文案。
            target_window_finder: 可选的目标窗口捕获函数（供单元测试注入 mock），
                默认使用本模块的轻量 Win32 Z-order 捕获函数。
            target_window_namer: 可选的句柄转名称函数（测试注入）。
            hotkey_hints_loader: 可选的快捷键读取函数（测试注入），菜单每次弹出前调用。
        """
        super().__init__(parent)
        self._tooltip = tooltip
        self._paused_tooltip = paused_tooltip
        self._target_window_finder: TargetWindowFinder = (
            target_window_finder or _capture_target_window_hwnd
        )
        self._target_window_namer: TargetWindowNamer = (
            target_window_namer or _describe_target_window
        )
        self._hotkey_hints_loader = hotkey_hints_loader or _load_hotkey_hints
        self._paused: bool = False
        self._last_target_hwnd: int | None = None
        self._captured_before_menu: bool = False
        self._capsule_visible: bool = False

        # 预生成正常与暂停两套动态矢量图标，切换状态时零开销
        self._active_icon = create_tray_icon(paused=False)
        self._paused_icon = create_tray_icon(paused=True)

        self._menu = QMenu()
        self._menu.setObjectName("TrayMenu")
        self._menu.setAccessibleName("托盘菜单")
        self._target_action = QAction(MENU_TEXT_TARGET_NONE, self._menu)
        self._target_action.setEnabled(False)  # 只读信息行，不可点击
        self._undo_action = QAction(MENU_TEXT_UNDO, self._menu)
        self._fit_action = QAction(MENU_TEXT_FIT, self._menu)
        self._arrange_action = QAction(MENU_TEXT_ARRANGE, self._menu)
        self._pause_action = QAction(MENU_TEXT_PAUSE, self._menu)
        self._capsule_action = QAction(MENU_TEXT_CAPSULE_SHOW, self._menu)
        self._library_action = QAction(MENU_TEXT_LIBRARY, self._menu)
        self._settings_action = QAction(MENU_TEXT_SETTINGS, self._menu)
        self._onboarding_action = QAction(MENU_TEXT_ONBOARDING, self._menu)
        self._quit_action = QAction(MENU_TEXT_QUIT, self._menu)

        # “配置库”和“设置”共用同一个面板（面板里有“已记住的尺寸”页）
        # 菜单项图标名对应 wm.ui.icons；暂停 / 恢复的图标在 set_paused 里随状态切换
        set_action_icon(self._target_action, "info")
        set_action_icon(self._undo_action, "undo")
        set_action_icon(self._fit_action, "resize")
        set_action_icon(self._arrange_action, "layers")
        set_action_icon(self._pause_action, "pause")
        set_action_icon(self._capsule_action, "grid_view")
        set_action_icon(self._library_action, "library")
        set_action_icon(self._settings_action, "settings")
        set_action_icon(self._onboarding_action, "sparkle")
        set_action_icon(self._quit_action, "power")
        # QAction 没有 setAccessibleName：菜单项的无障碍名称就是它的文字，
        # 这里补 objectName 供 UI Automation 测试稳定定位。
        self._onboarding_action.setObjectName("OnboardingAction")
        style_menu(self._menu)

        # 分组：目标信息 → 动作（适配 / 排布 / 撤销 / 暂停）→ 设置、引导、退出
        self._menu.addAction(self._target_action)
        self._menu.addSeparator()
        self._menu.addAction(self._fit_action)
        self._menu.addAction(self._arrange_action)
        self._menu.addAction(self._undo_action)
        self._menu.addAction(self._pause_action)
        self._menu.addAction(self._capsule_action)
        self._menu.addSeparator()
        self._menu.addAction(self._library_action)
        self._menu.addAction(self._settings_action)
        self._menu.addAction(self._onboarding_action)
        self._menu.addSeparator()
        self._menu.addAction(self._quit_action)

        self._tray_icon = QSystemTrayIcon(self._active_icon, self)
        self._tray_icon.setToolTip(self._tooltip)
        self._tray_icon.setContextMenu(self._menu)

        # 运行中改显示缩放后，Shell 不会主动重新取图标；不重设的话托盘图标会一直按旧缩放
        # 的位图放大或缩小（发虚），只能等下次暂停 / 恢复或重启应用才恢复清晰。
        # Windows 上 Qt 把逻辑 DPI 恒定报成 96，缩放变化只体现在 devicePixelRatio 与物理 DPI 上，
        # 所以 logicalDotsPerInchChanged 实际不会发射（实测 100%↔150% 都不触发），
        # 必须监听 physicalDotsPerInchChanged 与几何变化信号才能在改缩放后重设图标。
        self._icon_refresh_timer = QTimer(self)
        self._icon_refresh_timer.setSingleShot(True)
        self._icon_refresh_timer.setInterval(ICON_REFRESH_DELAY_MS)
        self._icon_refresh_timer.timeout.connect(self._refresh_icon)

        screen = QGuiApplication.primaryScreen()
        if screen is not None:
            screen.physicalDotsPerInchChanged.connect(self._schedule_icon_refresh)
            screen.geometryChanged.connect(self._schedule_icon_refresh)
            screen.logicalDotsPerInchChanged.connect(self._schedule_icon_refresh)

        # 绑定信号：在右键激活与菜单即将弹出前捕获目标窗口，确保零轮询
        self._tray_icon.activated.connect(self._on_tray_activated)
        self._menu.aboutToShow.connect(self._on_menu_about_to_show)
        self._menu.aboutToHide.connect(self._on_menu_about_to_hide)
        self._fit_action.triggered.connect(self._on_fit_triggered)
        self._arrange_action.triggered.connect(self._on_arrange_triggered)
        self._pause_action.triggered.connect(self._on_pause_triggered)
        self._capsule_action.triggered.connect(self._on_capsule_triggered)
        self._quit_action.triggered.connect(self._on_quit_triggered)
        self._undo_action.triggered.connect(self.undo_requested)
        self._library_action.triggered.connect(self.settings_requested)
        self._settings_action.triggered.connect(self.settings_requested)
        self._onboarding_action.triggered.connect(self.onboarding_requested)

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
    def target_action(self) -> QAction:
        """只读的“当前目标窗口”信息行（始终禁用）。"""
        return self._target_action

    @property
    def undo_action(self) -> QAction:
        """“撤销上一步”菜单项。"""
        return self._undo_action

    @property
    def fit_action(self) -> QAction:
        """“一键适配当前窗口”菜单项。"""
        return self._fit_action

    @property
    def arrange_action(self) -> QAction:
        """“排布当前桌面”菜单项。"""
        return self._arrange_action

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
    def onboarding_action(self) -> QAction:
        """“重新查看引导”菜单项。"""
        return self._onboarding_action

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
        *,
        kind: notify.Kind = notify.Kind.INFO,
    ) -> None:
        """弹出通知（例如快捷键被占用提示或操作反馈）。

        渲染器已注册时走统一通知（卡片 / 边缘条气泡，停留时长由通知队列决定）；
        否则（渲染器尚未装好、启动早期或测试里）回退到系统托盘气泡，保证提示不丢。

        Args:
            title: 通知标题。
            message: 通知正文。
            duration_ms: 系统气泡的显示时长，单位：毫秒（走统一通知时忽略）。
            kind: 严重程度；统一通知按它选样式，系统气泡按 ``_BALLOON_ICONS`` 选图标。
        """
        if notify.manager().has_sink:
            notify.show(kind, title, message)
            return
        self._tray_icon.showMessage(
            title,
            message,
            _BALLOON_ICONS.get(kind, QSystemTrayIcon.MessageIcon.Information),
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
            set_action_icon(self._pause_action, "play")
            self._tray_icon.setIcon(self._paused_icon)
            self._tray_icon.setToolTip(self._paused_tooltip)
        else:
            self._pause_action.setText(MENU_TEXT_PAUSE)
            set_action_icon(self._pause_action, "pause")
            self._tray_icon.setIcon(self._active_icon)
            self._tray_icon.setToolTip(self._tooltip)

    def _schedule_icon_refresh(self, *_args: object) -> None:
        """缩放变化信号到来时启动 / 重新计时延迟重设。

        一次缩放切换会连着发好几个屏幕信号，这里用单次定时器合并成一次重设；
        延迟是为了等 Qt 与 Shell 的系统度量更新完（切换瞬间仍是旧值）。
        """
        self._icon_refresh_timer.start()

    def _refresh_icon(self) -> None:
        """按当前状态重新设置托盘图标，让 Shell 按新的缩放重新取位图。"""
        self._tray_icon.setIcon(self._paused_icon if self._paused else self._active_icon)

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
        """左键单击/双击托盘打开应用窗口；右键激活前提前捕获目标窗口句柄。"""
        if reason in (
            QSystemTrayIcon.ActivationReason.Trigger,
            QSystemTrayIcon.ActivationReason.DoubleClick,
        ):
            self.settings_requested.emit()
            return
        if reason == QSystemTrayIcon.ActivationReason.Context and not self._menu.isVisible():
            self._capture_target_window()
            self._captured_before_menu = True

    def _on_menu_about_to_show(self) -> None:
        """右键菜单弹出前确保已捕获目标窗口句柄。"""
        if not (self._captured_before_menu and self._last_target_hwnd is not None):
            self._capture_target_window()
        self._captured_before_menu = False
        self._refresh_target_row()
        self.apply_hotkey_hints(self._hotkey_hints_loader())

    def _refresh_target_row(self) -> None:
        """按刚捕获的句柄刷新信息行；查不到名称时显示未检测到。"""
        hwnd = self._last_target_hwnd
        name = ""
        if hwnd is not None:
            try:
                name = self._target_window_namer(hwnd)
            except Exception:
                logger.exception("读取目标窗口名称失败")
        self._target_action.setText(
            MENU_TEXT_TARGET_PREFIX.format(name=name) if name else MENU_TEXT_TARGET_NONE
        )

    def apply_hotkey_hints(self, hotkeys: dict[str, str]) -> None:
        """把快捷键显示在菜单项右侧（Qt 原生右对齐）。

        用 ``WidgetShortcut`` 上下文：只作展示，不会与全局热键或其他窗口抢键；
        解析不了的组合（如含 Win 键）则不显示，宁缺毋滥。
        """
        actions = {
            "fit": self._fit_action,
            "arrange": self._arrange_action,
            "undo": self._undo_action,
        }
        for name, action in actions.items():
            action.setShortcutContext(Qt.ShortcutContext.WidgetShortcut)
            action.setShortcut(QKeySequence(hotkeys.get(name, "")))

    def _on_menu_about_to_hide(self) -> None:
        """菜单关闭时复位捕获标记，避免信号时序差异留下过期状态。"""
        self._captured_before_menu = False

    @property
    def capsule_action(self) -> QAction:
        """“显示 / 隐藏边缘条”菜单项（文字随当前状态在“显示”“隐藏”间切换）。"""
        return self._capsule_action

    def set_capsule_visible(self, visible: bool) -> None:
        """按边缘条当前是否显示，同步菜单项文字（点它的结果就是取反）。"""
        self._capsule_visible = bool(visible)
        self._capsule_action.setText(MENU_TEXT_CAPSULE_HIDE if visible else MENU_TEXT_CAPSULE_SHOW)

    def _on_capsule_triggered(self) -> None:
        """点击“显示 / 隐藏边缘条”：只发出目标状态，真正切换与持久化由应用控制器完成。"""
        self.capsule_toggled.emit(not self._capsule_visible)

    def set_arrange_enabled(self, enabled: bool) -> None:
        """按能力 B 开关同步“排布当前桌面”菜单项的可用状态。"""
        self._arrange_action.setEnabled(bool(enabled))

    def _on_fit_triggered(self) -> None:
        """响应“一键适配当前窗口”点击，将先前捕获的目标窗口句柄传出。"""
        hwnd = self._last_target_hwnd
        if hwnd is None:
            hwnd = self._capture_target_window()
        self.fit_requested.emit(hwnd if hwnd is not None else 0)

    def _on_arrange_triggered(self) -> None:
        """响应“排布当前桌面”点击。"""
        self.arrange_requested.emit()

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
        tray.show_message(
            "快捷键占用提示",
            f"以下快捷键注册失败: {', '.join(failed)}",
            kind=notify.Kind.ERROR,
        )

    print("托盘已启动（右键托盘图标测试菜单，或按默认快捷键测试；点“退出”结束）。", flush=True)
    try:
        return int(app.exec())
    finally:
        hotkeys.unregister_all()


if __name__ == "__main__":
    raise SystemExit(_run_self_test())
