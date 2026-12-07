"""Windows UI Automation 结构信号读取。

用于检查窗口内部是否存在横向滚动条、内容可视比例、文字截断与控件数量，
为尺寸评分模块提供结构化判据。

整体分三层，方便在 Linux 上测试：

1. **遍历层（只在 Windows 上运行）**：``_uia_walk`` 在独立工作线程里用 ``uiautomation``
   包广度优先遍历窗口控件树，把每个控件的少量属性压成 ``NodeInfo`` 放进收集器。
2. **线程/超时层**：``_read`` 把遍历交给工作线程，调用方最多等 ``timeout_s`` 秒，
   超时就拿走已收集的部分并标记 ``timed_out=True``。被卡死的旧线程直接放弃，不排队。
3. **汇总层（纯函数）**：``summarize`` 只根据 ``NodeInfo`` 列表计算 ``UiaSignals``，
   不碰任何 Windows API，单元测试主要覆盖这一层。

注意：``uiautomation`` 包在 import 时会调用一次 ``SetProcessDpiAwareness``。
程序入口必须先调用 ``wm.winapi.enable_dpi_awareness()``（Per-Monitor V2），
之后 ``uiautomation`` 的那次调用会失败且无副作用，UIA 返回的坐标才是物理像素。

COM 线程模型的假设（改动线程代码前请先读）：

- 每个工作线程以单线程套间（STA）初始化 COM。``uiautomation`` 在进程里只创建一个
  ``IUIAutomation`` 单例（CUIAutomation），它在注册表里的线程模型是 "Both"、内部是
  自由线程的，因此可以被后来替换上来的其他 STA 工作线程直接共用，不需要跨套间封送。
  这也是 ``uiautomation`` 包自己的用法（每个线程先 InitializeUIAutomationInCurrentThread）。
- 但单个控件对象（Control / Pattern）只在创建它的线程里使用，绝不跨线程传递；
  跨线程传递的只有纯 Python 的 ``NodeInfo``。
- 工作线程从不 CoUninitialize：如果创建单例的线程反初始化了 COM，单例所在的
  UIAutomationCore.dll 可能被卸载，之后其他线程再用就会崩溃。
- 工作线程都是守护线程（daemon）：进程退出时不会等待卡在目标应用里的 UIA 调用。
  comtypes 在 import 时注册了 atexit 钩子（CoUninitialize），退出时可能在日志里留下
  无害的报错；守护线程在解释器退出时被直接终止，不做任何清理，这是预期行为。
"""

from __future__ import annotations

import functools
import importlib
import importlib.util
import itertools
import logging
import sys
import threading
import time
from types import ModuleType

from wm import _uia_windows
from wm._uia_cli import _cli_main as _run_cli
from wm._uia_cli import _format_node as _format_node
from wm._uia_cli import _is_interesting as _is_interesting
from wm._uia_signals import NodeInfo as NodeInfo
from wm._uia_signals import UiaSignals as UiaSignals
from wm._uia_signals import _empty_signals
from wm._uia_signals import summarize as summarize
from wm._uia_windows import _MAX_RENDER_TARGETS as _MAX_RENDER_TARGETS
from wm._uia_windows import _WAKE_INTERVAL_S as _WAKE_INTERVAL_S
from wm._uia_windows import _WAKE_TIMEOUT_MS as _WAKE_TIMEOUT_MS
from wm._uia_windows import _record_wake as _record_wake
from wm._uia_windows import _User32
from wm._uia_windows import _wake_chromium_accessibility as _wake_chromium_accessibility
from wm._uia_windows import _wake_due as _wake_due
from wm._uia_windows import _wake_history as _wake_history
from wm._uia_windows import _wake_targets as _wake_targets
from wm._uia_worker import Walker, _Collector, _Job, _ReadResult, _Worker
from wm.types import Rect

logger = logging.getLogger(__name__)

# 遍历深度上限（根窗口为第 0 层）
_DEFAULT_MAX_DEPTH = 12

