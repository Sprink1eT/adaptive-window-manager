"""自动探测的完整流程（状态机），由 ``wm.app.AppController`` 调用。

状态只有三种，同一时刻只处于其中一种::

    空闲 ──start()──▶ 探测中 ──结果 ok──▶ 等待确认（提示卡片）──保留 / 撤销──▶ 空闲
                        │                      │
                        │ 取消 / 失败           └──微调──▶ 微调中 ──Enter / Esc──▶ 空闲
                        ▼
                       空闲（气泡说明原因）

缓存写入规则（为什么这样设计）：

- 探测完成时**不写缓存**：用户可能马上点“撤销”，结果不该留下。
- 只有用户“保留”（点按钮或 8 秒自动保留）才写 AUTO 配置。
- 微调后按 Enter 写 MANUAL 配置（KEEP 锚点），下次 Ctrl+Alt+F 会优先用它。
- “撤销”恢复探测前的尺寸，什么都不写。

撤销栈：开始探测前把窗口原状态压入应用的撤销栈。用户“保留”后再按 Ctrl+Alt+Z
就能回到探测前的尺寸；取消 / 失败 / 撤销时这条记录会被弹出，避免之后重复撤销。
"""

from __future__ import annotations

import logging
import time
from collections.abc import Callable
from dataclasses import dataclass, replace
from functools import partial
from typing import TYPE_CHECKING, Protocol

from PySide6.QtCore import QTimer

from wm.prober import ProbeResult
from wm.store import make_key
from wm.types import Anchor, Profile, ProfileKey, ProfileSource, Rect, WindowInfo
from wm.ui.geometry import fine_tune_rect
from wm.ui.probe_runner import ProbeRunner
from wm.ui.probe_ui import ProbeUi
from wm.ui.texts import (
    MSG_PROBE_CANCELLED,
    MSG_PROBE_FAILED,
    MSG_PROBE_MINIMIZED,
    MSG_PROBE_NO_FEASIBLE,
    MSG_PROBE_START_FAILED,
    format_size,
    format_toast_text,
)
from wm.ui.toast import DEFAULT_TIMEOUT_MS

if TYPE_CHECKING:
    from wm.hotkey import HotkeyManager
    from wm.store import ProfileStore
    from wm.winapi import UndoStack

logger = logging.getLogger(__name__)

# 探测期间临时注册的取消键（只在探测进行时存在）
CANCEL_HOTKEY_NAME = "probe_cancel"
CANCEL_HOTKEY_COMBO = "Esc"

# 微调期间临时注册的按键：(名字, 组合键, 宽度变化, 高度变化)。
# 方向键的效果像拖动窗口右下角：← 变窄、→ 变宽、↑ 变矮、↓ 变高。
FINE_TUNE_STEP_PX = 10
FINE_TUNE_FINE_STEP_PX = 1
FINE_TUNE_NUDGES: tuple[tuple[str, str, int, int], ...] = (
    ("fine_left", "Left", -FINE_TUNE_STEP_PX, 0),
    ("fine_right", "Right", FINE_TUNE_STEP_PX, 0),
    ("fine_up", "Up", 0, -FINE_TUNE_STEP_PX),
    ("fine_down", "Down", 0, FINE_TUNE_STEP_PX),
    ("fine_shift_left", "Shift+Left", -FINE_TUNE_FINE_STEP_PX, 0),
    ("fine_shift_right", "Shift+Right", FINE_TUNE_FINE_STEP_PX, 0),
    ("fine_shift_up", "Shift+Up", 0, -FINE_TUNE_FINE_STEP_PX),
    ("fine_shift_down", "Shift+Down", 0, FINE_TUNE_FINE_STEP_PX),
)
FINE_TUNE_SAVE_NAME = "fine_enter"
FINE_TUNE_BACK_NAME = "fine_esc"

DEFAULT_SHUTDOWN_WAIT_S = 3.0


