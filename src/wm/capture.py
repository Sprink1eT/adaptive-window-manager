"""单窗口截图实现（任务 10）。

为什么不直接截屏幕？因为探测时目标窗口可能被别的窗口挡住一部分，截屏幕会把
遮挡物也拍进去。这里只抓“目标窗口自己画出来的内容”：

1. 首选 Windows Graphics Capture（WGC，``windows-capture`` 包）。它由 DWM 直接把窗口
   的合成结果交给我们，被遮挡也能拿到完整画面，速度也快；
2. WGC 不可用、出错、超时或拿到全黑帧时，回退到 Win32 ``PrintWindow``
   （带 ``PW_RENDERFULLCONTENT`` 标志，让 Chromium/Electron 等 GPU 绘制的窗口也能画出来）。

返回的图像统一为 BGR ``uint8``，并裁剪到 DWM 可见边框（``DWMWA_EXTENDED_FRAME_BOUNDS``），
尺寸与 ``WindowInfo.rect`` 一致（物理像素），隐形缩放边框不会被当成留白。

性能设计（目标：2560×1440 下单次 < 50 ms）：
- 每次调用都新建 WGC 会话要创建 D3D 设备、启动线程，耗时上百毫秒；
- 因此用 :class:`WindowCapturer` 长期持有一个会话，后台线程只负责把最新帧复制下来，
  取图时只做裁剪和去掉 Alpha 通道；
- 模块级缓存只保留“一个窗口一个会话”（探测一次只针对一个窗口），换窗口时关闭旧会话；
  会话空闲超过 ``_IDLE_STOP_S`` 秒会由独立定时器自动停止（窗口静止不送帧也能关闭），
  并释放缓存引用与最近帧内存。调用 :func:`close_all` 可立即释放。

本模块必须能在 Linux 上导入（单元测试在 Linux 上跑），因此 ``windows_capture``、
``ctypes.WinDLL`` 等 Windows 专属依赖全部在函数内部延迟加载。
"""

from __future__ import annotations

import atexit
import logging
import sys
import threading
import time
from typing import TYPE_CHECKING, Any, Literal

import numpy as np

from wm._capture_frames import (
    _NUDGE_AFTER_MS,
    _HybridSource,
    _PrintWindowSource,
    _wait_for_stable_core,
    _WgcSource,
)
from wm._capture_frames import (
    _SourceFrame as _SourceFrame,
)
from wm._capture_image import (
    cleanup_debug_images as cleanup_debug_images,
)
from wm._capture_image import (
    compute_crop_box as compute_crop_box,
)
from wm._capture_image import (
    crop_to_visible as crop_to_visible,
)
from wm._capture_image import (
    debug_dir as debug_dir,
)
from wm._capture_image import (
    frame_diff as frame_diff,
)
from wm._capture_image import (
    frame_matches_window as frame_matches_window,
)
from wm._capture_image import (
    is_diff_plateau as is_diff_plateau,
)
from wm._capture_image import (
    is_mostly_black,
    save_debug_image,
)
from wm._capture_wgc import (
    _IDLE_STOP_S as _IDLE_STOP_S,
)
from wm._capture_wgc import (
    _SESSION_OPTION_ATTEMPTS as _SESSION_OPTION_ATTEMPTS,
)
from wm._capture_wgc import (
    RawFrame as RawFrame,
)
from wm._capture_wgc import (
    WindowCapturer,
)
from wm._capture_win32 import (
    _BITMAPINFO as _BITMAPINFO,
)
from wm._capture_win32 import (
    _BITMAPINFOHEADER as _BITMAPINFOHEADER,
)
from wm._capture_win32 import (
    _RDW_ALLCHILDREN,
    _RDW_FRAME,
    _RDW_INVALIDATE,
    _GdiLibs,
)
from wm._capture_win32 import (
    _capture_printwindow as _grab_printwindow,
)

