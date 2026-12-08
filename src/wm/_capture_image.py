"""截图帧的裁剪、比较与本地调试图像保存。"""

from __future__ import annotations

import itertools
import logging
import os
import re
import time
from collections.abc import Sequence
from pathlib import Path
from typing import TYPE_CHECKING, Any

import numpy as np

if TYPE_CHECKING:
    import numpy.typing as npt

    from wm.types import Rect

    ImageU8 = npt.NDArray[np.uint8]


logger = logging.getLogger("wm.capture")


# 判定“全黑帧”的阈值：抓图失败时通常是纯 0；终端深色背景约为 12，不应被判为黑屏
_BLACK_LEVEL = 4
_BLACK_FRACTION = 0.995

# 帧差计算时先缩小到的最大宽度（像素）
_DIFF_MAX_WIDTH = 256


# 帧差“平台期”判定：连续 3 次帧差彼此相差不超过 ±30%，视为稳定动画（视频、动图）而非重排
_PLATEAU_COUNT = 3
_PLATEAU_TOLERANCE = 0.3

_DEBUG_DIR_PARTS = ("AdaptiveWM", "debug")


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


def is_diff_plateau(
    diffs: Sequence[float],
    *,
    count: int = _PLATEAU_COUNT,
    tolerance: float = _PLATEAU_TOLERANCE,
) -> bool:
    """判断最近 ``count`` 次帧差是否进入“平台期”（彼此都在均值的 ±``tolerance`` 以内）。

    为什么需要它：窗口里有视频或动图（B 站播放器、动态缩略图）时，画面永远在变，
    单看“帧差 < 阈值”永远等不到稳定，只能白白耗到 ``max_ms``。而重新排版的帧差是
    “一次大、然后归零”，视频的帧差则是“持续且幅度差不多”。连续几次帧差大小接近，
    说明变化来自稳定的动画而不是排版，可以认为布局已经稳定。

    Args:
        diffs: 按时间顺序的帧差序列（只取最后 ``count`` 个）。
        count: 需要的连续次数。
        tolerance: 相对均值允许的偏差比例。
    """
    if count <= 0 or len(diffs) < count:
        return False
    recent = list(diffs[-count:])
    mean = sum(recent) / count
    if mean <= 0:
        return False
    return all(abs(d - mean) <= tolerance * mean for d in recent)


# ---------------------------------------------------------------------------
# 调试图片输出
# ---------------------------------------------------------------------------

_debug_counter = itertools.count(1)
DEFAULT_DEBUG_IMAGE_MAX_AGE_S = 86400.0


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


def cleanup_debug_images(
    max_age_s: float = DEFAULT_DEBUG_IMAGE_MAX_AGE_S,
    *,
    now: float | None = None,
    directory: Path | None = None,
) -> int:
    """清理超过 ``max_age_s`` 秒的调试 PNG，默认 24 小时（86400 秒），返回删除数量。"""
    if max_age_s < 0:
        return 0
    target_dir = directory if directory is not None else debug_dir()
    if not target_dir.is_dir():
        return 0
    current = time.time() if now is None else float(now)
    removed = 0
    try:
        entries = list(target_dir.iterdir())
    except OSError:
        logger.warning("遍历调试图片目录失败: %s", target_dir, exc_info=True)
        return 0
    for entry in entries:
        if entry.suffix.lower() != ".png" or not entry.is_file():
            continue
        try:
            # 严格大于 max_age_s 才视为过期，恰好到达边界秒数保留
            if current - entry.stat().st_mtime > max_age_s:
                entry.unlink()
                removed += 1
        except OSError:
            logger.warning("清理过期调试图片失败: %s", entry.name, exc_info=True)
    return removed


def save_debug_image(img: np.ndarray[Any, Any], tag: str, *, enabled: bool = True) -> Path | None:
    """把图像保存为 PNG 到 ``%LOCALAPPDATA%\\AdaptiveWM\\debug\\``，用于人工排查。

    使用 ``cv2.imencode`` + ``Path.write_bytes`` 而不是 ``cv2.imwrite``：
    OpenCV 在 Windows 上无法处理含中文的路径（用户名是中文时 LOCALAPPDATA 就含中文）。

    Args:
        img: BGR / BGRA / 灰度图像。
        tag: 文件名标签（会被清洗为安全字符）。
        enabled: 显式调试开关；关闭时不写磁盘直接返回 ``None``。

    Returns:
        写入的文件路径；关闭、图像为空或写入失败时返回 ``None``（只记日志，不抛异常）。
    """
    if not enabled or img.size == 0:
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
