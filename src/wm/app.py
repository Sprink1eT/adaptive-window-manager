"""应用程序主入口模块。

按规范在最早期启用 Per-Monitor DPI V2 感知，初始化日志与单实例互斥锁，
随后串联系统托盘、全局快捷键、窗口控制与 SQLite 配置缓存，提供阶段 1 的
“手动记忆尺寸 + 一键恢复 + 撤销安全网”日常可用版本。

对应 ``pyproject.toml`` 中的控制台脚本入口 ``awm = "wm.app:main"``。
"""

from __future__ import annotations

import ctypes
import logging
import os
import sys
import time
from collections.abc import Callable
from ctypes import wintypes
from pathlib import Path
from typing import Final

from PySide6.QtCore import QTimer
from PySide6.QtWidgets import QApplication

from wm import winapi
from wm.hotkey import (
    DEFAULT_HOTKEY_FIT,
    DEFAULT_HOTKEY_REPROBE,
    DEFAULT_HOTKEY_SAVE,
    DEFAULT_HOTKEY_UNDO,
    HotkeyManager,
)
from wm.store import ProfileStore, make_key
from wm.tray import TrayController
from wm.types import Anchor, Profile, ProfileSource, Rect, WindowInfo
from wm.winapi import UndoStack, WindowAccessDenied

logger = logging.getLogger(__name__)

# 应用基础常量
APP_NAME: Final[str] = "自适应窗口管理器"
_APP_DIR_NAME: Final[str] = "AdaptiveWM"
_LOG_FILENAME: Final[str] = "awm.log"

# Windows 命名互斥量常量
SINGLE_INSTANCE_MUTEX_NAME: Final[str] = "Local\\AdaptiveWindowManager_SingleInstance"
ERROR_ALREADY_EXISTS: Final[int] = 183

# 托盘气泡提示文案
MSG_NO_PROFILE: Final[str] = "还没有记录，先按 Ctrl+Alt+S 保存"
MSG_REPROBE_PLACEHOLDER: Final[str] = "自动探测将在阶段 2 启用，当前请先按 Ctrl+Alt+S 保存"
MSG_NO_TARGET_WINDOW: Final[str] = "未找到可操作的目标窗口"
MSG_RESTORE_BEFORE_SAVE: Final[str] = "请先还原窗口再保存"
MSG_UNDO_EMPTY: Final[str] = "没有可撤销的记录"
MSG_UNDO_DONE: Final[str] = "已撤销上一步窗口调整"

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
    """生成简短易读的窗口/应用名称，用于托盘气泡提示。"""
    proc = win.process_name.strip().lower()
    if proc in _FRIENDLY_APP_NAMES:
        return _FRIENDLY_APP_NAMES[proc]
    if proc:
        return proc[:-4] if proc.endswith(".exe") and len(proc) > 4 else proc
    title = win.title.strip()
    if title:
        return title if len(title) <= 20 else f"{title[:20]}…"
    return "当前窗口"


def _defer_to_event_loop(callback: Callable[[], object]) -> Callable[[], None]:
    """将热键回调包装为 ``QTimer.singleShot(0, ...)``，避免在 ``nativeEventFilter`` 内重入阻塞。"""

    def _wrapped() -> None:
        QTimer.singleShot(0, callback)

    return _wrapped


