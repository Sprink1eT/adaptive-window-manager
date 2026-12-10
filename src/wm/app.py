"""应用程序主入口模块。

按规范在最早期启用 Per-Monitor DPI V2 感知，初始化日志与单实例互斥锁，
随后串联系统托盘、全局快捷键、窗口控制与 SQLite 配置缓存，提供阶段 1 的
“手动记忆尺寸 + 一键恢复 + 撤销安全网”日常可用版本；阶段 2（任务 14）起，
缓存未命中或按“重新探测”时启动自动探测（流程见 ``wm.ui.probe_flow``）。

对应 ``pyproject.toml`` 中的控制台脚本入口 ``awm = "wm.app:main"``。
"""

from __future__ import annotations

import contextlib
import ctypes
import hashlib
import logging
import os
import sys
import threading
import time
from collections.abc import Callable, Mapping
from ctypes import wintypes
from dataclasses import replace
from pathlib import Path
from typing import TYPE_CHECKING, Any, Final

from PySide6.QtCore import QObject, Qt, QTimer, Signal
from PySide6.QtWidgets import QApplication

from wm import winapi
from wm._winapi_undo import UndoRestoreError
from wm.arrange.apply import get_shared_stack_cycler, set_move_listener
from wm.arrange.runner import ArrangeRunner
from wm.arrange.stack_cycle import StackCycler, StackCycleTarget
from wm.hotkey import HotkeyManager, HotkeyProbe, parse_persistent_hotkey
from wm.instance import MESSAGE_QUIT, InstanceServer, notify_running_instance
from wm.settings import (
    HOTKEY_LABELS,
    Settings,
    default_settings_path,
    load_settings,
    save_settings,
)
from wm.status import HotkeyStatus, ProbeHistory
from wm.store import ProfileStore, default_db_path, make_key
from wm.tray import TrayController
from wm.types import Anchor, Profile, ProfileSource, Rect, WindowInfo
from wm.ui.app_icon import app_icon
from wm.ui.launch_splash import finish_launch_splash, start_launch_splash
from wm.ui.notify import Kind as NotifyKind
from wm.ui.probe_flow import ProbeFlow
from wm.ui.probe_runner import ProbeRunner, make_prober_factory
from wm.ui.texts import MSG_PROBE_PAUSED
from wm.ui.theme_manager import ensure_installed
from wm.videofit.hint import VideoHint, VideoHintWatcher
from wm.videofit.runner import VideoFitRunner
from wm.winapi import UndoStack, WindowAccessDenied

if TYPE_CHECKING:
    from wm.observe.service import ObserverService
    from wm.ui._edge_capsule_host import CapsuleHost
    from wm.ui.edge_capsule_logic import DockState
    from wm.ui.notify_renderer import NotifyRenderer
    from wm.ui.onboarding import OnboardingWindow
    from wm.ui.stack_dock import StackDock
    from wm.ui.stack_preview import StackCaptures, StackPreview
    from wm.ui.stack_transition import StackTransition

# 供单元测试 monkeypatch 替换设置窗口类；为 None 时首次打开设置面板再延迟导入
SettingsWindow: Any = None

# 固定名字而不是 __name__：用 `python -m wm.app` 启动时 __name__ 是 "__main__"，
# 日志就挂不到 "wm" 下面，无控制台时全部丢失
logger = logging.getLogger("wm.app")

# 应用基础常量
APP_NAME: Final[str] = "自适应窗口管理器"
_APP_DIR_NAME: Final[str] = "AdaptiveWM"
_LOG_FILENAME: Final[str] = "awm.log"
_PRIVACY_CLEANUP_INTERVAL_MS: Final[int] = 15 * 60 * 1000

# Windows 命名互斥量常量
SINGLE_INSTANCE_MUTEX_NAME: Final[str] = "Local\\AdaptiveWindowManager_SingleInstance"
ERROR_ALREADY_EXISTS: Final[int] = 183

# 托盘气泡提示文案
MSG_NO_TARGET_WINDOW: Final[str] = "未找到可操作的目标窗口"
MSG_RESTORE_BEFORE_SAVE: Final[str] = "请先还原窗口再保存"
MSG_UNDO_EMPTY: Final[str] = "没有可撤销的记录"
MSG_UNDO_DONE: Final[str] = "已撤销上一步窗口调整"
MSG_NO_STACK_GROUP: Final[str] = "当前没有可轮换的叠放窗口组"
# 54b 引导窗口合入前，“重新查看引导”先用托盘气泡给出友好提示

# 常见软件进程名到简短中文/友好名称的映射（仅用于托盘气泡展示）
_FRIENDLY_APP_NAMES: Final[dict[str, str]] = {
    "wechat.exe": "微信",
    "weixin.exe": "微信",
    "msedge.exe": "Edge",
    "chrome.exe": "Chrome",
    "windowsterminal.exe": "终端",
    "wt.exe": "终端",
    "code.exe": "VS Code",
    "antigravity.exe": "Antigravity",
    "notepad.exe": "记事本",
    "explorer.exe": "资源管理器",
}

CreateMutexFn = Callable[[str], tuple[int, int]]
CloseHandleFn = Callable[[int], bool]

_kernel32_dll: ctypes.WinDLL | None = None


def _get_kernel32() -> ctypes.WinDLL:
    """惰性加载独立的 kernel32 实例并配置互斥量相关 API 的 64 位安全原型。"""
    global _kernel32_dll
    if _kernel32_dll is None:
        dll = ctypes.WinDLL("kernel32", use_last_error=True)
        dll.CreateMutexW.argtypes = [ctypes.c_void_p, wintypes.BOOL, wintypes.LPCWSTR]
        dll.CreateMutexW.restype = wintypes.HANDLE
        dll.CloseHandle.argtypes = [wintypes.HANDLE]
        dll.CloseHandle.restype = wintypes.BOOL
        _kernel32_dll = dll
    return _kernel32_dll


def _win32_create_mutex(name: str) -> tuple[int, int]:
    """调用 Win32 ``CreateMutexW`` 创建或打开命名互斥量并返回 ``(handle, last_error)``。"""
    k32 = _get_kernel32()
    ctypes.set_last_error(0)
    handle = int(k32.CreateMutexW(None, False, name) or 0)
    last_error = int(ctypes.get_last_error())
    return handle, last_error


def _win32_close_handle(handle: int) -> bool:
    """调用 Win32 ``CloseHandle`` 释放互斥量句柄。"""
    return bool(_get_kernel32().CloseHandle(handle))


def default_log_path() -> Path:
    """返回默认日志文件路径 ``%LOCALAPPDATA%\\AdaptiveWM\\awm.log``。"""
    local_app_data = os.environ.get("LOCALAPPDATA")
    base_dir = Path(local_app_data) if local_app_data else Path.home() / "AppData" / "Local"
    return base_dir / _APP_DIR_NAME / _LOG_FILENAME


def configure_logging(log_path: Path | None = None) -> Path:
    """初始化控制台与文件双路日志输出。

    日志统一挂载在 ``wm`` 顶层日志器上，记录关键操作与精确毫秒耗时，
    以便排查 100 ms 恢复性能目标与日常问题。

    Args:
        log_path: 可选自定义日志文件路径；为 ``None`` 时使用 ``default_log_path()``。

    Returns:
        最终采用的日志文件路径。
    """
    target_path = log_path if log_path is not None else default_log_path()
    wm_logger = logging.getLogger("wm")
    wm_logger.setLevel(logging.INFO)
    wm_logger.propagate = False

    # 清理之前由本函数挂载的 handler，避免重复初始化导致日志翻倍
    for existing in list(wm_logger.handlers):
        if getattr(existing, "_awm_managed", False):
            wm_logger.removeHandler(existing)
            existing.close()

    formatter = logging.Formatter(
        fmt="%(asctime)s [%(levelname)s] %(name)s: %(message)s",
        datefmt="%Y-%m-%d %H:%M:%S",
    )

    # 用 pythonw / 快捷方式无控制台启动时 sys.stderr 是 None，此时只写文件
    if sys.stderr is not None:
        stream_handler = logging.StreamHandler()
        stream_handler.setLevel(logging.INFO)
        stream_handler.setFormatter(formatter)
        stream_handler._awm_managed = True  # type: ignore[attr-defined]
        wm_logger.addHandler(stream_handler)

    try:
        target_path.parent.mkdir(parents=True, exist_ok=True)
        file_handler = logging.FileHandler(target_path, encoding="utf-8")
        file_handler.setLevel(logging.INFO)
        file_handler.setFormatter(formatter)
        file_handler._awm_managed = True  # type: ignore[attr-defined]
        wm_logger.addHandler(file_handler)
    except OSError as exc:
        wm_logger.warning("无法打开日志文件 %s，将仅输出到控制台: %s", target_path, exc)

    return target_path