# 调用方发现上一个工作线程还没空闲时，最多再等这么久让它收尾（它已收到停止标志，
# 正常情况下几毫秒内就会退出当前 UIA 调用）；还不空闲就认定它卡死并换新线程。
_WORKER_GRACE_S = 0.05
# 同时存活的“卡死线程”上限。目标应用彻底挂起时不能无限开线程。
_MAX_STUCK_WORKERS = 4
# prewarm 任务没有调用方在等，给它一个很宽松的截止时间（comtypes 首次生成代码可能要几秒）
_PREWARM_DEADLINE_S = 60.0
# 记录过超时/出错告警的窗口数量上限（超过后清空重来，防止长期运行时无限增长）
_WARNED_HWNDS_MAX = 256


_POOL_LOCK = threading.Lock()
_current_worker: _Worker | None = None
_stuck_workers: list[_Worker] = []
_worker_seq = itertools.count(1)


def _submit(job: _Job, grace_s: float) -> bool:
    """把任务交给一个空闲的工作线程；必要时放弃卡死的线程并新建一个。

    Returns:
        成功投递返回 ``True``；卡死线程过多、拒绝再开新线程时返回 ``False``。
    """
    global _current_worker
    with _POOL_LOCK:
        worker = _current_worker
        if worker is not None and not worker.is_alive():
            worker = None
        if worker is not None and not worker.idle.wait(max(0.0, grace_s)):
            # 上一次遍历还卡在目标应用的 UIA 调用里（应用挂起时可能卡很久）。
            # 不排队等它：标记放弃，另开一个新线程处理本次请求。
            worker.abandon()
            _stuck_workers.append(worker)
            worker = None
        if worker is None:
            _stuck_workers[:] = [w for w in _stuck_workers if w.is_alive()]
            if len(_stuck_workers) >= _MAX_STUCK_WORKERS:
                return False
            worker = _Worker(next(_worker_seq))
            worker.start()
            _current_worker = worker
        worker.submit(job)
        return True


_import_warned = False
_warn_lock = threading.Lock()
_warned_hwnds: set[tuple[int, str]] = set()


def _warn_unavailable_once(reason: str) -> None:
    """UIA 不可用只提示一次，避免每次探测都刷屏。"""
    global _import_warned
    if not _import_warned:
        _import_warned = True
        logger.warning("UI Automation 不可用，UIA 信号将为空：%s", reason)


def _log_per_hwnd(hwnd: int, kind: str, message: str, *args: object) -> None:
    """同一窗口同一类问题只在第一次用 WARNING 级别记录，之后降为 DEBUG。

    探测过程会对同一个窗口连续读取几十次，大型 Electron 窗口每次都可能超时，
    不限流的话日志会被刷屏。
    """
    key = (hwnd, kind)
    with _warn_lock:
        first = key not in _warned_hwnds
        if first:
            if len(_warned_hwnds) >= _WARNED_HWNDS_MAX:
                _warned_hwnds.clear()
            _warned_hwnds.add(key)
    logger.log(logging.WARNING if first else logging.DEBUG, message, *args)


def _read(
    hwnd: int,
    timeout_s: float,
    max_depth: int,
    walker: Walker,
    window_rect: Rect | None,
) -> _ReadResult:
    """在工作线程里运行 ``walker``，最多等待 ``timeout_s`` 秒后汇总结果。"""
    deadline = time.monotonic() + max(0.0, timeout_s)
    collector = _Collector(deadline)
    job = _Job(hwnd=hwnd, max_depth=max_depth, walker=walker, collector=collector)

    grace = min(_WORKER_GRACE_S, max(0.0, deadline - time.monotonic()))
    if not _submit(job, grace):
        logger.warning("UIA 工作线程均卡死（%d 个），本次跳过 UIA 读取", _MAX_STUCK_WORKERS)
        return _ReadResult(signals=_empty_signals(timed_out=True))

    finished = collector.done.wait(max(0.0, deadline - time.monotonic()))
    nodes, info = collector.stop_and_snapshot()
    timed_out = not finished or collector.hit_deadline
    error = collector.error
    if error is not None:
        if isinstance(error, ImportError):
            _warn_unavailable_once(str(error))
        else:
            _log_per_hwnd(
                hwnd,
                "error",
                "读取窗口 0x%X 的 UIA 树出错（已收集 %d 个控件）：%r",
                hwnd,
                len(nodes),
                error,
            )
    elif timed_out:
        _log_per_hwnd(
            hwnd,
            "timeout",
            "读取窗口 0x%X 的 UIA 树超时（%.2f s），只用已收集的 %d 个控件",
            hwnd,
            timeout_s,
            len(nodes),
        )
    return _ReadResult(
        signals=summarize(nodes, window_rect, timed_out=timed_out),
        nodes=nodes,
        info=info,
    )


