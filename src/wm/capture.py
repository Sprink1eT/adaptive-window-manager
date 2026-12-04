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
  会话空闲超过 ``_IDLE_STOP_S`` 秒会在收到下一帧时自动停止，避免播放视频的窗口
  在后台持续占用 CPU。调用 :func:`close_all` 可立即释放。

本模块必须能在 Linux 上导入（单元测试在 Linux 上跑），因此 ``windows_capture``、
``ctypes.WinDLL`` 等 Windows 专属依赖全部在函数内部延迟加载。
"""

from __future__ import annotations

import atexit
import ctypes
import importlib
import itertools
import logging
import os
import re
import sys
import threading
import time
from collections.abc import Callable
from ctypes import wintypes
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, Protocol

import numpy as np

if TYPE_CHECKING:
    import numpy.typing as npt

    from wm.types import Rect

    ImageU8 = npt.NDArray[np.uint8]

logger = logging.getLogger(__name__)

Backend = Literal["wgc", "printwindow"]

# ---------------------------------------------------------------------------
# 常量
# ---------------------------------------------------------------------------

# PrintWindow 标志：让 DWM 把 DirectComposition / GPU 绘制的内容也渲染进来（Win8.1+）
_PW_RENDERFULLCONTENT = 2

# GDI 常量
_BI_RGB = 0
_DIB_RGB_COLORS = 0

# RedrawWindow 标志：使窗口（含非客户区与子窗口）失效，促使应用重绘一帧
_RDW_INVALIDATE = 0x0001
_RDW_ALLCHILDREN = 0x0080
_RDW_FRAME = 0x0400

# 等待 WGC 首帧 / 尺寸正确的新帧的超时时间（毫秒）
_FIRST_FRAME_TIMEOUT_MS = 300.0
# 多久拿不到新帧就“推”窗口重绘一次（毫秒），见 _WgcSource
_NUDGE_AFTER_MS = 120.0
# WGC 会话空闲多少秒后自动停止
_IDLE_STOP_S = 10.0

# 判定“全黑帧”的阈值：抓图失败时通常是纯 0；终端深色背景约为 12，不应被判为黑屏
_BLACK_LEVEL = 4
_BLACK_FRACTION = 0.995

# 帧差计算时先缩小到的最大宽度（像素）
_DIFF_MAX_WIDTH = 256

# 剩余时间小于该值（秒）就视为已到期，避免浮点误差造成的极短等待循环
_MIN_REMAINING_S = 1e-4

# wait_for_stable 默认参数
DEFAULT_DIFF_THRESHOLD = 0.002
"""两帧灰度平均绝对差（0–1）低于该值视为“没变化”。闪烁光标约 1e-4，排版变化通常 > 0.005。"""
DEFAULT_SETTLE_MS = 80
"""两次比较之间至少间隔的毫秒数；这段时间内没有新帧也视为稳定。"""

_DEBUG_DIR_PARTS = ("AdaptiveWM", "debug")


class CaptureError(RuntimeError):
    """所有截图后端都失败时抛出。"""


class CaptureUnavailableError(CaptureError):
    """WGC 后端无法使用（未安装、系统不支持或会话启动失败）。"""


# ---------------------------------------------------------------------------
# 纯函数：裁剪、帧差、黑屏判断（在 Linux 上有单元测试）
# ---------------------------------------------------------------------------


def compute_crop_box(
    frame_width: int, frame_height: int, outer: Rect, visible: Rect
) -> tuple[int, int, int, int]:
    """计算从整窗画面中裁出可见边框区域的矩形 ``(x, y, width, height)``（帧内坐标）。

    WGC 窗口帧和 PrintWindow 位图通常覆盖 ``GetWindowRect`` 外框，其中左、右、下三边
    含有 Win10/11 的隐形缩放边框（约 7 px）；可见边框相对外框的偏移就是裁剪起点。
    若帧大小恰好等于可见边框（例如最大化窗口），则不裁剪。

    其他尺寸（改尺寸过程中的过渡帧等）也不会越界：起点被夹在 ``[0, 帧宽 - 可见宽]``，
    帧比可见区域小时宽高取帧本身大小。调用方可用 :func:`frame_matches_window`
    判断这一帧是否真的可信。

    Args:
        frame_width: 帧宽（像素）。
        frame_height: 帧高（像素）。
        outer: ``GetWindowRect`` 外框（物理像素，屏幕坐标）。
        visible: DWM 可见边框（物理像素，屏幕坐标）。

    Returns:
        ``(x, y, width, height)``，保证完全落在帧内，宽高不为负。
    """
    fw = max(int(frame_width), 0)
    fh = max(int(frame_height), 0)
    vw = max(int(visible.width), 0)
    vh = max(int(visible.height), 0)
    if fw == vw and fh == vh:
        return (0, 0, fw, fh)

    def _axis(frame_len: int, vis_len: int, offset: int) -> tuple[int, int]:
        slack = frame_len - vis_len
        if slack <= 0:
            # 帧比可见区域还小：只能整幅保留
            return (0, frame_len)
        start = min(max(offset, 0), slack)
        return (start, vis_len)

    x, w = _axis(fw, vw, int(visible.x - outer.x))
    y, h = _axis(fh, vh, int(visible.y - outer.y))
    return (x, y, w, h)


def frame_matches_window(frame_width: int, frame_height: int, outer: Rect, visible: Rect) -> bool:
    """判断一帧画面的尺寸是否与窗口“当前”尺寸对应。

    只接受两种严格情形：帧大小等于外框，或等于可见边框。改尺寸后 WGC 里可能还留着
    旧尺寸的帧；若放宽到“介于两者之间”，窗口只改小几个像素时旧帧会被误认为新帧，
    所以这里宁可严格，然后等新帧或回退 PrintWindow。
    """
    size = (int(frame_width), int(frame_height))
    return size in ((outer.width, outer.height), (visible.width, visible.height))


def crop_to_visible(img: np.ndarray[Any, Any], outer: Rect, visible: Rect) -> ImageU8:
    """把整窗画面裁剪到可见边框，并转成独立内存的 BGR ``uint8`` 数组。

    输入可以是 BGRA（WGC / DIB）或 BGR；输出总是新复制的 C 连续数组，
    因此调用方随后释放原缓冲区（GPU 映射内存、GDI 位图）也不会影响结果。
    """
    height, width = int(img.shape[0]), int(img.shape[1])
    x, y, w, h = compute_crop_box(width, height, outer, visible)
    region = img[y : y + h, x : x + w]
    if region.ndim == 3:
        region = region[:, :, :3]
    return np.array(region, dtype=np.uint8, order="C", copy=True)


def _to_small_gray(img: np.ndarray[Any, Any], max_width: int) -> np.ndarray[Any, Any]:
    """转灰度并按比例缩小到不超过 ``max_width`` 宽，用于快速比较。"""
    import cv2

    if img.ndim == 3:
        channels = int(img.shape[2])
        if channels == 4:
            gray = cv2.cvtColor(img, cv2.COLOR_BGRA2GRAY)
        elif channels == 3:
            gray = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY)
        else:
            gray = img[:, :, 0]
    else:
        gray = img
    height, width = int(gray.shape[0]), int(gray.shape[1])
    if width > max_width:
        scale = max_width / width
        size = (max_width, max(1, round(height * scale)))
        # INTER_AREA 做的是区域平均，等价于“先模糊再取样”，不会因为取样点恰好
        # 落在文字笔画上而放大差异
        gray = cv2.resize(np.ascontiguousarray(gray), size, interpolation=cv2.INTER_AREA)
    return gray


def frame_diff(a: np.ndarray[Any, Any], b: np.ndarray[Any, Any]) -> float:
    """计算两帧画面的差异程度，范围 ``[0, 1]``。

    做法：转灰度 → 缩小到最多 256 px 宽 → 逐像素差的绝对值求平均 → 除以 255。
    缩小后计算量很小（2560×1440 也只需 1–2 ms），并且天然“忽略小改动”：
    终端里闪烁的光标只占极少面积，差异约 1e-4，会被视为稳定；而重新排版、
    滚动等大面积变化会远高于默认阈值。

    Args:
        a: 第一帧（BGR、BGRA 或灰度）。
        b: 第二帧，形状不同时直接返回 ``1.0``（尺寸都变了，肯定“不稳定”）。

    Returns:
        0 表示完全相同，1 表示黑白完全反转。
    """
    if a.shape != b.shape:
        return 1.0
    if a.size == 0:
        return 0.0
    ga = _to_small_gray(a, _DIFF_MAX_WIDTH).astype(np.int16)
    gb = _to_small_gray(b, _DIFF_MAX_WIDTH).astype(np.int16)
    return float(np.mean(np.abs(ga - gb))) / 255.0


def is_mostly_black(
    img: np.ndarray[Any, Any],
    *,
    level: int = _BLACK_LEVEL,
    fraction: float = _BLACK_FRACTION,
) -> bool:
    """判断画面是否几乎全黑（截图失败的典型表现）。

    隔 4 像素取样以提速；每个取样点三个颜色通道的最大值不超过 ``level`` 即算“黑点”，
    黑点比例达到 ``fraction`` 判为黑屏。默认阈值很严格（亮度 ≤ 4），
    这样深色主题终端（背景约 12）不会被误判。

    Args:
        img: BGR / BGRA / 灰度图像。空图像视为黑屏。
        level: 单个像素被视为“黑”的最大亮度。
        fraction: 黑点占比阈值。
    """
    if img.size == 0:
        return True
    sample = img[::4, ::4]
    brightness = sample[:, :, :3].max(axis=2) if sample.ndim == 3 else sample
    return float(np.mean(brightness <= level)) >= fraction


# ---------------------------------------------------------------------------
# 调试图片输出
# ---------------------------------------------------------------------------

_debug_counter = itertools.count(1)


def debug_dir() -> Path:
    """返回调试图片目录 ``%LOCALAPPDATA%\\AdaptiveWM\\debug``（不会创建）。

    与 ``wm.store`` / ``wm.app`` 相同：未设置 ``LOCALAPPDATA`` 时回退到
    ``~/AppData/Local``。永远不会指向仓库目录。
    """
    local_app_data = os.environ.get("LOCALAPPDATA")
    base_dir = Path(local_app_data) if local_app_data else Path.home() / "AppData" / "Local"
    return base_dir.joinpath(*_DEBUG_DIR_PARTS)


def _sanitize_tag(tag: str) -> str:
    """把标签变成安全的文件名片段，防止 ``../`` 之类把文件写到目录外。"""
    safe = re.sub(r"[^A-Za-z0-9_.-]+", "_", tag).strip("._")
    return safe[:60] or "img"


def save_debug_image(img: np.ndarray[Any, Any], tag: str) -> Path | None:
    """把图像保存为 PNG 到 ``%LOCALAPPDATA%\\AdaptiveWM\\debug\\``，用于人工排查。

    使用 ``cv2.imencode`` + ``Path.write_bytes`` 而不是 ``cv2.imwrite``：
    OpenCV 在 Windows 上无法处理含中文的路径（用户名是中文时 LOCALAPPDATA 就含中文）。

    Args:
        img: BGR / BGRA / 灰度图像。
        tag: 文件名标签（会被清洗为安全字符）。

    Returns:
        写入的文件路径；图像为空或写入失败时返回 ``None``（只记日志，不抛异常，
        调试输出不应影响主流程）。
    """
    if img.size == 0:
        return None
    try:
        import cv2

        target_dir = debug_dir()
        target_dir.mkdir(parents=True, exist_ok=True)
        now = time.time()
        stamp = time.strftime("%Y%m%d-%H%M%S", time.localtime(now))
        millis = int((now % 1) * 1000)
        name = f"{stamp}-{millis:03d}-{next(_debug_counter):04d}-{_sanitize_tag(tag)}.png"
        ok, encoded = cv2.imencode(".png", np.ascontiguousarray(img))
        if not ok:
            logger.warning("调试图片编码失败: tag=%s", tag)
            return None
        path = target_dir / name
        path.write_bytes(encoded.tobytes())
        return path
    except Exception:
        logger.warning("调试图片保存失败: tag=%s", tag, exc_info=True)
        return None


# ---------------------------------------------------------------------------
# WGC 会话：WindowCapturer
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class RawFrame:
    """WGC 送来的一帧（已复制到普通内存）。

    Attributes:
        seq: 帧序号，从 1 开始单调递增，用于判断“有没有新帧”。
        timestamp: 帧到达时间（``time.monotonic()`` 秒）。
        bgra: 整窗画面，形状 ``(H, W, 4)``，尚未裁剪。
    """

    seq: int
    timestamp: float
    bgra: ImageU8


# 依次尝试的 (cursor_capture, draw_border) 组合：
# 关闭光标需要 Win10 2004+，关闭黄色边框需要 Win11（Win10 上会报 BorderConfigUnsupported），
# None 表示“保持系统默认”，任何系统都支持。
_SESSION_OPTION_ATTEMPTS: tuple[tuple[bool | None, bool | None], ...] = (
    (False, False),
    (False, None),
    (None, None),
)


class WindowCapturer:
    """持有一个针对单个 hwnd 的 WGC 会话，后台线程持续收帧。

    WGC 只在窗口内容变化时送帧；本类只保存“最新一帧”的副本，以及单调递增的帧序号与
    到达时间，所有状态都受同一把锁保护，可以在任意线程读取。

    典型用法::

        with WindowCapturer(hwnd) as cap:
            frame = cap.wait_new_frame(after_seq=0, timeout_ms=300)

    注意：帧回调运行在 ``windows-capture`` 的后台线程上。回调里绝不能调用 :meth:`close`
    （``close`` 会等待该线程结束，自己等自己就死锁了）。
    """

    def __init__(
        self,
        hwnd: int,
        *,
        idle_stop_s: float | None = _IDLE_STOP_S,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        self._hwnd = int(hwnd)
        self._idle_stop_s = idle_stop_s
        self._clock = clock
        self._cond = threading.Condition()
        self._latest: RawFrame | None = None
        self._seq = 0
        self._last_used = clock()
        self._control: Any = None
        self._started = False
        self._closed = False

    # -- 属性 -------------------------------------------------------------

    @property
    def hwnd(self) -> int:
        """目标窗口句柄。"""
        return self._hwnd

    @property
    def is_alive(self) -> bool:
        """会话已启动且尚未停止（窗口关闭、空闲自动停止或 close 后为 False）。"""
        with self._cond:
            return self._started and not self._closed

    @property
    def frame_count(self) -> int:
        """至今收到的帧数。"""
        with self._cond:
            return self._seq

    # -- 生命周期 -----------------------------------------------------------

    def start(self) -> None:
        """启动 WGC 会话（只返回会话是否建立，不等待首帧）。

        Raises:
            CaptureUnavailableError: 未安装 ``windows-capture`` 或系统/窗口不支持 WGC。
        """
        with self._cond:
            if self._started:
                return
        try:
            wc_module = importlib.import_module("windows_capture")
        except Exception as exc:  # ImportError，或其依赖 cv2 导入失败
            raise CaptureUnavailableError(f"windows-capture 不可用: {exc}") from exc

        errors: list[str] = []
        for cursor_capture, draw_border in _SESSION_OPTION_ATTEMPTS:
            try:
                capture = wc_module.WindowsCapture(
                    cursor_capture=cursor_capture,
                    draw_border=draw_border,
                    window_hwnd=self._hwnd,
                )
                # 不用 @capture.event 装饰器：它按函数名识别回调，绑定方法名对不上
                capture.frame_handler = self._on_frame_arrived
                capture.closed_handler = self._on_closed
                control = capture.start_free_threaded()
            except Exception as exc:
                errors.append(f"cursor={cursor_capture}, border={draw_border}: {exc}")
                continue
            with self._cond:
                self._control = control
                self._started = True
                self._closed = False
                self._last_used = self._clock()
            if errors:
                logger.debug("WGC 以降级选项启动 hwnd=0x%X，之前失败: %s", self._hwnd, errors)
            return
        raise CaptureUnavailableError(f"WGC 会话启动失败 (hwnd=0x{self._hwnd:X}): {errors}")

    def close(self) -> None:
        """停止会话并等待后台线程退出；可重复调用。"""
        with self._cond:
            control = self._control
            self._control = None
            self._closed = True
            self._cond.notify_all()
        # 必须在锁外停止：stop() 会等待后台线程结束，而后台线程的帧回调需要这把锁
        if control is not None:
            try:
                control.stop()
            except Exception:
                logger.debug("停止 WGC 会话时出错 hwnd=0x%X", self._hwnd, exc_info=True)

    def __enter__(self) -> WindowCapturer:
        self.start()
        return self

    def __exit__(self, *exc_info: object) -> None:
        self.close()

    # -- 取帧 -------------------------------------------------------------

    def touch(self) -> None:
        """标记“刚被使用过”，推迟空闲自动停止。"""
        with self._cond:
            self._last_used = self._clock()

    def latest(self) -> RawFrame | None:
        """返回最新一帧（没有收到过帧时为 ``None``），不等待。"""
        with self._cond:
            self._last_used = self._clock()
            return self._latest

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> RawFrame | None:
        """等待序号大于 ``after_seq`` 的帧，最多等 ``timeout_ms`` 毫秒。

        如果已经有这样的帧，立即返回最新那一帧（中间的帧被跳过——我们只关心最新画面）。
        超时、会话关闭时返回 ``None``。``timeout_ms <= 0`` 表示只查看不等待。
        """
        timeout_s = max(float(timeout_ms), 0.0) / 1000.0
        with self._cond:
            self._last_used = self._clock()
            self._cond.wait_for(
                lambda: self._closed or (self._latest is not None and self._latest.seq > after_seq),
                timeout=timeout_s,
            )
            frame = self._latest
            if frame is not None and frame.seq > after_seq:
                return frame
            return None

    # -- 回调（运行在 WGC 后台线程） ----------------------------------------

    def _on_frame_arrived(self, frame: Any, control: Any) -> None:
        """WGC 帧回调：把映射的 GPU 缓冲区复制到普通内存后保存。

        ``frame.frame_buffer`` 指向映射出来的显存副本，回调返回后可能被释放或复用，
        因此必须在这里复制（``np.array(..., copy=True)``），绝不能只保存引用。
        这里只复制 BGRA 原图，不做裁剪/转色：裁剪需要查询窗口矩形，放到真正取图时再做，
        回调越短，持有 GIL 的时间越短。
        """
        try:
            bgra = np.array(frame.frame_buffer, dtype=np.uint8, order="C", copy=True)
            now = self._clock()
            with self._cond:
                if self._closed:
                    return
                self._seq += 1
                self._latest = RawFrame(seq=self._seq, timestamp=now, bgra=bgra)
                idle = self._idle_stop_s is not None and now - self._last_used > self._idle_stop_s
                if idle:
                    self._closed = True
                self._cond.notify_all()
            if idle:
                # InternalCaptureControl.stop() 只是设置标志，可以在回调中安全调用
                logger.debug("WGC 会话空闲，自动停止 hwnd=0x%X", self._hwnd)
                control.stop()
        except Exception:
            # 回调里抛出的异常会让后台线程终止并在 stop() 时再抛出，这里只记日志
            logger.exception("处理 WGC 帧时出错 hwnd=0x%X", self._hwnd)

    def _on_closed(self) -> None:
        """目标窗口关闭（或会话结束）时由 WGC 调用。"""
        with self._cond:
            self._closed = True
            self._cond.notify_all()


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


class _BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD),
        ("biWidth", wintypes.LONG),
        ("biHeight", wintypes.LONG),
        ("biPlanes", wintypes.WORD),
        ("biBitCount", wintypes.WORD),
        ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD),
        ("biXPelsPerMeter", wintypes.LONG),
        ("biYPelsPerMeter", wintypes.LONG),
        ("biClrUsed", wintypes.DWORD),
        ("biClrImportant", wintypes.DWORD),
    ]


class _BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", _BITMAPINFOHEADER), ("bmiColors", wintypes.DWORD * 1)]


class _GdiLibs:
    """本模块专用的 user32 / gdi32 实例。

    单独创建 ``WinDLL`` 实例来声明函数原型，避免改动 ``wm.winapi`` 中共享实例的
    argtypes；显式声明句柄类型可防止 64 位句柄被截断成 32 位 int。
    """

    def __init__(self) -> None:
        win_dll: Any = getattr(ctypes, "WinDLL")  # noqa: B009 - Linux 上 ctypes 没有 WinDLL
        self.user32: Any = win_dll("user32", use_last_error=True)
        self.gdi32: Any = win_dll("gdi32", use_last_error=True)
        u32, g32 = self.user32, self.gdi32

        u32.GetDC.argtypes = [wintypes.HWND]
        u32.GetDC.restype = wintypes.HDC
        u32.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
        u32.ReleaseDC.restype = ctypes.c_int
        u32.PrintWindow.argtypes = [wintypes.HWND, wintypes.HDC, wintypes.UINT]
        u32.PrintWindow.restype = wintypes.BOOL
        u32.RedrawWindow.argtypes = [wintypes.HWND, ctypes.c_void_p, wintypes.HANDLE, wintypes.UINT]
        u32.RedrawWindow.restype = wintypes.BOOL

        g32.CreateCompatibleDC.argtypes = [wintypes.HDC]
        g32.CreateCompatibleDC.restype = wintypes.HDC
        g32.DeleteDC.argtypes = [wintypes.HDC]
        g32.DeleteDC.restype = wintypes.BOOL
        g32.CreateDIBSection.argtypes = [
            wintypes.HDC,
            ctypes.POINTER(_BITMAPINFO),
            wintypes.UINT,
            ctypes.POINTER(ctypes.c_void_p),
            wintypes.HANDLE,
            wintypes.DWORD,
        ]
        g32.CreateDIBSection.restype = wintypes.HBITMAP
        g32.SelectObject.argtypes = [wintypes.HDC, wintypes.HGDIOBJ]
        g32.SelectObject.restype = wintypes.HGDIOBJ
        g32.DeleteObject.argtypes = [wintypes.HGDIOBJ]
        g32.DeleteObject.restype = wintypes.BOOL
        g32.GdiFlush.argtypes = []
        g32.GdiFlush.restype = wintypes.BOOL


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
    """用 ``PrintWindow(PW_RENDERFULLCONTENT)`` 把窗口画到内存位图里再裁剪。

    步骤：创建与屏幕兼容的内存 DC → 创建 32 位自顶向下的 DIB（像素直接可读）→
    选入 DC → 让窗口把自己画进来 → 复制并裁剪 → 在 finally 中按创建的逆序释放所有 GDI 句柄
    （GDI 句柄是进程级有限资源，泄漏多了整个程序会画不出东西）。

    Raises:
        CaptureError: 窗口尺寸无效或 GDI / PrintWindow 调用失败。
    """
    outer, visible = _get_window_rects(hwnd)
    width, height = outer.width, outer.height
    if width <= 0 or height <= 0:
        raise CaptureError(f"窗口尺寸无效 {width}x{height} (hwnd=0x{hwnd:X})")

    gdi = _get_gdi()
    u32, g32 = gdi.user32, gdi.gdi32
    screen_dc = mem_dc = bitmap = old_obj = None
    try:
        screen_dc = u32.GetDC(None)
        if not screen_dc:
            raise CaptureError("GetDC 失败")
        mem_dc = g32.CreateCompatibleDC(screen_dc)
        if not mem_dc:
            raise CaptureError("CreateCompatibleDC 失败")

        bmi = _BITMAPINFO()
        bmi.bmiHeader.biSize = ctypes.sizeof(_BITMAPINFOHEADER)
        bmi.bmiHeader.biWidth = width
        bmi.bmiHeader.biHeight = -height  # 负数 = 自顶向下，第 0 行就是图像顶部
        bmi.bmiHeader.biPlanes = 1
        bmi.bmiHeader.biBitCount = 32  # BGRA，每行天然 4 字节对齐，无需处理行填充
        bmi.bmiHeader.biCompression = _BI_RGB
        bits = ctypes.c_void_p()
        bitmap = g32.CreateDIBSection(
            mem_dc, ctypes.byref(bmi), _DIB_RGB_COLORS, ctypes.byref(bits), None, 0
        )
        if not bitmap or not bits.value:
            raise CaptureError("CreateDIBSection 失败")
        old_obj = g32.SelectObject(mem_dc, bitmap)

        if not u32.PrintWindow(hwnd, mem_dc, _PW_RENDERFULLCONTENT):
            err = getattr(ctypes, "get_last_error")()  # noqa: B009 - 仅 Windows 有此函数
            raise CaptureError(f"PrintWindow 失败 (hwnd=0x{hwnd:X}, err={err})")
        g32.GdiFlush()  # 确保 GDI 批处理的绘制已真正写入位图内存

        buffer = (ctypes.c_ubyte * (width * height * 4)).from_address(bits.value)
        bgra = np.frombuffer(buffer, dtype=np.uint8).reshape(height, width, 4)
        # crop_to_visible 会复制数据，之后释放位图是安全的
        return crop_to_visible(bgra, outer, visible)
    finally:
        if old_obj and mem_dc:
            g32.SelectObject(mem_dc, old_obj)
        if bitmap:
            g32.DeleteObject(bitmap)
        if mem_dc:
            g32.DeleteDC(mem_dc)
        if screen_dc:
            u32.ReleaseDC(None, screen_dc)


# ---------------------------------------------------------------------------
# 帧来源抽象：让 wait_for_stable 的控制流可以用假数据测试
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _SourceFrame:
    """交给稳定性判断的一帧。

    Attributes:
        seq: 帧序号（单调递增）。
        timestamp: 帧产生时间（与传入的 clock 同一时间基准，秒）。
        image: 已裁剪的 BGR 图像；``None`` 表示这帧尺寸与窗口当前尺寸不符（改尺寸前的旧帧）。
    """

    seq: int
    timestamp: float
    image: ImageU8 | None


class _FrameSource(Protocol):
    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> _SourceFrame | None:
        """返回序号大于 ``after_seq`` 的最新帧，最多阻塞 ``timeout_ms``；超时返回 None。"""
        ...


class _WgcSource:
    """把 :class:`WindowCapturer` 的原始帧按窗口当前尺寸校验并裁剪。"""

    def __init__(
        self,
        capturer: WindowCapturer,
        hwnd: int,
        rects_fn: Callable[[int], tuple[Rect, Rect]] | None = None,
        nudge_fn: Callable[[int], None] | None = None,
    ) -> None:
        self._capturer = capturer
        self._hwnd = hwnd
        # 默认值在运行时才解析为模块函数，方便测试用 monkeypatch 替换
        self._rects_fn = rects_fn or _get_window_rects
        self._nudge_fn = nudge_fn or _nudge_redraw
        self._nudged = False

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> _SourceFrame | None:
        raw: RawFrame | None
        if not self._nudged and timeout_ms > _NUDGE_AFTER_MS:
            raw = self._capturer.wait_new_frame(after_seq, _NUDGE_AFTER_MS)
            if raw is None:
                # 等了一会儿还没有新帧：请窗口重绘一次（每个来源只推一次）
                self._nudged = True
                self._nudge_fn(self._hwnd)
                raw = self._capturer.wait_new_frame(after_seq, timeout_ms - _NUDGE_AFTER_MS)
        else:
            raw = self._capturer.wait_new_frame(after_seq, timeout_ms)
        if raw is None:
            return None
        return self._convert(raw)

    def _convert(self, raw: RawFrame) -> _SourceFrame:
        outer, visible = self._rects_fn(self._hwnd)
        height, width = int(raw.bgra.shape[0]), int(raw.bgra.shape[1])
        if not frame_matches_window(width, height, outer, visible):
            logger.debug(
                "丢弃尺寸不符的帧 #%d: frame=%dx%d outer=%dx%d visible=%dx%d",
                raw.seq,
                width,
                height,
                outer.width,
                outer.height,
                visible.width,
                visible.height,
            )
            return _SourceFrame(raw.seq, raw.timestamp, None)
        return _SourceFrame(raw.seq, raw.timestamp, crop_to_visible(raw.bgra, outer, visible))


class _PrintWindowSource:
    """每次调用都用 PrintWindow 现拍一张（总是“新帧”，不阻塞）。"""

    def __init__(
        self,
        hwnd: int,
        grab_fn: Callable[[int], ImageU8] | None = None,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        self._hwnd = hwnd
        self._grab_fn = grab_fn or _capture_printwindow
        self._clock = clock
        self._seq = 0

    def wait_new_frame(self, after_seq: int, timeout_ms: float) -> _SourceFrame | None:
        self._seq = max(self._seq, after_seq) + 1
        return _SourceFrame(self._seq, self._clock(), self._grab_fn(self._hwnd))


def _wait_for_stable_core(
    source: _FrameSource,
    *,
    max_ms: float,
    diff_threshold: float,
    settle_ms: float,
    clock: Callable[[], float],
    sleep: Callable[[float], None],
) -> ImageU8 | None:
    """``wait_for_stable`` 的控制流（与 Win32 无关，可用假来源 + 假时钟测试）。

    流程：
    1. 等一张尺寸正确的帧作为“参照帧”（改尺寸前的旧帧会被跳过）；
    2. 从参照帧产生时刻起等 ``settle_ms``，再取最新帧：
       - 没有新帧：WGC 只在内容变化时才送帧，说明画面已经静止 → 稳定，返回参照帧；
       - 新帧与参照帧差异 < 阈值 → 稳定，返回新帧；
       - 否则新帧成为参照帧，重复第 2 步；
    3. 总耗时到 ``max_ms`` 仍未稳定：返回最近一张尺寸正确的帧（可能为 ``None``）。
    """
    deadline = clock() + max_ms / 1000.0
    settle_s = settle_ms / 1000.0
    seen_seq = -1
    ref: _SourceFrame | None = None
    best: ImageU8 | None = None

    while True:
        before = clock()
        remaining_s = deadline - before
        if remaining_s <= _MIN_REMAINING_S:
            break

        if ref is None:
            frame = source.wait_new_frame(seen_seq, remaining_s * 1000.0)
            if frame is None:
                if clock() <= before:
                    sleep(min(0.005, remaining_s))  # 防御：来源没真正阻塞时避免空转
                continue
            seen_seq = frame.seq
            if frame.image is not None:
                ref = frame
                best = frame.image
            continue

        ref_image = ref.image
        assert ref_image is not None  # 只有尺寸正确（image 非 None）的帧才会成为参照帧
        # 用“计划醒来的时刻”做判断，而不是睡醒后再量一次时间：
        # 浮点误差可能让“刚好等够 settle_ms”被量成差一点点，导致空转
        target = ref.timestamp + settle_s
        cut_by_deadline = target > deadline
        delay = (deadline if cut_by_deadline else target) - clock()
        if delay > 0:
            sleep(delay)
        frame = source.wait_new_frame(seen_seq, 0.0)
        if frame is None:
            if not cut_by_deadline:
                return ref_image  # 整个 settle 期间没有新帧 → 稳定
            break
        seen_seq = frame.seq
        if frame.image is None:
            ref = None  # 窗口尺寸又变了，重新找参照帧
        else:
            best = frame.image
            if frame_diff(ref_image, frame.image) < diff_threshold:
                return frame.image
            ref = frame
        if cut_by_deadline:
            break

    logger.debug("wait_for_stable 在 %.0f ms 内未等到稳定画面，返回最近一帧", max_ms)
    return best


# ---------------------------------------------------------------------------
# 模块级会话缓存
# ---------------------------------------------------------------------------

_CACHE_LOCK = threading.Lock()
_cached_capturer: WindowCapturer | None = None
_wgc_disabled_hwnds: set[int] = set()
_wgc_globally_unavailable = False
_atexit_registered = False


def _get_cached_capturer(hwnd: int) -> WindowCapturer | None:
    """取得（必要时新建）针对 ``hwnd`` 的 WGC 会话；WGC 不可用时返回 ``None``。

    缓存策略：全局只保留一个会话（探测每次只针对一个窗口），目标换了就关掉旧的。
    整个过程持有缓存锁：新建会话约 100 ms，期间其他线程等待即可，换来逻辑简单。
    """
    global _cached_capturer, _wgc_globally_unavailable, _atexit_registered
    with _CACHE_LOCK:
        if _wgc_globally_unavailable or hwnd in _wgc_disabled_hwnds:
            return None
        current = _cached_capturer
        if current is not None and current.hwnd == hwnd and current.is_alive:
            current.touch()
            return current
        _cached_capturer = None
        if current is not None:
            current.close()

        capturer = WindowCapturer(hwnd)
        try:
            capturer.start()
        except CaptureUnavailableError as exc:
            if isinstance(exc.__cause__, ImportError):
                _wgc_globally_unavailable = True
            else:
                _wgc_disabled_hwnds.add(hwnd)
            logger.info("WGC 不可用，改用 PrintWindow: %s", exc)
            return None
        if not _atexit_registered:
            # 解释器退出前停掉后台线程，避免它在 Python 关闭过程中回调
            atexit.register(close_all)
            _atexit_registered = True
        _cached_capturer = capturer
        return capturer


def _disable_wgc_for(hwnd: int, capturer: WindowCapturer, reason: str) -> None:
    """该窗口的 WGC 一帧都没送来：本进程内不再对它使用 WGC，避免每次都白等。"""
    global _cached_capturer
    logger.info("hwnd=0x%X 的 WGC %s，此后改用 PrintWindow", hwnd, reason)
    with _CACHE_LOCK:
        _wgc_disabled_hwnds.add(hwnd)
        if _cached_capturer is capturer:
            _cached_capturer = None
    capturer.close()


def close_all() -> None:
    """关闭缓存的 WGC 会话，并清除“某窗口 WGC 不可用”的记忆。"""
    global _cached_capturer
    with _CACHE_LOCK:
        capturer = _cached_capturer
        _cached_capturer = None
        _wgc_disabled_hwnds.clear()
    if capturer is not None:
        capturer.close()


# ---------------------------------------------------------------------------
# 公共接口
# ---------------------------------------------------------------------------


def _grab_wgc(capturer: WindowCapturer, hwnd: int, timeout_ms: float) -> ImageU8 | None:
    """从会话中取一张尺寸正确的帧；最新帧已合格就直接用，否则最多等 ``timeout_ms``。"""
    source = _WgcSource(capturer, hwnd)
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
        image = _grab_wgc(capturer, hwnd, _FIRST_FRAME_TIMEOUT_MS)
        if image is None and capturer.frame_count == 0:
            _disable_wgc_for(hwnd, capturer, f"{_FIRST_FRAME_TIMEOUT_MS:.0f} ms 内没有首帧")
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
) -> np.ndarray[Any, Any]:
    """改尺寸后等待窗口重绘完成，返回稳定下来的画面。

    判定稳定：拿到与窗口当前尺寸相符的帧后，间隔至少 ``settle_ms`` 再看一次，
    两帧差异（:func:`frame_diff`）小于 ``diff_threshold``，或这段时间里 WGC 根本没送新帧
    （WGC 只在画面变化时送帧）。到 ``max_ms`` 仍未稳定则返回最近一帧并记 debug 日志。
    会阻塞调用线程，请在工作线程中调用。

    Args:
        hwnd: 目标窗口句柄。
        max_ms: 最长等待时间（毫秒）。
        diff_threshold: 视为“没变化”的帧差上限，范围 0–1。
        settle_ms: 两次比较之间的最短间隔（毫秒）。

    Returns:
        与 :func:`capture_window` 相同格式的 BGR 图像。

    Raises:
        ValueError: 句柄无效或窗口已最小化。
        CaptureError: 所有后端都失败。
    """
    _check_capturable(hwnd)
    capturer = _get_cached_capturer(hwnd)
    options: dict[str, Any] = {
        "max_ms": max_ms,
        "diff_threshold": diff_threshold,
        "settle_ms": settle_ms,
        "clock": time.monotonic,
        "sleep": time.sleep,
    }
    if capturer is not None:
        image = _wait_for_stable_core(_WgcSource(capturer, hwnd), **options)
        if image is None and capturer.frame_count == 0:
            _disable_wgc_for(hwnd, capturer, f"{max_ms} ms 内没有任何帧")
        if image is not None and not is_mostly_black(image):
            return image
        return _prefer_non_black(hwnd, image)[0]

    image = _wait_for_stable_core(_PrintWindowSource(hwnd), **options)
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
            image = wait_for_stable(hwnd)
            elapsed_ms = (time.perf_counter() - start) * 1000.0
            print(f"wait_for_stable shape={image.shape} {elapsed_ms:.1f} ms")
        if args.save and image is not None:
            path = save_debug_image(image, f"capture-{info.process_name}")
            print(f"已保存: {path}" if path else "保存失败（见日志）")
    finally:
        close_all()
    return 0


if __name__ == "__main__":
    raise SystemExit(_cli_main(sys.argv[1:]))