class SingleInstanceGuard:
    """基于 Windows 命名互斥量的单实例守护。

    使用 ``CreateMutexW(None, False, name)`` 占用全局命名互斥量；若系统返回
    ``ERROR_ALREADY_EXISTS (183)``，说明已有实例正在运行，立即关闭本次获得的重复句柄
    并返回 ``False``，防止重复启动多份托盘图标与冲突热键。
    """

    def __init__(
        self,
        name: str = SINGLE_INSTANCE_MUTEX_NAME,
        *,
        create_mutex_fn: CreateMutexFn | None = None,
        close_handle_fn: CloseHandleFn | None = None,
    ) -> None:
        self._name = name
        self._create_mutex_fn: CreateMutexFn = create_mutex_fn or _win32_create_mutex
        self._close_handle_fn: CloseHandleFn = close_handle_fn or _win32_close_handle
        self._handle: int | None = None

    @property
    def acquired(self) -> bool:
        """当前实例是否已成功持有单实例互斥量。"""
        return self._handle is not None

    def acquire(self) -> bool:
        """尝试获取单实例互斥量。

        Returns:
            获取成功返回 ``True``；若已有另一实例在运行或创建互斥量失败返回 ``False``。
        """
        if self._handle is not None:
            return True
        if sys.platform != "win32" and self._create_mutex_fn is _win32_create_mutex:
            return True

        handle, last_error = self._create_mutex_fn(self._name)
        if not handle:
            logger.error("创建单实例互斥量 %s 失败（Win32 错误码=%d）", self._name, last_error)
            return False

        if last_error == ERROR_ALREADY_EXISTS:
            # Windows 在互斥量已存在时仍会返回一个有效句柄，必须立刻释放避免句柄泄漏
            self._close_handle_fn(handle)
            return False

        self._handle = handle
        return True

    def release(self) -> None:
        """释放已持有的单实例互斥量句柄（幂等，可安全在 ``finally`` 中重复调用）。"""
        if self._handle is None:
            return
        handle = self._handle
        self._handle = None
        try:
            self._close_handle_fn(handle)
        except Exception:
            logger.exception("释放单实例互斥量句柄失败")


def compute_target_rect(win: WindowInfo, profile: Profile) -> Rect:
    """根据当前窗口快照与已保存配置计算最终目标可见边框矩形。

    计算规则（全部为物理像素）：
    1. 若配置的目标宽高大于当前显示器工作区，先钳制到工作区宽高，避免窗口溢出屏幕；
    2. 按 ``profile.anchor`` 计算基准左上角位置：
       - ``Anchor.KEEP``：保持窗口原左上角 ``(win.rect.x, win.rect.y)``；
       - ``Anchor.CENTER``：在当前显示器工作区内水平垂直居中；
       - ``Anchor.LEFT``：水平贴靠工作区左侧 ``work_area.x``，垂直保持原 ``win.rect.y``；
    3. 若计算出的新矩形任意一边超出 ``work_area``，平移回工作区内部。

    Args:
        win: 目标窗口当前快照（包含当前可见边框与所在显示器工作区）。
        profile: 命中的窗口尺寸配置记录。

    Returns:
        落在工作区范围内的目标可见边框 ``Rect``（物理像素）。

    Raises:
        ValueError: 配置中的目标宽或高不是正整数时抛出。
    """
    if profile.width <= 0 or profile.height <= 0:
        raise ValueError(f"目标配置宽高必须大于 0，收到: {profile.width}x{profile.height}")

    work = win.monitor.work_area
    has_valid_work_area = work.width > 0 and work.height > 0

    target_w = min(profile.width, work.width) if has_valid_work_area else profile.width
    target_h = min(profile.height, work.height) if has_valid_work_area else profile.height

    if profile.anchor is Anchor.CENTER:
        x = work.x + (work.width - target_w) // 2 if has_valid_work_area else win.rect.x
        y = work.y + (work.height - target_h) // 2 if has_valid_work_area else win.rect.y
    elif profile.anchor is Anchor.LEFT:
        x = work.x if has_valid_work_area else win.rect.x
        y = win.rect.y
    else:
        # Anchor.KEEP：默认保持窗口原左上角位置
        x = win.rect.x
        y = win.rect.y

    if has_valid_work_area:
        max_x = work.x + work.width - target_w
        max_y = work.y + work.height - target_h
        x = min(max(x, work.x), max_x)
        y = min(max(y, work.y), max_y)

    return Rect(x=x, y=y, width=target_w, height=target_h)


def _friendly_window_name(win: WindowInfo) -> str:
    """生成简短易读的窗口/应用名称，仅用于托盘气泡等用户界面展示。"""
    proc = win.process_name.strip().lower()
    if proc in _FRIENDLY_APP_NAMES:
        return _FRIENDLY_APP_NAMES[proc]
    if proc:
        return proc[:-4] if proc.endswith(".exe") and len(proc) > 4 else proc
    title = win.title.strip()
    if title:
        return title if len(title) <= 20 else f"{title[:20]}…"
    return "当前窗口"


def _log_window_id(win: WindowInfo) -> str:
    """生成专用于日志的窗口标识（仅含进程名或类名与短哈希，绝不写入窗口标题）。"""
    proc = win.process_name.strip()
    cls = win.class_name.strip()
    label = proc or cls or "unknown"
    digest = hashlib.sha256(f"{proc}|{cls}|{win.hwnd}".encode()).hexdigest()[:6]
    return f"{label}#{digest}"


def _probe_window_name(win: WindowInfo) -> str:
    """给 ``ProbeFlow`` 使用的窗口名称（兼容界面提示，同时避免日志路径回退到窗口标题）。"""
    if win.process_name.strip():
        return _friendly_window_name(win)
    return win.class_name.strip() or _log_window_id(win)


def _capture_window(hwnd: int):  # type: ignore[no-untyped-def]
    """延迟导入截图模块（Windows 专用依赖，启动阶段不强制加载）。"""
    from wm import capture

    return capture.capture_window(hwnd)


def _defer_to_event_loop(callback: Callable[[], object]) -> Callable[[], None]:
    """将热键回调包装为 ``QTimer.singleShot(0, ...)``，避免在 ``nativeEventFilter`` 内重入阻塞。"""

    def _wrapped() -> None:
        QTimer.singleShot(0, callback)

    return _wrapped


def _notify_existing_instance() -> None:
    """双开时通知已运行的实例弹出设置面板，然后本进程退出。

    只需要一个最轻量的 ``QCoreApplication``（``QLocalSocket`` 要求进程里有 Qt 应用对象）；
    任何失败都只记日志，不影响“本次直接退出”。
    """
    try:
        from PySide6.QtCore import QCoreApplication

        _core = QCoreApplication.instance() or QCoreApplication(sys.argv)
        if sys.platform == "win32":
            # 允许被通知的旧实例把设置面板抢到前台（否则 Windows 前台锁只会让任务栏闪一下）
            ctypes.windll.user32.AllowSetForegroundWindow(-1)  # type: ignore[attr-defined]
        if notify_running_instance():
            logger.info("已通知运行中的实例打开设置面板。")
        del _core
    except Exception:
        logger.exception("通知已运行实例失败（忽略）")


def _request_running_instance_quit() -> None:
    """``--quit``：请已运行的实例走正常退出流程（取消探测并还原窗口），本进程随即结束。

    给安装/卸载程序用：直接强杀会跳过探测的 ``finally`` 还原，并丢掉撤销记录。
    没有实例在运行时静默返回。
    """
    try:
        from PySide6.QtCore import QCoreApplication

        _core = QCoreApplication.instance() or QCoreApplication(sys.argv)
        if notify_running_instance(message=MESSAGE_QUIT):
            logger.info("已请求运行中的实例退出。")
        del _core
    except Exception:
        logger.exception("请求运行实例退出失败（忽略）")


def _prewarm_uia() -> None:
    """后台预热 UI Automation，避免第一次探测时 UIA 初始化太慢、读到空信号。

    延迟导入 ``wm.uia``（启动阶段不强制加载它）；任何失败都只记日志，不影响启动。
    """
    try:
        from wm import uia

        uia.prewarm()
    except Exception:
        logger.exception("UIA 预热失败（忽略）")


def _play_moves(moves: list[tuple[Rect, Rect]]) -> None:
    """延迟导入并播放窗口轨迹幻影，避免冷启动提前拉起幻影浮层模块。"""
    from wm.ui import ghost

    ghost.play_moves(moves)


class _MainThreadDispatcher(QObject):
    """通过 Qt 信号把工作线程回调安全派发回 Qt 主线程。"""

    _invoke = Signal(object)

    def __init__(self, parent: QObject | None = None) -> None:
        super().__init__(parent)
        self._invoke.connect(self._run)

    def post(self, fn: Callable[[], None]) -> None:
        self._invoke.emit(fn)

    @staticmethod
    def _run(fn: object) -> None:
        if callable(fn):
            fn()