# ---------------------------------------------------------------------------
# 遍历层：只在 Windows 上运行
# ---------------------------------------------------------------------------

_UIA_LOCK = threading.Lock()
_uia_module: ModuleType | None = None
_uia_available_cache: bool | None = None
_thread_state = threading.local()


def _uia_available() -> bool:
    """廉价地检查 ``uiautomation`` 是否可用（只查找包，不真正导入）。"""
    global _uia_available_cache
    if _uia_available_cache is None:
        if sys.platform != "win32":
            _uia_available_cache = False
            _warn_unavailable_once("当前系统不是 Windows")
        elif importlib.util.find_spec("uiautomation") is None:
            _uia_available_cache = False
            _warn_unavailable_once("未安装 uiautomation 包（请运行 uv sync）")
        else:
            _uia_available_cache = True
    return _uia_available_cache


def _get_uia() -> ModuleType:
    """在工作线程里准备好 ``uiautomation``：导入、关闭文件日志、创建 COM 单例。

    整个初始化过程都在 ``_UIA_LOCK`` 里完成。第一次在一台电脑上使用时，comtypes 要为
    UIAutomationCore.dll 生成 Python 包装代码（可能要几秒）；加锁保证即使有多个工作线程
    （例如 prewarm 线程被判定卡住后又开了新线程）同时进来，也只会生成一次，后来者等待即可。
    之后每个线程只需各自初始化一次 COM。
    """
    global _uia_module
    with _UIA_LOCK:
        if _uia_module is None:
            module = importlib.import_module("uiautomation")
            try:
                # uiautomation 出错时默认往“当前目录/@AutomationLog.txt”写日志，
                # 从项目目录运行时会污染仓库；传空字符串即关闭文件日志。
                module.Logger.SetLogFile("")
            except Exception:
                logger.debug("关闭 uiautomation 文件日志失败", exc_info=True)
            _ensure_com_initialized(module)
            _create_automation_client()
            _uia_module = module
    _ensure_com_initialized(_uia_module)
    return _uia_module


def _create_automation_client() -> None:
    """提前创建 uiautomation 的全局 IUIAutomation 单例（触发 comtypes 代码生成）。

    ``_AutomationClient`` 是 uiautomation 的内部类；拿不到时（包版本变化）就跳过，
    第一次 ``ControlFromHandle`` 时它会自己创建，只是不再受锁保护。
    """
    try:
        inner = importlib.import_module("uiautomation.uiautomation")
        client_cls = getattr(inner, "_AutomationClient", None)
        if client_cls is not None:
            client_cls.instance()
    except ImportError:
        logger.debug("找不到 uiautomation 内部模块，跳过预创建单例", exc_info=True)


def _ensure_com_initialized(auto: ModuleType) -> None:
    """每个工作线程第一次使用 UIA 前初始化一次 COM（单线程套间）。

    故意不调用 CoUninitialize：工作线程长期存活，而 uiautomation 的全局 IUIAutomation
    单例可能就是在本线程创建的，保持 COM 初始化状态可避免单例失效。
    """
    if getattr(_thread_state, "com_ready", False):
        return
    try:
        auto.InitializeUIAutomationInCurrentThread()
    except OSError:
        # 线程已按其他模式初始化过 COM（RPC_E_CHANGED_MODE）时同样可以继续使用
        logger.debug("CoInitializeEx 返回错误，沿用当前线程已有的 COM 状态", exc_info=True)
    _thread_state.com_ready = True


_user32_cache: _User32 | None = None


def _get_user32() -> _User32:
    global _user32_cache
    if _user32_cache is None:
        _user32_cache = _User32()
    return _user32_cache


def _uia_walk(
    hwnd: int, collector: _Collector, max_depth: int, *, wake_chromium: bool = True
) -> None:
    """遍历 UIA 控件树，遍历模块通过读取入口复用现有 COM 和 Win32 实例。"""
    _uia_windows._uia_walk(
        hwnd,
        collector,
        max_depth,
        wake_chromium=wake_chromium,
        get_uia=_get_uia,
        get_user32=_get_user32,
    )