class WindowOps(Protocol):
    """流程需要的窗口操作（真实实现走 ``wm.winapi``，测试可替换）。"""

    def is_minimized(self, hwnd: int) -> bool: ...

    def set_rect(self, hwnd: int, rect: Rect) -> None: ...

    def read_rect(self, hwnd: int) -> Rect | None: ...


class WinapiWindowOps:
    """基于 ``wm.winapi`` 的窗口操作；延迟导入，保证本模块在 Linux 上也能导入。"""

    def is_minimized(self, hwnd: int) -> bool:
        from wm import winapi

        return winapi.is_window_minimized(hwnd)

    def set_rect(self, hwnd: int, rect: Rect) -> None:
        from wm import winapi

        winapi.set_window_rect(hwnd, rect)

    def read_rect(self, hwnd: int) -> Rect | None:
        from wm import winapi

        try:
            return winapi.get_window_info(hwnd).rect
        except (OSError, ValueError):
            return None


def defer_to_event_loop(callback: Callable[[], object]) -> Callable[[], None]:
    """把热键回调推迟到下一轮事件循环执行（与 ``wm.app`` 的做法一致）。

    热键回调是在 Win32 原生消息过滤器里被调用的，在那里直接改窗口尺寸或弹窗
    可能造成重入；``QTimer.singleShot(0, ...)`` 让它在过滤器返回之后再执行。
    """

    def _wrapped() -> None:
        QTimer.singleShot(0, callback)

    return _wrapped


@dataclass
class _Job:
    """一次正在进行的探测。"""

    win: WindowInfo
    key: ProfileKey
    reprobe: bool


@dataclass
class _Pending:
    """探测成功、等待用户确认的结果。``fine_rect`` 不为 ``None`` 表示正在微调。"""

    win: WindowInfo
    key: ProfileKey
    reprobe: bool
    profile: Profile
    original: Rect
    best: Rect
    fine_rect: Rect | None = None