class AppController:
    """核心业务控制器，在 Qt 主线程内串联热键、托盘、存储、窗口控制与自动探测。

    注意：``ProfileStore`` 的 SQLite 连接非线程安全，本控制器所有方法均应在 Qt 主线程调用
    （探测本身在工作线程跑，但结果经 Qt 信号回到主线程后才写缓存）。
    """

    def __init__(
        self,
        *,
        store: ProfileStore,
        undo_stack: UndoStack,
        tray: TrayController,
        hotkeys: HotkeyManager,
        quit_callback: Callable[[], None],
        probe_flow: ProbeFlow | None = None,
        arrange_runner: ArrangeRunner | None = None,
        settings: Settings | None = None,
        history: ProbeHistory | None = None,
        stack_cycler: StackCycler | None = None,
        open_settings_callback: Callable[[], object] | None = None,
        toggle_capsule_callback: Callable[[], object] | None = None,
    ) -> None:
        """
        Args:
            probe_flow: 自动探测流程；默认按本控制器的存储、撤销栈、热键与托盘气泡新建。
                单元测试可注入假对象，避免真的起工作线程和创建窗口。
        """
        self._store = store
        self._undo_stack = undo_stack
        self._tray = tray
        self._hotkeys = hotkeys
        self._quit_callback = quit_callback
        self._open_settings_callback = open_settings_callback
        self._toggle_capsule_callback = toggle_capsule_callback
        self._shutdown_done: bool = False
        self.settings: Settings = settings if settings is not None else Settings()
        self.history: ProbeHistory = history if history is not None else ProbeHistory()
        self._stack_cycler: StackCycler = (
            stack_cycler if stack_cycler is not None else get_shared_stack_cycler()
        )
        self._stack_dock: StackDock | None = None  # 叠放切换坞，首次轮换时才创建
        self._capsule: CapsuleHost | None = None  # 边缘条，启用时才创建
        self._notify_renderer: NotifyRenderer | None = None  # 通知卡片渲染器，启动时创建
        self._onboarding: OnboardingWindow | None = None  # 引导窗口，打开时才创建
        self._stack_captures: StackCaptures | None = None
        self._stack_transition: StackTransition | None = None
        self._stack_preview: StackPreview | None = None
        self._stack_dock_group: tuple[int, ...] = ()
        self._stack_dock_timer = QTimer()  # AppController 不是 QObject，不能传 parent
        self._stack_dock_timer.setInterval(600)
        self._privacy_cleanup_lock = threading.Lock()
        self._privacy_cleanup_thread: threading.Thread | None = None
        self._privacy_cleanup_pending: tuple[Any, int] | None = None
        self._privacy_cleanup_settings: Settings | None = None
        self._settings_transaction_previous: Settings | None = None
        self._privacy_cleanup_timer = QTimer()
        self._privacy_cleanup_timer.setInterval(_PRIVACY_CLEANUP_INTERVAL_MS)
        self._privacy_cleanup_timer.timeout.connect(self._schedule_privacy_cleanup)
        # 每个动作当前的 (组合键, 是否注册成功)，设置面板“运行状态”页显示用
        self._hotkey_state: dict[str, tuple[str, bool]] = {}
        self._probe: ProbeFlow = (
            probe_flow
            if probe_flow is not None
            else ProbeFlow(
                store=store,
                undo_stack=undo_stack,
                hotkeys=hotkeys,
                notify=self._notify,
                friendly_name=_probe_window_name,
                runner=ProbeRunner(prober_factory=make_prober_factory(lambda: self.settings)),
                on_record=self.history.add,
                toast_timeout_ms=self.settings.toast_timeout_s * 1000,
            )
        )
        self._probe.show_progress_overlay = self.settings.show_progress_overlay
        self._arrange_dispatcher = _MainThreadDispatcher()
        self._arrange: ArrangeRunner = (
            arrange_runner
            if arrange_runner is not None
            else ArrangeRunner(
                settings_getter=lambda: self.settings,
                store=store,
                undo_stack=undo_stack,
                notify=self._notify,
                preview_handler=self._show_arrange_preview,
                dispatch_to_main=self._arrange_dispatcher.post,
                list_windows_fn=winapi.list_visible_windows,
                get_foreground_fn=winapi.get_foreground_window,
                is_minimized_fn=winapi.is_window_minimized,
                is_maximized_fn=winapi.is_window_maximized,
                is_topmost_fn=winapi.is_window_topmost,
                is_noactivate_fn=winapi.is_window_noactivate,
                is_elevated_fn=winapi.is_window_elevated,
                get_pid_fn=winapi.get_window_pid,
                get_normal_rect_fn=winapi.get_window_normal_rect,
            )
        )
        if arrange_runner is None:
            set_move_listener(_play_moves)  # 排布落位后播放轨迹幻影（可从工作线程调用）
        self._tray.set_arrange_enabled(self.settings.arrange_enabled)
        self._video_fit = VideoFitRunner(
            capture_fn=_capture_window,
            set_rect_fn=winapi.set_window_rect,
            get_window_fn=winapi.get_window_info,
            is_maximized_fn=winapi.is_window_maximized,
            notify=lambda msg: self._arrange_dispatcher.post(lambda: self._notify(msg)),
        )
        self._video_toast: Any = None  # 黑边提示卡片，首次提示时才创建
        self._hinted_win: WindowInfo | None = None
        self._video_hint = VideoHintWatcher(
            capture_fn=_capture_window,
            get_foreground_fn=winapi.get_foreground_window,
            is_maximized_fn=winapi.is_window_maximized,
            on_hint=lambda hint: self._arrange_dispatcher.post(lambda: self._show_video_hint(hint)),
            enabled_getter=lambda: self.settings.video_hint_enabled and not self._hotkeys.paused,
            busy_getter=lambda: self._probe.busy or self._video_fit.busy or self._arrange.busy,
            local_only_getter=lambda: frozenset(self.settings.local_only_apps),
        )
        self._observer: ObserverService | None = None

    def _ensure_stack_transition(self) -> StackTransition:
        if self._stack_captures is None:
            from wm.ui.stack_preview import StackCaptures

            self._stack_captures = StackCaptures()
        if self._stack_transition is None:
            from wm.ui.stack_transition import StackTransition

            self._stack_transition = StackTransition(self._stack_captures)
        return self._stack_transition

    def start_video_hint(self) -> None:
        """启动视频黑边提示的后台轮询（开关在设置里，轮询线程每轮自己查）。"""
        self._video_hint.start()

    def _show_video_hint(self, hint: VideoHint) -> None:
        """主线程：弹出黑边提示卡片。"""
        from wm.ui.videofit_toast import VideoFitToast

        if self._video_toast is None:
            toast = VideoFitToast()
            toast.fit_requested.connect(lambda: self._fit_hinted_video())
            self._video_toast = toast
        self._hinted_win = hint.win
        self._video_toast.show_hint(
            hint.detection.snapped_ratio, hint.saving, hint.win.monitor.work_area
        )

    def _fit_hinted_video(self) -> None:
        win = self._hinted_win
        if win is None:
            return
        try:
            current = winapi.get_window_info(win.hwnd)
        except Exception:
            logger.info("提示的视频窗口已不存在")
            return
        self._start_video_fit(current)

    def learner(self) -> Any:
        """排布运行器持有的学习器（设置页“偏好学习”用）。"""
        return self._arrange.learner

    def sync_observer(self) -> None:
        """按“能力 B 与偏好学习总开关是否都开启”启停日常摆放观察（隐式学习）；失败只记日志。

        总开关同时写进学习器的 ``observe_enabled``：观察线程每轮都会查它，
        即使观察器还没来得及停，也不会再有样本入库。
        """
        want = self.settings.arrange_enabled and self.settings.observe_enabled
        self._set_learner_observe(self.settings.observe_enabled)
        if want and self._observer is None:
            from wm.observe.service import start_observer

            self._observer = start_observer(
                self._arrange, dispatch_to_main=self._arrange_dispatcher.post
            )
        elif not want and self._observer is not None:
            self._observer.stop()
            self._observer = None
            self._arrange.set_apply_state_handler(None)

    def start_privacy_cleanup(self) -> None:
        """启动时补做过期清理；常驻期间独立于设置改动与观察开关定期检查。"""
        if not self._shutdown_done and not self._privacy_cleanup_timer.isActive():
            self._schedule_privacy_cleanup()
            self._privacy_cleanup_timer.start()

    def _schedule_privacy_cleanup(self) -> None:
        """把过期截图与学习样本清理派发到后台线程，避免阻塞 Qt UI 线程。"""
        if self._shutdown_done:
            return
        # 先在主线程读取学习器与保留期，避免工作线程懒初始化 Learner 或读取到变化中的设置引用
        learner = self._arrange.learner
        committed = self._settings_transaction_previous or self.settings
        retention_days = committed.learning_retention_days
        with self._privacy_cleanup_lock:
            if self._shutdown_done:
                return
            self._privacy_cleanup_pending = (learner, retention_days)
            if self._privacy_cleanup_thread is not None and self._privacy_cleanup_thread.is_alive():
                return
            thread = threading.Thread(
                target=self._privacy_cleanup_worker,
                name="wm-privacy-cleanup",
                daemon=True,
            )
            self._privacy_cleanup_thread = thread
            thread.start()

    def wait_privacy_cleanup(self, timeout: float = 5.0) -> bool:
        """等待当前及排队的后台隐私清理任务完成（测试与协调用）。"""
        self._flush_settings_cleanup()
        deadline = time.monotonic() + timeout
        while True:
            with self._privacy_cleanup_lock:
                thread = self._privacy_cleanup_thread
                pending = self._privacy_cleanup_pending
            if thread is None or not thread.is_alive():
                return pending is None
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return False
            thread.join(timeout=min(remaining, 0.05))

    def _privacy_cleanup_worker(self) -> None:
        while True:
            with self._privacy_cleanup_lock:
                if self._shutdown_done or self._privacy_cleanup_pending is None:
                    self._privacy_cleanup_thread = None
                    return
                learner, retention_days = self._privacy_cleanup_pending
                self._privacy_cleanup_pending = None
            self._prune_expired_data(learner, retention_days)

    def _prune_expired_data(self, learner: Any, retention_days: int) -> None:
        """在工作线程按保留期清理学习样本与超过 24 小时的调试截图；失败只记日志。"""
        try:
            from wm._capture_image import cleanup_debug_images

            cleanup_debug_images()
        except Exception:
            logger.warning("清理过期调试图片失败（忽略）", exc_info=True)
        if self._shutdown_done:
            return
        try:
            if hasattr(learner, "prune_expired"):
                learner.prune_expired(retention_days)
        except Exception:
            logger.warning("清理过期学习样本失败（忽略）", exc_info=True)

    def _set_learner_observe(self, enabled: bool) -> None:
        try:
            learner = self._arrange.learner
            if hasattr(learner, "observe_enabled"):
                learner.observe_enabled = enabled
        except Exception:
            logger.exception("同步偏好学习开关失败（忽略）")

    def _show_arrange_preview(self, plan, request, on_confirm, on_cancel) -> None:  # type: ignore[no-untyped-def]
        """排布预览：用应用共用的热键管理器，预览期间 Tab/Enter/Esc 才能不抢焦点地生效。"""
        from wm.ui.arrange_preview import show_arrange_preview

        show_arrange_preview(plan, request, on_confirm, on_cancel, hotkeys=self._hotkeys)

    @property
    def probe_flow(self) -> ProbeFlow:
        """自动探测流程控制器。"""
        return self._probe

    @property
    def arrange_runner(self) -> ArrangeRunner:
        """多窗口自动排布运行器（能力 B）。"""
        return self._arrange

    def _notify(self, message: str) -> None:
        """弹出托盘气泡（探测流程用）。"""
        self._tray.show_message(APP_NAME, message)

    def reprobe_window(self, win: WindowInfo) -> bool:
        """对指定窗口重新探测（设置面板“重新探测”按钮用）。"""
        if self._probe_busy("重新探测"):
            return False
        logger.info("面板请求重新探测: %s (hwnd=0x%X)", _log_window_id(win), win.hwnd)
        return self._start_probe(win, reprobe=True)

    def wire_signals(self) -> None:
        """连接托盘图标信号到控制器槽函数。"""
        self._tray.fit_requested.connect(self.fit_window_by_hwnd)
        self._tray.arrange_requested.connect(self.arrange_desktop)
        self._tray.pause_toggled.connect(self.on_pause_toggled)
        self._tray.quit_requested.connect(self.on_quit_requested)
        self._tray.undo_requested.connect(self.undo_last)
        self._tray.onboarding_requested.connect(self.show_onboarding)
        self._tray.capsule_toggled.connect(self.set_capsule_enabled)

    def show_onboarding(self) -> bool:
        """弹出首次使用引导（托盘“重新查看引导”和首次启动共用）；已打开则置前，不重复创建。"""
        window = self._onboarding
        if window is not None and window.isVisible():
            if window.isMinimized():  # 最小化的窗口 isVisible() 也为真，要先还原才算“弹出”
                window.setWindowState(window.windowState() & ~Qt.WindowState.WindowMinimized)
            window.raise_()
            window.activateWindow()
            return True
        from wm.ui.onboarding import OnboardingWindow

        window = OnboardingWindow(lambda: self.settings.hotkeys)
        window.completed.connect(self._on_onboarding_completed)
        window.setAttribute(Qt.WidgetAttribute.WA_DeleteOnClose)
        window.destroyed.connect(lambda *_, w=window: self._on_onboarding_destroyed(w))
        self._onboarding = window
        window.show()
        window.activateWindow()
        return True

    def start_onboarding(self) -> None:
        """启动时调用：没看过引导就自动弹出一次。"""
        if not self.settings.onboarding_done:
            self.show_onboarding()

    def _on_onboarding_completed(self) -> None:
        """跳过 / 开始使用 / 关闭引导：记为已看过并写盘（失败只记日志）。"""
        if not self.settings.onboarding_done:
            self.settings.onboarding_done = True
            self._persist_settings()

    def _on_onboarding_destroyed(self, window: OnboardingWindow) -> None:
        # 旧窗口延迟销毁时，用户可能已经重新打开了新的，别把新的引用清掉
        if self._onboarding is window:
            self._onboarding = None

    def set_open_settings_handler(self, callback: Callable[[], object] | None) -> None:
        """设置热键触发“打开设置与状态”时的主线程回调。"""
        self._open_settings_callback = callback

    def set_toggle_capsule_handler(self, callback: Callable[[], object] | None) -> None:
        """设置热键触发“显示/隐藏边缘条”时的主线程回调（待 51a/51b 接入）。"""
        self._toggle_capsule_callback = callback

    def open_settings(self) -> bool:
        """响应 ``Ctrl+Alt+O``：打开并置前设置与状态窗口。"""
        if self._open_settings_callback is not None:
            self._open_settings_callback()
            return True
        # 未单独注入回调时，复用托盘信号打开设置窗口（两者指向同一个槽函数）
        self._tray.settings_requested.emit()
        return True

    def toggle_capsule(self) -> bool:
        """响应 ``Ctrl+Alt+E``：显示/隐藏边缘条（可被 ``set_toggle_capsule_handler`` 覆盖）。"""
        if self._toggle_capsule_callback is not None:
            self._toggle_capsule_callback()
            return True
        self.set_capsule_enabled(not self.settings.floating_capsule_enabled)
        return True

    def set_capsule_enabled(self, enabled: bool) -> None:
        """显示 / 隐藏边缘条并持久化（托盘菜单、全局快捷键共用）。"""
        self._ensure_capsule().set_enabled(enabled)

    def start_notifications(self) -> None:
        """安装通知渲染器：此后托盘消息走统一通知（卡片 / 边缘条气泡），不再弹系统气泡。"""
        if self._notify_renderer is None:
            from wm.ui.notify_renderer import NotifyRenderer

            self._notify_renderer = NotifyRenderer(self._capsule_dock)
            self._notify_renderer.install()

    def _capsule_dock(self) -> DockState | None:
        """边缘条开启时的停靠状态（供通知定位）；关闭时为 ``None``，通知退回右下角卡片栈。"""
        s = self.settings
        if not s.floating_capsule_enabled:
            return None
        from wm.ui.edge_capsule_logic import DockState

        edge = "left" if s.floating_capsule_edge == "left" else "right"
        return DockState(edge, s.floating_capsule_y_ratio)

    def start_capsule(self) -> None:
        """启动时按设置创建边缘条；设置为关闭则不创建窗口，只同步托盘菜单文字。"""
        self._tray.set_capsule_visible(self.settings.floating_capsule_enabled)
        if self.settings.floating_capsule_enabled:
            self._ensure_capsule()

    def _ensure_capsule(self) -> CapsuleHost:
        if self._capsule is None:
            from wm.ui._edge_capsule_host import CapsuleHost

            host = CapsuleHost(self.settings, persist=self._persist_settings)
            ctl = host.controller
            ctl.fit_requested.connect(self.fit_window_by_hwnd)
            ctl.arrange_requested.connect(self.arrange_desktop)
            ctl.undo_requested.connect(self.undo_last)
            ctl.cycle_stack_requested.connect(self.cycle_stack)
            ctl.settings_requested.connect(self.open_settings)
            host.enabled_changed.connect(self._tray.set_capsule_visible)
            self._capsule = host
        return self._capsule

    def _close_onboarding(self) -> None:
        """退出时静默关闭引导窗口（不记为已完成），并退订它的动画。"""
        window, self._onboarding = self._onboarding, None
        if window is not None:
            with contextlib.suppress(RuntimeError):  # 窗口的 C++ 对象可能已被销毁
                window.shutdown()

    def _persist_settings(self) -> None:
        """边缘条开关 / 位置变化后写盘；失败只记日志，不打断交互。"""
        try:
            save_settings(self.settings)
        except OSError:
            logger.warning("保存边缘条设置失败（忽略）")

    def probe_hotkey_combo(
        self,
        combo: str,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> HotkeyProbe:
        """代理到 HotkeyManager.probe_combo，供设置面板实时校验使用。"""
        return self._hotkeys.probe_combo(combo, ignore=ignore, draft_hotkeys=draft_hotkeys)

    def suggest_hotkey_alternatives(
        self,
        combo: str,
        limit: int = 3,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> list[str]:
        """代理到 HotkeyManager.suggest_alternatives，返回就近 75% 安全推荐。"""
        return self._hotkeys.suggest_alternatives(
            combo, limit=limit, ignore=ignore, draft_hotkeys=draft_hotkeys
        )

    def suspend_hotkeys_for_recording(self) -> None:
        """录制期暂挂持久热键，避免本程序截走按下的键。"""
        self._hotkeys.suspend_for_recording()

    def resume_hotkeys_after_recording(self) -> list[str]:
        """录制结束后恢复持久热键，并把恢复失败同步进 _hotkey_state 供界面反馈。"""
        failed = self._hotkeys.resume_after_recording()
        failed_set = set(failed)
        for name, (combo, _ok) in list(self._hotkey_state.items()):
            if name in failed_set:
                self._hotkey_state[name] = (combo, False)
            elif name in self._hotkeys._by_name:
                self._hotkey_state[name] = (combo, True)
        return failed

    def register_default_hotkeys(self) -> list[str]:
        """按当前设置注册全局快捷键（启动时调用）。见 ``apply_settings``。"""
        return self._register_hotkeys(notify=True)

    def _register_hotkeys(self, *, notify: bool) -> list[str]:
        """注册（或按新设置重绑）全部全局快捷键。

        所有回调都通过 ``QTimer.singleShot(0, ...)`` 延后到下一事件循环拍执行，
        避免在 Win32 ``WM_HOTKEY`` 原生消息过滤器内执行窗口操作或弹窗导致重入阻塞。

        Returns:
            注册失败的动作名列表（见 ``DEFAULT_HOTKEYS``），全部成功为空。
        """
        callbacks: dict[str, Callable[[], object]] = {
            "fit": self.fit_foreground,
            "save": self.save_foreground,
            "undo": self.undo_last,
            "reprobe": self.reprobe_foreground,
            "cycle_stack": self.cycle_stack,
            "video_fit": self.video_fit_foreground,
            "cycle_stack_back": self.cycle_stack_back,
            "toggle_capsule": self.toggle_capsule,
            "open_settings": self.open_settings,
        }
        if self.settings.arrange_enabled:
            callbacks["arrange"] = self.arrange_desktop
        else:
            # 能力 B 关闭时立即注销排布快捷键，避免抢占 Ctrl+Alt+L
            self._hotkeys.unregister("arrange")
            self._hotkey_state.pop("arrange", None)
        # 先注销所有组合键有变化的动作：否则“互换”两个快捷键时，新组合会被另一个动作的旧绑定挡住
        for name in callbacks:
            prev = self._hotkey_state.get(name)
            if prev is not None and prev[0] != self.settings.hotkeys[name]:
                self._hotkeys.unregister(name)
        failed: list[str] = []
        for name, callback in callbacks.items():
            combo = self.settings.hotkeys[name]
            label = HOTKEY_LABELS[name]
            ok = self._hotkeys.register(name, combo, _defer_to_event_loop(callback))
            if not ok:
                # 新组合键注册失败时旧绑定会保留；这里主动注销，让界面显示和实际一致
                self._hotkeys.unregister(name)
                failed.append(name)
                logger.warning("快捷键注册失败（可能已被其他程序占用）: %s (%s)", label, combo)
            else:
                logger.info("快捷键注册成功: %s (%s)", label, combo)
            self._hotkey_state[name] = (combo, ok)

        if failed and notify:
            desc = "、".join(f"{HOTKEY_LABELS[n]} ({self.settings.hotkeys[n]})" for n in failed)
            self._tray.show_message(
                APP_NAME, f"以下快捷键注册失败（可能已被占用）：{desc}", kind=NotifyKind.ERROR
            )
        return failed

    def hotkey_status(self) -> list[HotkeyStatus]:
        """各快捷键当前状态（设置面板用）。"""
        return [
            HotkeyStatus(action=name, combo=combo, registered=ok)
            for name, (combo, ok) in self._hotkey_state.items()
        ]

    def apply_settings(self, settings: Settings) -> list[str]:
        """设置面板点“应用”后生效：重绑快捷键、更新探测参数与能力 B 开关。返回注册失败的动作名。"""
        # 设置页可能在用户看完引导之前就打开了，表单里带的是旧的“未完成”；
        # “已看过引导”只增不减，别让应用设置把它写回 False
        if self.settings.onboarding_done:
            settings.onboarding_done = True
        parsed = {name: parse_persistent_hotkey(combo) for name, combo in settings.hotkeys.items()}
        invalid = [
            name
            for name, key in parsed.items()
            if key is None or list(parsed.values()).count(key) > 1
        ]
        if invalid:
            return invalid
        previous = self.settings
        old_state = dict(self._hotkey_state)
        active = dict(self._hotkeys._by_name)
        suspended = dict(self._hotkeys._suspended)
        retention_changed = (
            self.settings.learning_retention_days != settings.learning_retention_days
        )
        self.settings = settings
        try:
            failed = self._register_hotkeys(notify=False)
        except Exception:
            logger.exception("应用快捷键时发生异常")
            failed = list(settings.hotkeys)
        if failed:
            rollback_failed = self._hotkeys._restore_snapshot(active, suspended)
            self._hotkey_state = old_state
            for name in rollback_failed:
                if name in self._hotkey_state:
                    self._hotkey_state[name] = (self._hotkey_state[name][0], False)
            self.settings = previous
            return list(dict.fromkeys(failed + rollback_failed))
        self._apply_runtime_settings(settings)
        if retention_changed and self._settings_transaction_previous is None:
            self._queue_settings_cleanup(settings)
        return failed

    def _apply_runtime_settings(self, settings: Settings) -> None:
        if self._onboarding is not None:  # 引导开着时键帽要跟着新快捷键
            with contextlib.suppress(RuntimeError):
                self._onboarding.refresh_hotkeys()
        self._probe.set_toast_timeout_ms(settings.toast_timeout_s * 1000)
        self._probe.show_progress_overlay = settings.show_progress_overlay
        self._tray.set_arrange_enabled(settings.arrange_enabled)
        self._tray.set_capsule_visible(settings.floating_capsule_enabled)
        if settings.floating_capsule_enabled or self._capsule is not None:
            self._ensure_capsule().apply_settings(settings)
        self.sync_observer()
        logger.info(
            "设置已更新: 高度风格=%s, 能力B=%s",
            settings.height_style,
            "开启" if settings.arrange_enabled else "关闭",
        )

    def _queue_settings_cleanup(self, settings: Settings) -> None:
        if not self._shutdown_done:
            self._privacy_cleanup_settings = settings
            QTimer.singleShot(0, self._flush_settings_cleanup)

    def _apply_settings_transaction(
        self, settings: Settings, save: Callable[[], None]
    ) -> list[str]:
        """先注册，持久化成功后才提交清理；失败时恢复实际热键快照。"""
        previous = self.settings
        old_state = dict(self._hotkey_state)
        active = dict(self._hotkeys._by_name)
        suspended = dict(self._hotkeys._suspended)
        self._settings_transaction_previous = previous
        try:
            failed = self.apply_settings(settings)
            if failed:
                return failed
            try:
                save()
            except OSError as exc:
                rollback_failed = self._hotkeys._restore_snapshot(active, suspended)
                self.settings = previous
                self._hotkey_state = old_state
                for name in rollback_failed:
                    if name in self._hotkey_state:
                        self._hotkey_state[name] = (self._hotkey_state[name][0], False)
                self._apply_runtime_settings(previous)
                if rollback_failed:
                    raise RuntimeError(f"保存设置失败，热键回滚失败: {rollback_failed}") from exc
                raise
        finally:
            self._settings_transaction_previous = None
        if previous.learning_retention_days != settings.learning_retention_days:
            self._queue_settings_cleanup(settings)
        return []

    def _flush_settings_cleanup(self) -> None:
        settings = self._privacy_cleanup_settings
        self._privacy_cleanup_settings = None
        committed = self._settings_transaction_previous or self.settings
        if settings is not None and committed is settings:
            self._schedule_privacy_cleanup()

    def arrange_desktop(self) -> bool:
        """响应 ``Ctrl+Alt+L`` 与托盘“排布当前桌面”：触发多窗口自动排布（能力 B）。"""
        if not self.settings.arrange_enabled:
            logger.info("能力 B 已关闭，忽略本次多窗口排布请求")
            return False
        if self._hotkeys.paused:
            logger.info("已暂停，拒绝多窗口排布")
            self._tray.show_message(APP_NAME, MSG_PROBE_PAUSED, kind=NotifyKind.WARNING)
            return False
        if self._probe_busy("多窗口排布"):
            return False
        if self._arrange.busy:
            logger.info("正在计算多窗口排布，忽略重复触发")
            return False
        self._probe.finalize_pending()
        return self._arrange.start()

    def _discard_undo_top(self) -> None:
        self._undo_stack.discard_top()

    def video_fit_foreground(self) -> bool:
        """响应 ``Ctrl+Alt+V``：按视频画面比例调整前台窗口，让黑边消失。"""
        if self._hotkeys.paused:
            self._tray.show_message(APP_NAME, MSG_PROBE_PAUSED, kind=NotifyKind.WARNING)
            return False
        if self._probe_busy("视频适配") or self._video_fit.busy:
            return False
        win = winapi.get_foreground_window()
        if win is None:
            self._tray.show_message(APP_NAME, MSG_NO_TARGET_WINDOW)
            return False
        return self._start_video_fit(win)

    def _start_video_fit(self, win: WindowInfo) -> bool:
        """适配指定窗口的视频比例（热键与黑边提示卡片共用）。"""
        if self._probe_busy("视频适配") or self._video_fit.busy:
            return False
        if not self._allow_window_capture(win):
            return False
        self._video_hint.suppress(win.hwnd)
        self._probe.finalize_pending()
        # 先压撤销栈；没改动窗口时在结束回调里丢掉这一步
        self._undo_stack.push([win])

        def _done(outcome: object) -> None:
            if getattr(outcome, "status", "") != "applied":
                self._arrange_dispatcher.post(self._discard_undo_top)

        return self._video_fit.start(win, _done)

    def fit_foreground(self) -> bool:
        """响应 ``Ctrl+Alt+F``：一键适配当前前台窗口。"""
        started_at = time.perf_counter()
        win = winapi.get_foreground_window()
        if win is None:
            logger.info("一键适配取消：未获取到有效前台窗口")
            self._tray.show_message(APP_NAME, MSG_NO_TARGET_WINDOW)
            return False
        return self._fit_window(win, started_at=started_at)

    def fit_window_by_hwnd(self, hwnd: int) -> bool:
        """响应托盘“一键适配当前窗口”菜单项。

        Args:
            hwnd: 菜单弹出前由托盘捕获的目标窗口句柄；为 0 或句柄已失效时回退读取当前前台窗口。
        """
        started_at = time.perf_counter()
        win: WindowInfo | None = None
        if hwnd > 0:
            try:
                win = winapi.get_window_info(hwnd)
            except (OSError, ValueError) as exc:
                logger.warning("按句柄 0x%X 读取窗口信息失败，回退读取当前前台窗口: %s", hwnd, exc)
                win = None

        if win is None:
            win = winapi.get_foreground_window()

        if win is None:
            logger.info("托盘一键适配取消：未找到可适配的目标窗口")
            self._tray.show_message(APP_NAME, MSG_NO_TARGET_WINDOW)
            return False

        return self._fit_window(win, started_at=started_at)

    def _probe_busy(self, action: str) -> bool:
        """探测进行中时忽略其他改窗口的操作（只记日志），避免和探测线程抢着改尺寸。"""
        if self._probe.busy:
            logger.info("正在自动探测，忽略本次%s请求", action)
            return True
        return False

    def _start_probe(self, win: WindowInfo, *, reprobe: bool) -> bool:
        """启动自动探测；托盘“暂停”时拒绝（托盘菜单路径不经过热键暂停开关）。"""
        if self._hotkeys.paused:
            logger.info("已暂停，拒绝自动探测 (hwnd=0x%X)", win.hwnd)
            self._tray.show_message(APP_NAME, MSG_PROBE_PAUSED, kind=NotifyKind.WARNING)
            return False
        if not self._allow_window_capture(win):
            return False
        return self._probe.start(win, reprobe=reprobe)

    def _allow_window_capture(self, win: WindowInfo) -> bool:
        if self.settings.allows_window_capture(win.process_name):
            return True
        from wm.ui.texts import MSG_CAPTURE_PRIVATE

        self._tray.show_message(APP_NAME, MSG_CAPTURE_PRIVATE, kind=NotifyKind.WARNING)
        return False

    def _fit_window(self, win: WindowInfo, *, started_at: float) -> bool:
        """执行查缓存、压撤销栈并恢复窗口尺寸的核心流程；未命中缓存时启动自动探测。"""
        if self._probe_busy("一键适配"):
            return False
        # 上一次探测的提示卡片还开着：先按“保留”收尾，保证撤销栈顺序清晰
        self._probe.finalize_pending()

        friendly = _friendly_window_name(win)
        log_id = _log_window_id(win)
        key = make_key(win)
        profile = self._store.get(key)
        if profile is None:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.info(
                "一键适配未命中缓存，启动自动探测: %s (process=%s, class=%s, res=%s, dpi=%d), "
                "耗时 %.2f ms",
                log_id,
                key.process_name,
                key.class_name,
                key.resolution,
                key.dpi,
                elapsed_ms,
            )
            return self._start_probe(win, reprobe=False)

        try:
            target_rect = compute_target_rect(win, profile)
        except ValueError as exc:
            logger.warning("计算目标矩形失败（%s）: %s", log_id, exc)
            self._tray.show_message(
                APP_NAME, f"无法适配「{friendly}」：保存的尺寸无效", kind=NotifyKind.ERROR
            )
            return False

        # 硬性规则：移动或缩放窗口前必须先将原始矩形与显示状态压入撤销栈
        self._undo_stack.push([win])
        old_rect = win.rect
        try:
            winapi.set_window_rect(win.hwnd, target_rect)
            _play_moves([(old_rect, target_rect)])
        except WindowAccessDenied:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.warning(
                "一键适配被权限拒绝（可能为提权窗口）: %s (hwnd=0x%X), 耗时 %.2f ms",
                log_id,
                win.hwnd,
                elapsed_ms,
            )
            self._tray.show_message(
                APP_NAME,
                f"无法调整「{friendly}」：该窗口可能以管理员权限运行",
                kind=NotifyKind.ERROR,
            )
            return False
        except (OSError, ValueError) as exc:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.warning(
                "一键适配执行失败: %s (hwnd=0x%X), 耗时 %.2f ms, 错误: %s",
                log_id,
                win.hwnd,
                elapsed_ms,
                exc,
            )
            self._tray.show_message(
                APP_NAME, f"调整「{friendly}」失败，请稍后重试", kind=NotifyKind.ERROR
            )
            return False

        elapsed_ms = (time.perf_counter() - started_at) * 1000.0
        logger.info(
            "一键适配完成: %s (hwnd=0x%X) -> %dx%d @ (%d, %d), source=%s, 耗时 %.2f ms",
            log_id,
            win.hwnd,
            target_rect.width,
            target_rect.height,
            target_rect.x,
            target_rect.y,
            profile.source.value,
            elapsed_ms,
        )
        return True

    def save_foreground(self) -> bool:
        """响应 ``Ctrl+Alt+S``：将当前前台窗口可见尺寸保存为手动偏好（MANUAL / KEEP）。"""
        started_at = time.perf_counter()
        if self._probe_busy("记住尺寸"):
            return False
        self._probe.finalize_pending()
        win = winapi.get_foreground_window()
        if win is None:
            logger.info("记住尺寸取消：未获取到有效前台窗口")
            self._tray.show_message(APP_NAME, MSG_NO_TARGET_WINDOW)
            return False

        # 最大化或最小化状态的窗口尺寸不能代表用户期望的普通态偏好尺寸，先提示用户还原
        if winapi.is_window_maximized(win.hwnd) or winapi.is_window_minimized(win.hwnd):
            logger.info(
                "记住尺寸取消：窗口处于最大化或最小化状态 (hwnd=0x%X, process=%s)",
                win.hwnd,
                win.process_name,
            )
            self._tray.show_message(APP_NAME, MSG_RESTORE_BEFORE_SAVE, kind=NotifyKind.WARNING)
            return False

        if win.rect.width <= 0 or win.rect.height <= 0:
            logger.warning(
                "记住尺寸取消：窗口尺寸无效 (%dx%d, hwnd=0x%X)",
                win.rect.width,
                win.rect.height,
                win.hwnd,
            )
            self._tray.show_message(APP_NAME, MSG_NO_TARGET_WINDOW)
            return False

        key = make_key(win)
        profile = Profile(
            key=key,
            width=win.rect.width,
            height=win.rect.height,
            anchor=Anchor.KEEP,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=time.time(),
        )
        self._store.put(profile)

        friendly = _friendly_window_name(win)
        elapsed_ms = (time.perf_counter() - started_at) * 1000.0
        logger.info(
            "已保存手动尺寸: %s (process=%s, class=%s, res=%s, dpi=%d) = %dx%d, 耗时 %.2f ms",
            _log_window_id(win),
            key.process_name,
            key.class_name,
            key.resolution,
            key.dpi,
            profile.width,
            profile.height,
            elapsed_ms,
        )
        self._tray.show_message(
            APP_NAME,
            f"已记住 {friendly} {profile.width}×{profile.height}",
            kind=NotifyKind.SUCCESS,
        )
        return True

    def undo_last(self) -> bool:
        """响应 ``Ctrl+Alt+Z``：从撤销栈恢复最近一次窗口位置、尺寸与显示状态。

        探测进行中时等同于按 Esc（取消探测）；探测结果还在等待确认（提示卡片或微调中）时，
        等同于点卡片上的“撤销”：恢复探测前尺寸且不写缓存。
        """
        started_at = time.perf_counter()
        if self._probe.busy:
            # 探测中按撤销 = 取消探测（Prober 会把窗口还原到探测前）
            logger.info("探测进行中收到撤销快捷键，取消探测")
            self._probe.cancel()
            return True
        if self._probe.has_pending:
            if not self._probe.undo_pending():
                return False  # 失败原因已由探测流程弹气泡说明
            logger.info("撤销探测结果（未写缓存）")
            self._tray.show_message(APP_NAME, MSG_UNDO_DONE, kind=NotifyKind.SUCCESS)
            return True
        try:
            restored = self._undo_stack.pop_and_restore()
        except WindowAccessDenied as exc:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.warning("撤销被权限拒绝（hwnd=0x%X）, 耗时 %.2f ms", exc.hwnd, elapsed_ms)
            self._tray.show_message(
                APP_NAME, "无法撤销：目标窗口可能以管理员权限运行", kind=NotifyKind.ERROR
            )
            return False
        except (OSError, ValueError, UndoRestoreError) as exc:
            # UndoRestoreError：撤销栈已逐窗尝试，部分窗口未能还原，详情在子异常里。
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.warning("撤销失败, 耗时 %.2f ms, 错误: %s", elapsed_ms, exc)
            self._tray.show_message(APP_NAME, "撤销失败，请查看日志", kind=NotifyKind.ERROR)
            return False

        elapsed_ms = (time.perf_counter() - started_at) * 1000.0
        if restored:
            logger.info("撤销成功, 耗时 %.2f ms", elapsed_ms)
            self._tray.show_message(APP_NAME, MSG_UNDO_DONE, kind=NotifyKind.SUCCESS)
            return True

        logger.info("撤销跳过：撤销栈为空, 耗时 %.2f ms", elapsed_ms)
        self._tray.show_message(APP_NAME, MSG_UNDO_EMPTY)
        return False

    def reprobe_foreground(self) -> bool:
        """响应 ``Ctrl+Alt+Shift+F``：忽略缓存，对当前前台窗口重新自动探测。

        Returns:
            已开始探测返回 ``True``，否则返回 ``False``。
        """
        if self._probe_busy("重新探测"):
            return False
        win = winapi.get_foreground_window()
        if win is None:
            logger.info("重新探测取消：未获取到有效前台窗口")
            self._tray.show_message(APP_NAME, MSG_NO_TARGET_WINDOW)
            return False
        logger.info("收到重新探测请求: %s (hwnd=0x%X)", _log_window_id(win), win.hwnd)
        return self._start_probe(win, reprobe=True)

    def _lookup_optimal_size(self, win: WindowInfo) -> tuple[int, int] | None:
        """查询单个窗口的能力 A 缓存最佳尺寸；未命中缓存时按包络推导舒适尺寸。"""
        profile = self._store.get(make_key(win))
        if profile is not None and profile.width > 0 and profile.height > 0:
            return (profile.width, profile.height)
        registered = self._stack_cycler.registered_optimal_size(win.hwnd)
        if registered is not None:
            return registered
        try:
            from wm.arrange.search import optimal_window_size
            from wm.classify import WindowClassifier
            from wm.envelope import EnvelopeProvider
            from wm.types import ArrangeWindowInput

            traits = WindowClassifier().classify(win)
            envelope = EnvelopeProvider(self._store).get_envelope(win, traits)
            inp = ArrangeWindowInput(
                window=win,
                traits=traits,
                envelope=envelope,
                role=traits.role_hint,
                weight=1.0,
                current_rect=win.rect,
            )
            return optimal_window_size(inp, win.monitor.work_area)
        except Exception:
            logger.debug("推导叠放窗口最佳尺寸失败，回退当前尺寸 (hwnd=0x%X)", win.hwnd)
            return None

    def _stack_candidates(self) -> tuple[WindowInfo | None, list[WindowInfo]]:
        """前台窗口 + 可参与叠放轮换的窗口（排除最小化 / 置顶 / 不可激活窗口）。"""
        fg = winapi.get_foreground_window()
        candidates: list[WindowInfo] = []
        seen_hwnds: set[int] = set()
        for w in winapi.list_visible_windows():
            if (
                winapi.is_window_minimized(w.hwnd)
                or winapi.is_window_topmost(w.hwnd)
                or winapi.is_window_noactivate(w.hwnd)
            ):
                continue
            candidates.append(w)
            seen_hwnds.add(w.hwnd)
        if fg is not None and fg.hwnd not in seen_hwnds and not winapi.is_window_minimized(fg.hwnd):
            candidates.append(fg)
        return fg, candidates

    def cycle_stack(self, reverse: bool = False) -> bool:
        """响应 ``Ctrl+Alt+` ``（``reverse`` 为 Shift 版）：轮换叠放组窗口，并唤出切换坞。"""
        if self._shutdown_done or self._probe_busy("轮换叠放窗口"):
            return False
        self._probe.finalize_pending()
        if self._stack_transition is not None:
            self._stack_transition.finish_pending()
        fg, candidates = self._stack_candidates()
        target = self._stack_cycler.resolve_next(
            fg.hwnd if fg is not None else None,
            candidates,
            optimal_size_lookup=self._lookup_optimal_size,
            reverse=reverse,
        )
        if target is None:
            logger.info("叠放轮换跳过：未找到至少 2 个窗口的叠放组")
            self._tray.show_message(APP_NAME, MSG_NO_STACK_GROUP)
            return False
        return self._activate_stack_target(target, candidates)

    def cycle_stack_back(self) -> bool:
        """响应 ``Ctrl+Alt+Shift+` ``：反向轮换。"""
        return self.cycle_stack(reverse=True)

    def pick_stack_window(self, hwnd: int) -> bool:
        """切换坞上点击 / 滚轮选中某个窗口：直接跳过去。"""
        if self._shutdown_done:
            return False
        if self._stack_transition is not None:
            self._stack_transition.finish_pending()
        fg, candidates = self._stack_candidates()
        target = self._stack_cycler.resolve_hwnd(
            hwnd,
            fg.hwnd if fg is not None else None,
            candidates,
            optimal_size_lookup=self._lookup_optimal_size,
        )
        if target is None:
            return False
        return self._activate_stack_target(target, candidates)

    def _activate_stack_target(
        self, target: StackCycleTarget, candidates: list[WindowInfo]
    ) -> bool:
        """截图使用切换前的原矩形，落位和置前合在同一回调里。"""
        from wm.ui.stack_preview import screenshot_allowed

        by_hwnd = {w.hwnd: w for w in candidates}
        target_win = by_hwnd[target.hwnd]
        return self._ensure_stack_transition().play_transition(
            target.hwnd,
            target_win.rect,
            target.rect,
            lambda: self._commit_stack_target(target, by_hwnd),
            animated=screenshot_allowed(target_win.process_name, self.settings.local_only_apps),
            on_settled=lambda: self._refresh_stack_dock(target, by_hwnd),
        )

    def _commit_stack_target(
        self, target: StackCycleTarget, by_hwnd: dict[int, WindowInfo]
    ) -> bool:
        target_win = by_hwnd[target.hwnd]
        started_at = time.perf_counter()
        friendly = _friendly_window_name(target_win)
        log_id = _log_window_id(target_win)

        needs_resize = target_win.rect != target.rect or winapi.is_window_maximized(target.hwnd)
        if needs_resize:
            self._undo_stack.push([target_win])
            try:
                winapi.set_window_rect(target.hwnd, target.rect)
            except WindowAccessDenied:
                self._undo_stack.discard_top()
                logger.warning("叠放轮换调整尺寸被权限拒绝: %s (hwnd=0x%X)", log_id, target.hwnd)
                self._tray.show_message(
                    APP_NAME,
                    f"无法调整「{friendly}」：该窗口可能以管理员权限运行",
                    kind=NotifyKind.ERROR,
                )
                return False
            except (OSError, ValueError) as exc:
                self._undo_stack.discard_top()
                logger.warning("叠放轮换调整尺寸失败: %s (hwnd=0x%X): %s", log_id, target.hwnd, exc)
                return False

        winapi.activate_window(target.hwnd)
        elapsed_ms = (time.perf_counter() - started_at) * 1000.0
        logger.info(
            "叠放轮换完成: %s (hwnd=0x%X, %d/%d) -> %dx%d @ (%d, %d), 耗时 %.2f ms",
            log_id,
            target.hwnd,
            target.index + 1,
            len(target.group),
            target.rect.width,
            target.rect.height,
            target.rect.x,
            target.rect.y,
            elapsed_ms,
        )
        return True

    def _refresh_stack_dock(self, target: StackCycleTarget, by_hwnd: dict[int, WindowInfo]) -> None:
        if self._shutdown_done:
            return
        # 过渡层已经收起，坞再根据落位后的组矩形定位。
        by_hwnd[target.hwnd] = replace(by_hwnd[target.hwnd], rect=target.rect)
        self._show_stack_dock(target.group, target.hwnd, by_hwnd)
        if self._stack_dock is not None and self._stack_preview is None:
            from wm.ui.stack_preview import StackCaptures, StackPreview

            if self._stack_captures is None:
                self._stack_captures = StackCaptures()
            self._stack_preview = StackPreview(
                self._stack_dock, self._stack_captures, lambda: self.settings.local_only_apps
            )
        if self._stack_preview is not None:
            self._stack_preview.set_windows([by_hwnd[h] for h in target.group if h in by_hwnd])

    def _show_stack_dock(
        self, group: tuple[int, ...], current: int, by_hwnd: dict[int, WindowInfo]
    ) -> None:
        """显示 / 刷新叠放切换坞；失败只记日志，不能影响切换本身。"""
        try:
            wins = [by_hwnd[h] for h in group if h in by_hwnd]
            if len(wins) < 2:
                return
            from wm.ui.stack_dock import StackDock, make_item

            if self._stack_dock is None:
                self._stack_dock = StackDock(self.pick_stack_window_deferred)
                self._stack_dock_timer.timeout.connect(self._poll_stack_dock)
            items = [
                make_item(w.hwnd, _friendly_window_name(w), w.process_name or w.class_name)
                for w in wins
            ]
            dock = self._stack_dock
            dock.set_items(items, current)
            self._stack_dock_group = tuple(w.hwnd for w in wins)
            rects = [w.rect for w in wins]
            dock.place(rects, wins[0].monitor.work_area)
            self._stack_dock_timer.start()
        except Exception:
            logger.exception("显示叠放切换坞失败")

    def pick_stack_window_deferred(self, hwnd: int) -> None:
        """坞的点击 / 滚轮回调：延后到下一事件循环再动窗口，避免在绘制事件里重入。"""
        QTimer.singleShot(0, lambda: self.pick_stack_window(hwnd))

    def _poll_stack_dock(self) -> None:
        """前台窗口离开叠放组（或组已拆散）后收起坞。"""
        dock = self._stack_dock
        if dock is None or not dock.isVisible():
            self._stack_dock_timer.stop()
            return
        if dock.underMouse():
            return
        fg = winapi.get_foreground_window()
        if fg is None or fg.hwnd not in self._stack_dock_group:
            dock.hide()
            self._stack_dock_timer.stop()

    @property
    def hotkeys_paused(self) -> bool:
        """全局热键是否处于暂停（托盘“暂停”开关的状态）。"""
        return self._hotkeys.paused

    def set_paused_from_panel(self, paused: bool) -> None:
        """设置面板里的“暂停/恢复”按钮：和托盘菜单保持同一份状态。"""
        self._tray.set_paused(paused)
        self.on_pause_toggled(paused)

    def on_pause_toggled(self, paused: bool) -> None:
        """响应托盘“暂停 / 恢复”切换并同步热键管理器状态。

        暂停时同时取消进行中的探测并收尾提示卡片：暂停后临时热键（Esc、方向键）
        也会被忽略，不能让用户卡在探测或微调里。
        """
        self._hotkeys.set_paused(paused)
        if paused:
            self._probe.on_paused()
        logger.info("全局热键状态已切换: %s", "已暂停" if paused else "已恢复")

    def shutdown(self) -> None:
        """幂等释放热键、隐藏托盘图标并关闭数据库存储连接。"""
        if self._shutdown_done:
            return
        self._shutdown_done = True
        self._privacy_cleanup_timer.stop()  # 先于学习器关闭，避免回调再访问已关闭的库
        with self._privacy_cleanup_lock:
            self._privacy_cleanup_pending = None
            cleanup_thread = self._privacy_cleanup_thread
        if self._stack_transition is not None:
            self._stack_transition.cancel()
        if self._stack_dock is not None:
            self._stack_dock.hide()
            self._stack_dock.deleteLater()
            self._stack_dock = None
            self._stack_preview = None
        self._stack_dock_timer.stop()
        if self._capsule is not None:
            self._capsule.shutdown()
            self._capsule = None
        if self._notify_renderer is not None:
            self._notify_renderer.uninstall()
            self._notify_renderer = None
        self._close_onboarding()
        if self._stack_captures is not None:
            self._stack_captures.shutdown()
        logger.info("正在清理探测、热键、托盘与存储连接...")
        # 必须最先处理：取消探测（工作线程会还原窗口）并收尾提示卡片，此时数据库还开着
        try:
            self._probe.shutdown()
        except Exception:
            logger.exception("结束自动探测时发生异常")
        self._video_hint.stop()
        try:
            if self._observer is not None:
                self._observer.stop()  # 先于 arrange.shutdown：后者会关闭学习器的数据库
                self._observer = None
        except Exception:
            logger.exception("停止日常摆放观察时发生异常")
        if cleanup_thread is not None and cleanup_thread.is_alive():
            cleanup_thread.join(timeout=5.0)
        try:
            self._arrange.shutdown()
        except Exception:
            logger.exception("结束多窗口排布运行器时发生异常")
        try:
            self._hotkeys.unregister_all()
        except Exception:
            logger.exception("注销全局热键时发生异常")
        try:
            self._tray.hide()
        except Exception:
            logger.exception("隐藏托盘图标时发生异常")
        try:
            self._store.close()
        except Exception:
            logger.exception("关闭配置存储库时发生异常")

    def on_quit_requested(self) -> None:
        """响应托盘“退出”菜单项：先清理资源再退出事件循环。"""
        self.shutdown()
        self._quit_callback()


_hang_log_file: Any = None  # 看门狗的日志文件句柄（进程生命周期内保持打开）
_HANG_SECONDS = 8


def _uninstall_hang_watchdog() -> None:
    """取消并清理卡死看门狗定时器与日志文件句柄（幂等）。

    为什么必须清理：``faulthandler.dump_traceback_later`` 在后台线程直接遍历解释器帧栈，
    如果 ``main()`` 退出后（尤其在测试套件里）没有取消定时器并关闭文件，8 秒后到期会在
    ``pytest`` 后续纯 Python 计算期间从无 GIL 的后台线程读取正在修改的栈帧，偶发触发崩溃。
    """
    global _hang_log_file  # noqa: PLW0603 - 进程级单例
    with contextlib.suppress(Exception):
        import faulthandler

        faulthandler.cancel_dump_traceback_later()
    timers = list(_hang_timer_holder)
    _hang_timer_holder.clear()
    for timer in timers:
        # 退出阶段 Qt 对象可能已随 QApplication 析构，忽略 RuntimeError
        with contextlib.suppress(RuntimeError):
            timer.stop()
    log_file = _hang_log_file
    _hang_log_file = None
    if log_file is not None:
        with contextlib.suppress(Exception):
            log_file.close()


def _install_hang_watchdog(path: Path) -> None:
    """界面线程卡死 8 秒以上时，把所有线程的调用栈写进 ``awm-hang.log``（排查“卡死”用）。

    做法：``faulthandler.dump_traceback_later`` 设一个 8 秒的定时炸弹，界面线程每秒重置一次；
    界面线程正常运转时永远不会爆，卡住了就会从后台线程把栈写出来。失败不影响程序运行。
    """
    global _hang_log_file  # noqa: PLW0603 - 进程级单例
    _uninstall_hang_watchdog()
    try:
        import faulthandler

        _hang_log_file = path.open("a", encoding="utf-8")
        timer = QTimer()
        timer.setInterval(1000)

        def rearm() -> None:
            if _hang_log_file is None or getattr(_hang_log_file, "closed", False):
                return
            faulthandler.cancel_dump_traceback_later()
            faulthandler.dump_traceback_later(_HANG_SECONDS, repeat=False, file=_hang_log_file)

        timer.timeout.connect(rearm)
        timer.start()
        rearm()
        _hang_timer_holder.append(timer)
    except Exception:  # noqa: BLE001 - 诊断工具不能拖垮主程序
        logger.warning("卡死看门狗启动失败", exc_info=True)


_hang_timer_holder: list[QTimer] = []


def main() -> None:
    """启动自适应窗口管理器托盘应用。

    严格按顺序初始化：
    1. 最先启用 Per-Monitor DPI V2 感知（必须在创建 ``QApplication`` 之前）；
    2. 初始化控制台与本地文件日志；
    3. 获取 Windows 命名互斥量，若已有实例在运行则记录日志并直接退出；
    4. 创建 ``QApplication`` 并关闭“最后一个窗口关闭即退出”行为；
    5. 初始化存储库、撤销栈、托盘与全局热键并进入主事件循环；
    6. 在 ``finally`` 中兜底释放热键、托盘、数据库连接与单实例互斥量。

    Returns:
        None。
    """
    # 1. 最先调用 DPI 感知，确保所有坐标与窗口尺寸均为真实物理像素
    winapi.enable_dpi_awareness()

    # 2. 初始化日志（控制台 + %LOCALAPPDATA%\AdaptiveWM\awm.log）
    log_path = configure_logging()

    # --quit 不启动应用，只通知旧实例退出
    if "--quit" in sys.argv[1:]:
        _request_running_instance_quit()
        return

    # 3. 单实例保护：已有实例运行时直接退出，避免托盘图标与热键重复注册
    guard = SingleInstanceGuard()
    if not guard.acquire():
        logger.info("检测到自适应窗口管理器已在运行，本次启动直接退出。")
        _notify_existing_instance()
        return

    controller: AppController | None = None
    store: ProfileStore | None = None
    hotkeys: HotkeyManager | None = None
    tray: TrayController | None = None
    instance_server: InstanceServer | None = None

    try:
        logger.info("自适应窗口管理器启动中，日志文件: %s", log_path)

        # 4. 创建 Qt 应用并允许无主窗口常驻托盘
        app = QApplication(sys.argv)
        splash = start_launch_splash()
        app.setQuitOnLastWindowClosed(False)
        _install_hang_watchdog(log_path.parent / "awm-hang.log")
        # 安装 Fluent 主题（Fusion 基础样式 + 全局样式表）并设置品牌图标；
        # 必须早于任何窗口 / 托盘菜单的创建，它们构造时就会读取当前主题
        ensure_installed(app)
        app.setWindowIcon(app_icon())

        # 5. 初始化核心模块与业务控制器（全部在主线程使用）
        store = ProfileStore()
        undo_stack = UndoStack()
        tray = TrayController()
        hotkeys = HotkeyManager(app)
        settings = load_settings()
        if settings.hotkey_migration_notice:
            # 迁移后的新默认键立即写回磁盘，同时保留标记供设置面板首次提示一次
            try:
                save_settings(settings)
            except OSError:
                logger.warning("写回迁移后的默认快捷键配置失败（忽略）")
        controller = AppController(
            store=store,
            undo_stack=undo_stack,
            tray=tray,
            hotkeys=hotkeys,
            quit_callback=app.quit,
            settings=settings,
        )

        # 设置面板后端很轻，立刻构造以从启动时刻准确计 uptime；
        # 窗口本体与 5 个页面等到首次双击托盘 / 点菜单 / 再次启动程序时再延迟导入和构建
        from wm.app_panel import AppPanelBackend

        panel_backend = AppPanelBackend(
            store=store,
            history=controller.history,
            settings=settings,
            db_path=default_db_path(),
            log_path=log_path,
            settings_path=default_settings_path(),
            hotkey_status=controller.hotkey_status,
            is_paused=lambda: controller.hotkeys_paused,
            is_probing=lambda: controller.probe_flow.busy,
            set_paused=controller.set_paused_from_panel,
            apply_settings=controller.apply_settings,
            apply_transaction=controller._apply_settings_transaction,
            list_windows=winapi.list_visible_windows,
            start_reprobe=controller.reprobe_window,
            get_learner=controller.learner,
            probe_combo_fn=controller.probe_hotkey_combo,
            suggest_alternatives_fn=controller.suggest_hotkey_alternatives,
            suspend_for_recording=controller.suspend_hotkeys_for_recording,
            resume_after_recording=controller.resume_hotkeys_after_recording,
        )
        settings_window: Any = None

        def _show_settings() -> None:
            nonlocal settings_window
            if settings_window is None:
                window_cls = SettingsWindow
                if window_cls is None:
                    from wm.ui.settings_window import SettingsWindow as _SettingsWindow

                    window_cls = _SettingsWindow
                settings_window = window_cls(panel_backend)
            settings_window.show_and_raise()

        controller.set_open_settings_handler(_show_settings)
        tray.settings_requested.connect(_show_settings)
        instance_server = InstanceServer(app)
        if instance_server.listen():
            instance_server.activated.connect(_show_settings)
            instance_server.quit_requested.connect(controller.on_quit_requested)
        else:
            logger.warning("单实例激活通道启动失败：再次启动程序将无法自动弹出设置面板")

        # 6. 连接托盘信号、显示托盘图标并注册快捷键
        controller.wire_signals()
        tray.show()
        controller.start_notifications()  # 先于热键注册：占用提示要能走统一通知
        controller.register_default_hotkeys()
        controller.start_capsule()
        controller.start_onboarding()
        controller.start_privacy_cleanup()
        controller.sync_observer()
        controller.start_video_hint()
        _prewarm_uia()

        finish_launch_splash(splash)
        logger.info("自适应窗口管理器已就绪，进入主事件循环。")
        app.exec()
    except Exception:
        # 无控制台启动时异常不会显示出来，必须写进日志才查得到
        logger.exception("程序启动或运行中发生未处理异常")
        raise
    finally:
        # 兜底清理：无论正常退出还是启动中途异常，确保全部系统资源被释放
        _uninstall_hang_watchdog()
        if instance_server is not None:
            instance_server.close()
        if controller is not None:
            controller.shutdown()
        else:
            if hotkeys is not None:
                hotkeys.unregister_all()
            if tray is not None:
                tray.hide()
            if store is not None:
                store.close()
        guard.release()
        logger.info("自适应窗口管理器已退出。")


if __name__ == "__main__":
    main()