if TYPE_CHECKING:
    from wm._capture_image import ImageU8
    from wm.types import Rect


logger = logging.getLogger(__name__)

Backend = Literal["wgc", "printwindow"]


# 新建 WGC 会话后等待首帧的超时时间（毫秒）
_FIRST_FRAME_TIMEOUT_MS = 300.0


# 推过之后再等多久仍没有尺寸正确的帧，就在本次等待中改用 PrintWindow（毫秒）
_GIVE_UP_AFTER_NUDGE_MS = 100.0
_WGC_GIVE_UP_MS = _NUDGE_AFTER_MS + _GIVE_UP_AFTER_NUDGE_MS
# 连续多少次等待“收到了帧但尺寸始终对不上”后，对该窗口停用 WGC
_MISMATCH_DISABLE_STREAK = 3


# wait_for_stable 默认参数
DEFAULT_DIFF_THRESHOLD = 0.002
"""两帧灰度平均绝对差（0–1）低于该值视为“没变化”。闪烁光标约 1e-4，排版变化通常 > 0.005。"""
DEFAULT_SETTLE_MS = 80
"""两次比较之间至少间隔的毫秒数；这段时间内没有新帧也视为稳定。"""


class CaptureError(RuntimeError):
    """所有截图后端都失败时抛出。"""


class CaptureUnavailableError(CaptureError):
    """WGC 后端无法使用（未安装、系统不支持或会话启动失败）。"""


# 上一次成功启动所用的组合下标：Win10 上 (False, False) 必定失败，记住后新会话直接从可用的开始
_working_option_index = 0


# ---------------------------------------------------------------------------
# Win32 辅助：窗口检查、矩形、重绘、PrintWindow
# ---------------------------------------------------------------------------


def _check_capturable(hwnd: int) -> None:
    """截图前检查窗口：句柄无效或窗口最小化时抛出 ``ValueError``。

    最小化窗口在 DWM 里没有可用画面（WGC 会给黑帧或不送帧），截了也没意义。
    """
    from wm.winapi import _get_libs, is_window_minimized

    if hwnd <= 0 or not _get_libs().user32.IsWindow(hwnd):
        raise ValueError(f"无效的窗口句柄: 0x{max(hwnd, 0):X}")
    if is_window_minimized(hwnd):
        raise ValueError(f"窗口已最小化，无法截图 (hwnd=0x{hwnd:X})")


def _get_window_rects(hwnd: int) -> tuple[Rect, Rect]:
    """读取 ``(外框, 可见边框)``，均为物理像素屏幕坐标。"""
    from wm.winapi import _get_outer_rect_raw, _get_visible_rect, _rect_from_win32

    return _rect_from_win32(_get_outer_rect_raw(hwnd)), _get_visible_rect(hwnd)


_GDI: _GdiLibs | None = None


def _get_gdi() -> _GdiLibs:
    global _GDI
    if _GDI is None:
        _GDI = _GdiLibs()
    return _GDI


def _nudge_redraw(hwnd: int) -> None:
    """请求窗口重绘一次。

    WGC 只在窗口画面变化时送帧；而改尺寸后 windows-capture 会丢掉“第一张新尺寸帧”
    （它要先按新尺寸重建帧池）。如果应用恰好只重绘了那一次，我们就再也等不到新帧。
    让窗口失效重绘一次即可补上一帧，对应用没有副作用。
    """
    try:
        gdi = _get_gdi()
        gdi.user32.RedrawWindow(hwnd, None, None, _RDW_INVALIDATE | _RDW_FRAME | _RDW_ALLCHILDREN)
    except Exception:
        logger.debug("RedrawWindow 失败 hwnd=0x%X", hwnd, exc_info=True)


def _capture_printwindow(hwnd: int) -> ImageU8:
    """用 PrintWindow 抓取当前可见区域，沿用模块共享的 GDI 实例。"""
    return _grab_printwindow(hwnd, _get_gdi, _get_window_rects)