class AppController:
    """阶段 1 核心业务控制器，在 Qt 主线程内串联热键、托盘、存储与窗口控制。

    注意：``ProfileStore`` 的 SQLite 连接非线程安全，本控制器所有方法均应在 Qt 主线程调用。
    """

    def __init__(
        self,
        *,
        store: ProfileStore,
        undo_stack: UndoStack,
        tray: TrayController,
        hotkeys: HotkeyManager,
        quit_callback: Callable[[], None],
    ) -> None:
        self._store = store
        self._undo_stack = undo_stack
        self._tray = tray
        self._hotkeys = hotkeys
        self._quit_callback = quit_callback
        self._shutdown_done: bool = False

    def wire_signals(self) -> None:
        """连接托盘图标信号到控制器槽函数。"""
        self._tray.fit_requested.connect(self.fit_window_by_hwnd)
        self._tray.pause_toggled.connect(self.on_pause_toggled)
        self._tray.quit_requested.connect(self.on_quit_requested)

    def register_default_hotkeys(self) -> list[str]:
        """注册阶段 1 默认全局快捷键，失败时通过托盘气泡提示用户。

        所有热键回调均通过 ``QTimer.singleShot(0, ...)`` 延后到下一事件循环拍执行，
        避免在 Win32 ``WM_HOTKEY`` 原生消息过滤器内执行窗口操作或弹窗导致重入阻塞。

        Returns:
            注册失败的热键描述列表（全部成功时为空列表）。
        """
        specs: tuple[tuple[str, str, str, Callable[[], object]], ...] = (
            ("fit", DEFAULT_HOTKEY_FIT, "一键适配", self.fit_foreground),
            ("save", DEFAULT_HOTKEY_SAVE, "记住当前尺寸", self.save_foreground),
            ("undo", DEFAULT_HOTKEY_UNDO, "撤销", self.undo_last),
            ("reprobe", DEFAULT_HOTKEY_REPROBE, "重新探测", self.reprobe_placeholder),
        )

        failed: list[str] = []
        for name, combo, label, callback in specs:
            ok = self._hotkeys.register(name, combo, _defer_to_event_loop(callback))
            if ok:
                logger.info("快捷键注册成功: %s (%s)", label, combo)
            else:
                desc = f"{label} ({combo})"
                failed.append(desc)
                logger.warning("快捷键注册失败（可能已被其他程序占用）: %s", desc)

        if failed:
            self._tray.show_message(
                APP_NAME,
                f"以下快捷键注册失败（可能已被占用）：{', '.join(failed)}",
            )
        return failed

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

    def _fit_window(self, win: WindowInfo, *, started_at: float) -> bool:
        """执行查缓存、压撤销栈并恢复窗口尺寸的核心流程。"""
        friendly = _friendly_window_name(win)
        key = make_key(win)
        profile = self._store.get(key)
        if profile is None:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.info(
                "一键适配未命中缓存: %s (process=%s, class=%s, res=%s, dpi=%d), 耗时 %.2f ms",
                friendly,
                key.process_name,
                key.class_name,
                key.resolution,
                key.dpi,
                elapsed_ms,
            )
            self._tray.show_message(APP_NAME, MSG_NO_PROFILE)
            return False

        try:
            target_rect = compute_target_rect(win, profile)
        except ValueError as exc:
            logger.warning("计算目标矩形失败（%s）: %s", friendly, exc)
            self._tray.show_message(APP_NAME, f"无法适配「{friendly}」：保存的尺寸无效")
            return False

        # 硬性规则：移动或缩放窗口前必须先将原始矩形与显示状态压入撤销栈
        self._undo_stack.push([win])
        try:
            winapi.set_window_rect(win.hwnd, target_rect)
        except WindowAccessDenied:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.warning(
                "一键适配被权限拒绝（可能为提权窗口）: %s (hwnd=0x%X), 耗时 %.2f ms",
                friendly,
                win.hwnd,
                elapsed_ms,
            )
            self._tray.show_message(
                APP_NAME,
                f"无法调整「{friendly}」：该窗口可能以管理员权限运行",
            )
            return False
        except (OSError, ValueError) as exc:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.warning(
                "一键适配执行失败: %s (hwnd=0x%X), 耗时 %.2f ms, 错误: %s",
                friendly,
                win.hwnd,
                elapsed_ms,
                exc,
            )
            self._tray.show_message(APP_NAME, f"调整「{friendly}」失败，请稍后重试")
            return False

        elapsed_ms = (time.perf_counter() - started_at) * 1000.0
        logger.info(
            "一键适配完成: %s (hwnd=0x%X) -> %dx%d @ (%d, %d), source=%s, 耗时 %.2f ms",
            friendly,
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
            self._tray.show_message(APP_NAME, MSG_RESTORE_BEFORE_SAVE)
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
            friendly,
            key.process_name,
            key.class_name,
            key.resolution,
            key.dpi,
            profile.width,
            profile.height,
            elapsed_ms,
        )
        self._tray.show_message(APP_NAME, f"已记住 {friendly} {profile.width}×{profile.height}")
        return True

    def undo_last(self) -> bool:
        """响应 ``Ctrl+Alt+Z``：从撤销栈恢复最近一次窗口位置、尺寸与显示状态。"""
        started_at = time.perf_counter()
        try:
            restored = self._undo_stack.pop_and_restore()
        except WindowAccessDenied as exc:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.warning("撤销被权限拒绝（hwnd=0x%X）, 耗时 %.2f ms", exc.hwnd, elapsed_ms)
            self._tray.show_message(APP_NAME, "无法撤销：目标窗口可能以管理员权限运行")
            return False
        except (OSError, ValueError) as exc:
            elapsed_ms = (time.perf_counter() - started_at) * 1000.0
            logger.warning("撤销失败, 耗时 %.2f ms, 错误: %s", elapsed_ms, exc)
            self._tray.show_message(APP_NAME, "撤销失败，请查看日志")
            return False

        elapsed_ms = (time.perf_counter() - started_at) * 1000.0
        if restored:
            logger.info("撤销成功, 耗时 %.2f ms", elapsed_ms)
            self._tray.show_message(APP_NAME, MSG_UNDO_DONE)
            return True

        logger.info("撤销跳过：撤销栈为空, 耗时 %.2f ms", elapsed_ms)
        self._tray.show_message(APP_NAME, MSG_UNDO_EMPTY)
        return False

    def reprobe_placeholder(self) -> None:
        """响应 ``Ctrl+Alt+Shift+F``：阶段 1 占位气泡提示，阶段 2 接入自动探测。"""
        logger.info("收到重新探测快捷键（阶段 1 占位提示）")
        self._tray.show_message(APP_NAME, MSG_REPROBE_PLACEHOLDER)

    def on_pause_toggled(self, paused: bool) -> None:
        """响应托盘“暂停 / 恢复”切换并同步热键管理器状态。"""
        self._hotkeys.set_paused(paused)
        logger.info("全局热键状态已切换: %s", "已暂停" if paused else "已恢复")

    def shutdown(self) -> None:
        """幂等释放热键、隐藏托盘图标并关闭数据库存储连接。"""
        if self._shutdown_done:
            return
        self._shutdown_done = True
        logger.info("正在清理热键、托盘与存储连接...")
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

    # 3. 单实例保护：已有实例运行时直接退出，避免托盘图标与热键重复注册
    guard = SingleInstanceGuard()
    if not guard.acquire():
        logger.info("检测到自适应窗口管理器已在运行，本次启动直接退出。")
        return

    controller: AppController | None = None
    store: ProfileStore | None = None
    hotkeys: HotkeyManager | None = None
    tray: TrayController | None = None

    try:
        logger.info("自适应窗口管理器启动中，日志文件: %s", log_path)

        # 4. 创建 Qt 应用并允许无主窗口常驻托盘
        app = QApplication(sys.argv)
        app.setQuitOnLastWindowClosed(False)

        # 5. 初始化核心模块与业务控制器（全部在主线程使用）
        store = ProfileStore()
        undo_stack = UndoStack()
        tray = TrayController()
        hotkeys = HotkeyManager(app)
        controller = AppController(
            store=store,
            undo_stack=undo_stack,
            tray=tray,
            hotkeys=hotkeys,
            quit_callback=app.quit,
        )

        # 6. 连接托盘信号、显示托盘图标并注册默认快捷键
        controller.wire_signals()
        tray.show()
        controller.register_default_hotkeys()

        logger.info("自适应窗口管理器已就绪，进入主事件循环。")
        app.exec()
    finally:
        # 兜底清理：无论正常退出还是启动中途异常，确保全部系统资源被释放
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