class ProbeFlow:
    """探测 → 结果提示 → 保留 / 撤销 / 微调 的流程控制器（只在 Qt 主线程使用）。"""

    def __init__(
        self,
        *,
        store: ProfileStore,
        undo_stack: UndoStack,
        hotkeys: HotkeyManager,
        notify: Callable[[str], None],
        runner: ProbeRunner | None = None,
        ui: ProbeUi | None = None,
        window_ops: WindowOps | None = None,
        friendly_name: Callable[[WindowInfo], str] | None = None,
        toast_timeout_ms: int = DEFAULT_TIMEOUT_MS,
        shutdown_wait_s: float = DEFAULT_SHUTDOWN_WAIT_S,
        defer: Callable[[Callable[[], object]], Callable[[], None]] = defer_to_event_loop,
    ) -> None:
        """
        Args:
            store: 配置缓存。
            undo_stack: 应用共用的撤销栈（Ctrl+Alt+Z 用的同一个）。
            hotkeys: 热键管理器，用来临时注册 Esc / 方向键 / Enter。
            notify: 弹托盘气泡的函数，参数是正文。
            runner: 后台探测执行器；默认新建 ``ProbeRunner``。
            ui: 浮层与提示卡片；默认新建 ``ProbeUi``。
            window_ops: 窗口操作；默认 ``WinapiWindowOps``。
            friendly_name: 把窗口变成气泡里的简短名字（默认用进程名）。
            toast_timeout_ms: 提示卡片自动保留的倒计时，单位：毫秒。
            shutdown_wait_s: 退出时最多等待探测线程结束的秒数。
            defer: 包装临时热键回调的函数（测试里可换成直接调用）。
        """
        self._store = store
        self._undo = undo_stack
        self._hotkeys = hotkeys
        self._notify = notify
        self._runner = runner if runner is not None else ProbeRunner()
        self._ui = ui if ui is not None else ProbeUi()
        self._ops: WindowOps = window_ops if window_ops is not None else WinapiWindowOps()
        self._friendly = friendly_name or (lambda w: w.process_name or "当前窗口")
        self._toast_timeout_ms = toast_timeout_ms
        self._shutdown_wait_s = shutdown_wait_s
        self._defer = defer

        self._job: _Job | None = None
        self._pending: _Pending | None = None
        self._cancel_registered = False
        self._fine_names: list[str] = []
        self._shut_down = False

        self._runner.progress.connect(self._on_progress)
        self._runner.finished.connect(self._on_finished)
        self._runner.failed.connect(self._on_failed)
        self._ui.keep_requested.connect(self._on_keep_requested)
        self._ui.undo_requested.connect(self.undo_pending)
        self._ui.fine_tune_requested.connect(self._on_fine_tune_requested)
        self._ui.save_requested.connect(self._on_fine_tune_save)
        self._ui.back_requested.connect(self._on_fine_tune_back)

    # -- 状态查询 ----------------------------------------------------------

    @property
    def busy(self) -> bool:
        """是否正在探测（此时其他改窗口的操作都应忽略）。"""
        return self._job is not None

    @property
    def has_pending(self) -> bool:
        """是否有等待用户确认的结果（提示卡片或微调正在显示）。"""
        return self._pending is not None

    @property
    def fine_tuning(self) -> bool:
        """是否处于微调模式。"""
        return self._pending is not None and self._pending.fine_rect is not None

    # -- 开始 / 取消 -------------------------------------------------------

    def start(self, win: WindowInfo, *, reprobe: bool) -> bool:
        """对 ``win`` 开始自动探测。

        Args:
            win: 目标窗口快照。
            reprobe: 是否来自“重新探测”（忽略缓存）。决定保留时是否删除 MANUAL 配置。

        Returns:
            已开始探测返回 ``True``；被忽略或被拒绝返回 ``False``。
        """
        if self._shut_down:
            return False
        if self._job is not None or self._runner.running:
            logger.info("已有探测在进行，忽略新的探测请求 (hwnd=0x%X)", win.hwnd)
            return False

        # 上一张提示卡片按“保留”收尾（只允许同时存在一张）
        self.finalize_pending()

        if win.rect.width <= 0 or win.rect.height <= 0 or self._ops.is_minimized(win.hwnd):
            logger.info("拒绝探测最小化窗口 (hwnd=0x%X)", win.hwnd)
            self._notify(MSG_PROBE_MINIMIZED)
            return False

        key = make_key(win)
        # 撤销安全网：改尺寸之前先记下原状态（含最大化状态），保留后 Ctrl+Alt+Z 能回到这里
        try:
            self._undo.push([win])
        except Exception:
            logger.exception("探测前压入撤销栈失败 (hwnd=0x%X)", win.hwnd)
            self._notify(MSG_PROBE_START_FAILED)
            return False

        # 先登记状态再启动：假执行器可能在 start() 里就同步回调 finished
        self._job = _Job(win=win, key=key, reprobe=reprobe)
        self._register_cancel_hotkey()
        self._safe_ui(lambda: self._ui.show_progress(win.rect, 0, self._runner.max_steps))
        logger.info(
            "开始自动探测: %s (hwnd=0x%X, %s, 起始 %s, 重新探测=%s)",
            self._friendly(win),
            win.hwnd,
            win.process_name,
            format_size(win.rect),
            reprobe,
        )
        if not self._runner.start(win):
            logger.warning("探测执行器拒绝启动 (hwnd=0x%X)", win.hwnd)
            self._end_job()
            self._drop_undo_entry()
            self._notify(MSG_PROBE_START_FAILED)
            return False
        return True

    def cancel(self) -> None:
        """取消正在进行的探测（Esc 热键、暂停、退出都会调用）。"""
        if self._job is None:
            return
        logger.info("请求取消探测 (hwnd=0x%X)", self._job.win.hwnd)
        self._runner.cancel()

    # -- 探测执行器回调（主线程） -------------------------------------------

    def _on_progress(self, step: int, max_steps: int, rect: Rect) -> None:
        if self._job is None:
            return
        self._safe_ui(lambda: self._ui.show_progress(rect, step, max_steps))

    def _on_finished(self, win: WindowInfo, result: ProbeResult) -> None:
        job = self._end_job()
        if job is None or self._shut_down:
            return
        if result.status == "ok" and result.profile is not None and result.best_rect is not None:
            self._pending = _Pending(
                win=job.win,
                key=job.key,
                reprobe=job.reprobe,
                profile=result.profile,
                original=result.original_rect,
                best=result.best_rect,
            )
            text = format_toast_text(result.original_rect, result.best_rect)
            logger.info(
                "探测完成，等待用户确认: %s, 用时 %.2f s, 共 %d 步%s",
                text,
                result.elapsed_s,
                len(result.candidates),
                "（达到预算上限）" if result.budget_hit else "",
            )
            self._safe_ui(
                lambda: self._ui.show_result(
                    text, job.win.monitor.work_area, self._toast_timeout_ms
                )
            )
            return

        # 取消 / 无可行尺寸 / 最小化：Prober 已把窗口还原，这里只弹出撤销记录并说明原因
        self._drop_undo_entry()
        messages = {
            "cancelled": MSG_PROBE_CANCELLED,
            "no_feasible": MSG_PROBE_NO_FEASIBLE,
            "minimized": MSG_PROBE_MINIMIZED,
        }
        logger.info("探测未产生结果: status=%s (hwnd=0x%X)", result.status, win.hwnd)
        self._notify(messages.get(result.status, MSG_PROBE_FAILED))

    def _on_failed(self, win: WindowInfo, exc: BaseException) -> None:
        job = self._end_job()
        if job is None or self._shut_down:
            return
        self._drop_undo_entry()
        # WindowAccessDenied 是 PermissionError 的子类；这样判断就不用在顶层导入 wm.winapi
        if isinstance(exc, PermissionError):
            logger.warning("探测被权限拒绝（可能为提权窗口）: hwnd=0x%X", win.hwnd)
            self._notify(f"无法调整「{self._friendly(job.win)}」：该窗口可能以管理员权限运行")
        else:
            logger.warning("探测失败 (hwnd=0x%X): %r", win.hwnd, exc)
            self._notify(MSG_PROBE_FAILED)

    def _end_job(self) -> _Job | None:
        """结束“探测中”状态：注销 Esc、隐藏浮层。所有退出路径都要经过这里。"""
        job = self._job
        self._job = None
        self._unregister_cancel_hotkey()
        self._safe_ui(self._ui.hide_progress)
        return job

    # -- 结果确认：保留 / 撤销 -------------------------------------------------

    def _on_keep_requested(self, auto: bool) -> None:
        if self._pending is None or self._pending.fine_rect is not None:
            return
        logger.info("用户%s探测结果", "未操作，自动保留" if auto else "选择保留")
        self._keep()

    def _keep(self) -> None:
        """写入 AUTO 配置并关闭提示卡片。"""
        pending = self._pending
        if pending is None:
            return
        self._pending = None
        self._unregister_fine_tune_hotkeys()
        self._safe_ui(self._ui.close_result)
        profile = replace(pending.profile, updated_at=time.time())
        try:
            self._store.put(profile)
            if pending.reprobe:
                existing = self._store.get(pending.key)
                if existing is not None and existing.source is ProfileSource.MANUAL:
                    # 读取缓存时 MANUAL 永远优先于 AUTO。用户主动“重新探测”并保留了结果，
                    # 如果不删掉旧的 MANUAL，下次 Ctrl+Alt+F 还会套用旧尺寸，
                    # 看起来就像重新探测什么都没做。
                    self._store.delete(pending.key, ProfileSource.MANUAL)
                    logger.info(
                        "重新探测结果已保留，删除旧的 MANUAL 配置 %dx%d",
                        existing.width,
                        existing.height,
                    )
        except Exception:
            logger.exception("保存探测结果失败")
            self._notify("保存探测结果失败，详情见日志")
            return
        logger.info(
            "已保存 AUTO 配置: %s (%s) = %s",
            self._friendly(pending.win),
            pending.key.process_name,
            format_size(pending.best),
        )

    def undo_pending(self) -> bool:
        """撤销等待确认的结果：恢复探测前尺寸，不写缓存（提示卡片“撤销”与 Ctrl+Alt+Z 共用）。

        Returns:
            有待确认结果并已处理返回 ``True``；没有时返回 ``False``。
        """
        pending = self._pending
        if pending is None:
            return False
        self._pending = None
        self._unregister_fine_tune_hotkeys()
        self._safe_ui(self._ui.close_result)
        logger.info("用户撤销探测结果，恢复到 %s", format_size(pending.original))
        try:
            self._undo.pop_and_restore()
        except PermissionError:
            self._notify(f"无法撤销「{self._friendly(pending.win)}」：该窗口可能以管理员权限运行")
        except (OSError, ValueError) as exc:
            logger.warning("撤销探测结果失败: %s", exc)
            self._notify("撤销失败，请查看日志")
        return True

    def finalize_pending(self) -> None:
        """按“保留”收尾当前结果（新探测、其他快捷键、暂停、退出时调用）。

        微调中则按 Esc 处理：回到探测结果尺寸并保留 AUTO，不把半成品存成 MANUAL。
        """
        if self._pending is None:
            return
        if self._pending.fine_rect is not None:
            self._on_fine_tune_back()
        else:
            self._keep()

    # -- 微调 --------------------------------------------------------------

    def _on_fine_tune_requested(self) -> None:
        pending = self._pending
        if pending is None or pending.fine_rect is not None:
            return
        current = self._ops.read_rect(pending.win.hwnd) or pending.best
        pending.fine_rect = current
        self._register_fine_tune_hotkeys()
        self._safe_ui(lambda: self._ui.show_fine_tune(current))
        logger.info("进入微调模式，起始尺寸 %s", format_size(current))

    def nudge(self, dw: int, dh: int) -> None:
        """微调一步：宽度变化 ``dw``、高度变化 ``dh``（物理像素），左上角不动。"""
        pending = self._pending
        if pending is None or pending.fine_rect is None:
            return
        hwnd = pending.win.hwnd
        target = fine_tune_rect(pending.fine_rect, dw, dh, pending.win.monitor.work_area)
        try:
            self._ops.set_rect(hwnd, target)
        except PermissionError:
            self._notify(f"无法调整「{self._friendly(pending.win)}」：该窗口可能以管理员权限运行")
            return
        except (OSError, ValueError) as exc:
            logger.warning("微调窗口尺寸失败: %s", exc)
            return
        # 以读回的实际尺寸为准：应用有最小尺寸时，继续按左键窗口不会再变窄
        actual = self._ops.read_rect(hwnd) or target
        pending.fine_rect = actual
        self._safe_ui(lambda: self._ui.update_fine_tune(actual))

    def _on_fine_tune_save(self) -> None:
        """Enter / “保存”：把当前尺寸存为 MANUAL（KEEP 锚点）并退出微调。"""
        pending = self._pending
        if pending is None or pending.fine_rect is None:
            return
        rect = pending.fine_rect
        self._pending = None
        self._unregister_fine_tune_hotkeys()
        self._safe_ui(self._ui.close_result)
        profile = Profile(
            key=pending.key,
            width=rect.width,
            height=rect.height,
            anchor=Anchor.KEEP,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=time.time(),
        )
        try:
            self._store.put(profile)
        except Exception:
            logger.exception("保存微调尺寸失败")
            self._notify("保存微调尺寸失败，详情见日志")
            return
        friendly = self._friendly(pending.win)
        logger.info("微调完成，已保存 MANUAL 配置: %s = %s", friendly, format_size(rect))
        self._notify(f"已记住 {friendly} {format_size(rect)}")

    def _on_fine_tune_back(self) -> None:
        """Esc / “返回”：回到探测结果尺寸，按“保留”写入 AUTO。"""
        pending = self._pending
        if pending is None or pending.fine_rect is None:
            return
        self._unregister_fine_tune_hotkeys()
        if pending.fine_rect != pending.best:
            try:
                self._ops.set_rect(pending.win.hwnd, pending.best)
            except (OSError, ValueError) as exc:
                logger.warning("退出微调时恢复探测结果尺寸失败: %s", exc)
        logger.info("退出微调，回到探测结果 %s", format_size(pending.best))
        self._keep()

    # -- 暂停 / 退出 -------------------------------------------------------

    def on_paused(self) -> None:
        """托盘“暂停”：取消探测并收尾结果（暂停时临时热键也收不到，不能让用户卡在微调里）。"""
        self.cancel()
        self.finalize_pending()

    def shutdown(self) -> None:
        """退出程序：取消探测并短暂等待工作线程，收尾结果，关闭全部界面（幂等）。"""
        if self._shut_down:
            return
        if self._job is not None:
            self._runner.cancel()
            if not self._runner.wait(self._shutdown_wait_s):
                logger.warning("探测线程 %.1f 秒内未结束，直接退出", self._shutdown_wait_s)
            # 事件循环即将停止，结束信号可能永远送不到，这里主动清理浮层和 Esc
            self._end_job()
        self.finalize_pending()
        self._shut_down = True
        self._safe_ui(self._ui.close_all)

    # -- 临时热键 ----------------------------------------------------------

    def _register_cancel_hotkey(self) -> None:
        ok = self._hotkeys.register(
            CANCEL_HOTKEY_NAME,
            CANCEL_HOTKEY_COMBO,
            self._defer(self.cancel),
            allow_no_modifier=True,
        )
        self._cancel_registered = ok
        if not ok:
            logger.warning("探测取消键 Esc 注册失败（可能被其他程序占用），本次探测无法用 Esc 取消")

    def _unregister_cancel_hotkey(self) -> None:
        if self._cancel_registered:
            self._hotkeys.unregister(CANCEL_HOTKEY_NAME)
            self._cancel_registered = False

    def _register_fine_tune_hotkeys(self) -> None:
        specs: list[tuple[str, str, Callable[[], object]]] = [
            (name, combo, partial(self.nudge, dw, dh)) for name, combo, dw, dh in FINE_TUNE_NUDGES
        ]
        specs.append((FINE_TUNE_SAVE_NAME, "Enter", self._on_fine_tune_save))
        specs.append((FINE_TUNE_BACK_NAME, "Esc", self._on_fine_tune_back))
        failed: list[str] = []
        for name, combo, callback in specs:
            if self._hotkeys.register(name, combo, self._defer(callback), allow_no_modifier=True):
                self._fine_names.append(name)
            else:
                failed.append(combo)
        if failed:
            logger.warning("部分微调按键注册失败（可能被占用）: %s", ", ".join(failed))
            self._notify("部分微调按键被占用，可以用卡片上的“保存 / 返回”按钮")

    def _unregister_fine_tune_hotkeys(self) -> None:
        for name in self._fine_names:
            self._hotkeys.unregister(name)
        self._fine_names.clear()

    # -- 工具 --------------------------------------------------------------

    def _drop_undo_entry(self) -> None:
        """弹出探测前压入的撤销记录。

        UndoStack 没有“只弹出不还原”的接口，所以用 ``pop_and_restore``：此时 Prober 已经
        把窗口还原到同一个状态，再还原一次不会有可见变化（幂等），顺便兜底 Prober 还原失败
        的情况；更重要的是记录被弹出后，之后的 Ctrl+Alt+Z 不会再“撤销”一次。
        """
        try:
            self._undo.pop_and_restore()
        except Exception as exc:
            logger.warning("弹出探测撤销记录时还原失败（忽略）: %s", exc)

    def _safe_ui(self, action: Callable[[], object]) -> None:
        """界面出错只记日志：浮层画不出来不能影响探测、还原和写缓存。"""
        try:
            action()
        except Exception:
            logger.exception("探测界面更新失败（忽略）")