# ---------------------------------------------------------------------------
# 模块级会话缓存
# ---------------------------------------------------------------------------

# 明确串行化换窗和显式关闭；原生关闭回调只短暂持有缓存状态锁。
_CACHE_OPERATION_LOCK = threading.Lock()
_CACHE_LOCK = threading.Lock()
_cached_capturer: WindowCapturer | None = None
_wgc_disabled_hwnds: set[int] = set()
_wgc_mismatch_streak: dict[int, int] = {}
_wgc_globally_unavailable = False
_atexit_registered = False


def _on_capturer_closed(capturer: WindowCapturer) -> None:
    """空闲定时器或窗口关闭回调停掉会话后，及时释放模块级缓存引用。"""
    global _cached_capturer
    with _CACHE_LOCK:
        if _cached_capturer is capturer:
            _cached_capturer = None


def _get_cached_capturer(hwnd: int) -> WindowCapturer | None:
    """取得针对 hwnd 的 WGC 会话，必要时串行替换；WGC 不可用时返回 None。"""
    global _cached_capturer
    with _CACHE_OPERATION_LOCK:
        with _CACHE_LOCK:
            if _wgc_globally_unavailable or hwnd in _wgc_disabled_hwnds:
                return None
            current = _cached_capturer
            if current is not None and current.hwnd == hwnd and current.try_touch():
                return current
            _cached_capturer = None
        # stop() 等原生线程结束，原生线程的关闭回调还需要缓存状态锁。
        if current is not None:
            current.close()
        return _start_cached_capturer(hwnd)


def _start_cached_capturer(hwnd: int) -> WindowCapturer | None:
    """在串行区内启动新会话；原生回调不能等待调用方持有的状态锁。"""
    global _cached_capturer, _wgc_globally_unavailable, _atexit_registered
    capturer = WindowCapturer(hwnd, on_close=_on_capturer_closed)
    try:
        capturer.start()
    except CaptureUnavailableError as exc:
        with _CACHE_LOCK:
            if isinstance(exc.__cause__, ImportError):
                _wgc_globally_unavailable = True
            else:
                _wgc_disabled_hwnds.add(hwnd)
        logger.info("WGC 不可用，改用 PrintWindow: %s", exc)
        return None
    with _CACHE_LOCK:
        if capturer.is_alive:
            if not _atexit_registered:
                atexit.register(close_all)
                _atexit_registered = True
            _cached_capturer = capturer
            return capturer
    # 窗口可在 start() 返回前关闭；不能发布已关闭的会话。
    capturer.close()
    return None


def _disable_wgc_for(hwnd: int, capturer: WindowCapturer, reason: str) -> None:
    """该窗口没有可用的 WGC 帧，本进程内切换到 PrintWindow。"""
    global _cached_capturer
    with _CACHE_OPERATION_LOCK:
        with _CACHE_LOCK:
            if _cached_capturer is not capturer:
                return
            _wgc_disabled_hwnds.add(hwnd)
            _wgc_mismatch_streak.pop(hwnd, None)
            _cached_capturer = None
        logger.info("hwnd=0x%X 的 WGC %s，此后改用 PrintWindow", hwnd, reason)
        capturer.close()