# ---------------------------------------------------------------------------
# 公共入口
# ---------------------------------------------------------------------------


def _get_window_rect(hwnd: int) -> Rect | None:
    """读取窗口可见边框（DWM），失败返回 ``None``（汇总时会退回根控件边框）。"""
    try:
        from wm.winapi import _get_visible_rect

        return _get_visible_rect(hwnd)
    except Exception:
        return None


_prewarm_lock = threading.Lock()
_prewarm_started = False


def _prewarm_walker(hwnd: int, collector: _Collector, max_depth: int) -> None:
    """prewarm 任务：只做初始化，不遍历任何窗口。没有调用方等待，所以错误在这里记录。"""
    try:
        _get_uia()
    except ImportError as exc:
        _warn_unavailable_once(str(exc))
    except Exception:
        logger.warning("UIA 预热失败", exc_info=True)


def prewarm() -> None:
    """在后台预先初始化 UI Automation（导入包、生成 comtypes 包装、创建 COM 单例）。

    程序启动时调用一次。立即返回、不阻塞调用线程；重复调用无副作用；UIA 不可用时什么也不做。
    第一次在一台电脑上使用 UIA 时初始化可能要几秒，所以即使调用了 prewarm，如果用户
    很快就触发探测，第一次 ``read_signals`` 仍可能超时并返回空信号；之后的读取正常。
    """
    global _prewarm_started
    try:
        with _prewarm_lock:
            if _prewarm_started or _uia_module is not None or not _uia_available():
                return
            _prewarm_started = True
        collector = _Collector(time.monotonic() + _PREWARM_DEADLINE_S)
        job = _Job(hwnd=0, max_depth=0, walker=_prewarm_walker, collector=collector)
        if not _submit(job, 0.0):
            with _prewarm_lock:
                _prewarm_started = False
    except Exception:  # 契约：预热失败不能影响程序启动
        logger.exception("启动 UIA 预热失败")


def read_signals(
    hwnd: int,
    timeout_s: float = 0.5,
    *,
    max_depth: int = _DEFAULT_MAX_DEPTH,
    wake_chromium: bool = True,
) -> UiaSignals:
    """在限定时间内读取指定窗口的 UI Automation 结构信号。

    受限于部分自绘/大型 Electron 窗口控件树较深，必须严格控制遍历耗时并在超时后
    提前返回已收集结果，避免拖慢探测流程。本函数从不抛出异常：UIA 不可用、窗口已关闭
    或遍历出错时返回空信号（或已收集到的部分）并写日志。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。
        timeout_s: 单次读取允许的最大耗时上限，单位：秒，默认 ``0.5``。
        max_depth: 控件树遍历深度上限（根窗口为第 0 层），默认 ``12``。
        wake_chromium: 是否对 Chromium/Electron 窗口发送无障碍唤醒消息（默认开启；
            首次唤醒通常要到下一次读取才生效）。

    Returns:
        提取得到的 ``UiaSignals`` 实例；超时时 ``timed_out`` 为 ``True``。
        注意：进程内第一次读取可能是空的（UIA 初始化尚未完成，建议启动时调用
        ``prewarm()``；Chromium 网页树也要唤醒后下一次读取才出现）。
    """
    try:
        if not _uia_available():
            return _empty_signals()
        walker: Walker = functools.partial(_uia_walk, wake_chromium=wake_chromium)
        return _read(hwnd, timeout_s, max_depth, walker, _get_window_rect(hwnd)).signals
    except Exception:  # 契约：任何错误都不能传给调用方
        logger.exception("读取 UIA 信号失败 (hwnd=0x%X)", hwnd)
        return _empty_signals()


def _cli_main(argv: list[str] | None = None) -> int:
    """自测与公开入口共用同一工作线程、COM 单例及超时逻辑。"""
    return _run_cli(
        argv, max_depth=_DEFAULT_MAX_DEPTH, available=_uia_available, read=_read, walk=_uia_walk
    )


if __name__ == "__main__":
    raise SystemExit(_cli_main(sys.argv[1:]))