def _record_wgc_outcome(hwnd: int, capturer: WindowCapturer, source: _WgcSource) -> None:
    """一次取图/等待结束后，根据 WGC 的表现决定是否对该窗口停用 WGC。

    - 拿到过尺寸正确的帧：清零“连续失败”计数；
    - 一帧都没收到：直接停用（多半是 WGC 对这个窗口不工作）；
    - 收到了帧但尺寸始终对不上：连续 3 次后停用，并把帧尺寸、外框、可见边框写进日志——
      这能告诉我们最大化窗口或无边框窗口（微信 4.x、Antigravity）上 WGC 帧的真实尺寸。
    """
    if source.matched_any:
        with _CACHE_LOCK:
            _wgc_mismatch_streak.pop(hwnd, None)
        return
    if capturer.frame_count == 0:
        _disable_wgc_for(hwnd, capturer, "一帧都没有送来")
        return
    if source.frames_seen == 0:
        return  # 本次没看到新帧（例如超时太短），不算尺寸问题
    with _CACHE_LOCK:
        streak = _wgc_mismatch_streak.get(hwnd, 0) + 1
        _wgc_mismatch_streak[hwnd] = streak
    if streak >= _MISMATCH_DISABLE_STREAK:
        mismatch = source.last_mismatch
        detail = ""
        if mismatch is not None:
            fw, fh, outer, visible = mismatch
            detail = (
                f"frame={fw}x{fh} outer={outer.width}x{outer.height} "
                f"visible={visible.width}x{visible.height}"
            )
        logger.warning(
            "hwnd=0x%X 连续 %d 次 WGC 帧尺寸与窗口不符（%s），停用 WGC", hwnd, streak, detail
        )
        _disable_wgc_for(hwnd, capturer, "帧尺寸始终与窗口不符")


def close_all() -> None:
    """关闭缓存的 WGC 会话，并清除“某窗口 WGC 不可用”的记忆。"""
    global _cached_capturer
    with _CACHE_OPERATION_LOCK:
        with _CACHE_LOCK:
            capturer = _cached_capturer
            _cached_capturer = None
            _wgc_disabled_hwnds.clear()
            _wgc_mismatch_streak.clear()
        if capturer is not None:
            capturer.close()


# ---------------------------------------------------------------------------
# 公共接口
# ---------------------------------------------------------------------------


def _wgc_give_up_ms(capturer: WindowCapturer) -> float:
    """新会话要多给一点时间等首帧；已在收帧的会话推一次重绘后再等 100 ms 就放弃。"""
    return _FIRST_FRAME_TIMEOUT_MS if capturer.frame_count == 0 else _WGC_GIVE_UP_MS


def _grab_wgc(source: _WgcSource, timeout_ms: float) -> ImageU8 | None:
    """从会话中取一张尺寸正确的帧；最新帧已合格就直接用，否则最多等 ``timeout_ms``。"""
    deadline = time.monotonic() + timeout_ms / 1000.0
    seen = -1
    while True:
        remaining_ms = (deadline - time.monotonic()) * 1000.0
        frame = source.wait_new_frame(seen, max(remaining_ms, 0.0))
        if frame is not None and frame.image is not None:
            return frame.image
        if frame is not None:
            seen = frame.seq
        if remaining_ms <= 0 or frame is None:
            return None


def _prefer_non_black(hwnd: int, wgc_image: ImageU8 | None) -> tuple[ImageU8, Backend]:
    """WGC 没拿到图或拿到全黑图时尝试 PrintWindow；两者都黑就仍用 WGC 的结果。"""
    try:
        fallback = _capture_printwindow(hwnd)
    except Exception as exc:
        if wgc_image is not None:
            return wgc_image, "wgc"
        raise CaptureError(f"WGC 与 PrintWindow 均失败 (hwnd=0x{hwnd:X}): {exc}") from exc
    if wgc_image is not None and is_mostly_black(fallback):
        return wgc_image, "wgc"
    return fallback, "printwindow"


def _capture_with_backend(hwnd: int) -> tuple[ImageU8, Backend]:
    """``capture_window`` 的实现，额外返回实际使用的后端（供 CLI 打印）。"""
    _check_capturable(hwnd)
    capturer = _get_cached_capturer(hwnd)
    image: ImageU8 | None = None
    if capturer is not None:
        source = _WgcSource(capturer, hwnd)
        image = _grab_wgc(source, _wgc_give_up_ms(capturer))
        _record_wgc_outcome(hwnd, capturer, source)
        if image is not None and not is_mostly_black(image):
            return image, "wgc"
    return _prefer_non_black(hwnd, image)


def capture_window(hwnd: int) -> np.ndarray[Any, Any]:
    """抓取单个窗口当前可见边框区域内的画面图像（被遮挡部分也完整）。

    首选 WGC：复用模块级缓存的会话（同一窗口第二次起只需裁剪、复制，约 10 ms）；
    WGC 不可用、超时（首帧约 300 ms）、只有尺寸不符的旧帧或画面全黑时回退 PrintWindow。
    结果裁剪至 ``DWMWA_EXTENDED_FRAME_BOUNDS`` 可见边框，不写任何文件。
    调用方用完（例如一次探测结束）可调用 :func:`close_all` 立即释放 WGC 会话；
    不调用也会在空闲 ``_IDLE_STOP_S`` 秒后自动停止。

    Args:
        hwnd: 目标窗口句柄（HWND 整数值）。进程需已启用 DPI 感知，坐标才是物理像素。

    Returns:
        形状为 ``(visible.height, visible.width, 3)``、BGR、``uint8`` 的 NumPy 数组。

    Raises:
        ValueError: 句柄无效或窗口已最小化。
        CaptureError: 所有后端都失败。
    """
    return _capture_with_backend(hwnd)[0]


def wait_for_stable(
    hwnd: int,
    max_ms: int = 400,
    *,
    diff_threshold: float = DEFAULT_DIFF_THRESHOLD,
    settle_ms: int = DEFAULT_SETTLE_MS,
    min_wait_ms: int = 0,
) -> np.ndarray[Any, Any]:
    """改尺寸后等待窗口重绘完成，返回稳定下来的画面。

    判定稳定：拿到与窗口当前尺寸相符的帧后，间隔至少 ``settle_ms`` 再看一次，满足任一即可：
    两帧差异（:func:`frame_diff`）小于 ``diff_threshold``；这段时间里 WGC 根本没送新帧
    （WGC 只在画面变化时送帧）；或最近 3 次帧差大小接近（视频、动图等稳定动画，
    见 :func:`is_diff_plateau`）。到 ``max_ms`` 仍未稳定则返回最近一帧并记 debug 日志——
    ``max_ms`` 是硬上限。

    WGC 迟迟（约 220 ms）拿不到尺寸正确的帧时，本次剩余时间改用 PrintWindow 继续同样的判断；
    连续 3 次如此则对该窗口停用 WGC。会阻塞调用线程，请在工作线程中调用。

    Args:
        hwnd: 目标窗口句柄。
        max_ms: 最长等待时间（毫秒），硬上限。
        diff_threshold: 视为“没变化”的帧差上限，范围 0–1。
        settle_ms: 两次比较之间的最短间隔（毫秒）；PrintWindow 也按这个间隔轮询。
        min_wait_ms: 从调用起至少等多久才允许判定稳定（毫秒）。Electron / Chromium / Qt
            应用改尺寸后常常先把旧画面拉伸或原样显示，过几十到上百毫秒才真正重排，
            期间画面“看起来”是静止的；探测器对这类应用传约 120，其他应用传 0（默认）。

    Returns:
        与 :func:`capture_window` 相同格式的 BGR 图像。

    Raises:
        ValueError: 句柄无效或窗口已最小化。
        CaptureError: 所有后端都失败，或回退 PrintWindow 时窗口无响应。
    """
    _check_capturable(hwnd)
    capturer = _get_cached_capturer(hwnd)
    options: dict[str, Any] = {
        "max_ms": max_ms,
        "diff_threshold": diff_threshold,
        "settle_ms": settle_ms,
        "min_wait_ms": min_wait_ms,
        "clock": time.monotonic,
        "sleep": time.sleep,
    }
    printwindow_source = _PrintWindowSource(hwnd)
    if capturer is not None:
        wgc_source = _WgcSource(capturer, hwnd)
        source = _HybridSource(wgc_source, printwindow_source, give_up_ms=_wgc_give_up_ms(capturer))
        image = _wait_for_stable_core(source, **options)
        _record_wgc_outcome(hwnd, capturer, wgc_source)
        if image is not None and (source.switched or not is_mostly_black(image)):
            return image
        return _prefer_non_black(hwnd, image)[0]

    image = _wait_for_stable_core(printwindow_source, **options)
    return image if image is not None else _capture_printwindow(hwnd)


# ---------------------------------------------------------------------------
# 命令行自测：uv run python -m wm.capture [--hwnd 0x...] [--delay 3] [--repeat 5] [--save]
# ---------------------------------------------------------------------------


def _cli_main(argv: list[str] | None = None) -> int:
    """命令行自测入口（argparse 延迟导入，不影响模块冷导入速度）。"""
    import argparse

    parser = argparse.ArgumentParser(
        prog="python -m wm.capture",
        description="单窗口截图自测：打印使用的后端、图像尺寸与每次耗时",
    )
    parser.add_argument("--hwnd", help="目标窗口句柄（十进制或 0x 十六进制）；不填则抓前台窗口")
    parser.add_argument("--delay", type=float, default=3.0, help="开始前等待秒数（默认 3）")
    parser.add_argument("--repeat", type=int, default=5, help="连续截图次数（默认 5）")
    parser.add_argument(
        "--save", action="store_true", help="把最后一张图保存到 %%LOCALAPPDATA%%\\AdaptiveWM\\debug"
    )
    parser.add_argument("--stable", action="store_true", help="额外测一次 wait_for_stable")
    parser.add_argument(
        "--min-wait",
        type=int,
        default=0,
        help="配合 --stable：最短等待毫秒数（Electron/Chromium/Qt 应用建议 120）",
    )
    args = parser.parse_args(argv)

    from wm.winapi import _parse_hwnd, enable_dpi_awareness, get_foreground_window, get_window_info

    # 必须最先启用 DPI 感知，否则窗口矩形是缩放后的逻辑像素，与截图对不上
    enable_dpi_awareness()

    if args.delay > 0:
        target_desc = "指定窗口" if args.hwnd else "前台窗口"
        print(f"{args.delay:g} 秒后抓取{target_desc}……")
        time.sleep(args.delay)

    if args.hwnd:
        hwnd = _parse_hwnd(args.hwnd)
    else:
        foreground = get_foreground_window()
        if foreground is None:
            print("没有可用的前台窗口", file=sys.stderr)
            return 1
        hwnd = foreground.hwnd

    info = get_window_info(hwnd)
    r = info.rect
    print(
        f"目标 hwnd=0x{hwnd:08X} process={info.process_name} class={info.class_name} "
        f"visible=({r.x}, {r.y}, {r.width}x{r.height}) title={info.title}"
    )

    image: ImageU8 | None = None
    try:
        for index in range(max(args.repeat, 1)):
            start = time.perf_counter()
            image, backend = _capture_with_backend(hwnd)
            elapsed_ms = (time.perf_counter() - start) * 1000.0
            note = "（含 WGC 会话启动）" if index == 0 and backend == "wgc" else ""
            print(
                f"#{index + 1} backend={backend} shape={image.shape} "
                f"{elapsed_ms:.1f} ms black={is_mostly_black(image)}{note}"
            )
        if args.stable:
            start = time.perf_counter()
            image = wait_for_stable(hwnd, min_wait_ms=args.min_wait)
            elapsed_ms = (time.perf_counter() - start) * 1000.0
            print(f"wait_for_stable shape={image.shape} {elapsed_ms:.1f} ms")
        if args.save and image is not None:
            path = save_debug_image(image, f"capture-{info.process_name}")
            print(f"已保存: {path}" if path else "保存失败（见日志）")
    finally:
        close_all()
    return 0


if __name__ == "__main__":
    from wm.capture import _cli_main as run_cli

    raise SystemExit(run_cli(sys.argv[1:]))
