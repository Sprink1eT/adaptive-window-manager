"""多帧截图找视频黑边（纯函数，只依赖 numpy / cv2）。

思路：视频被“信箱式”（上下黑边）或“柱式”（左右黑边）放进窗口时，黑边是整行/整列几乎
全黑且不随时间变化的区域。关键的抗误判手段是**对多帧取黑边厚度的最小值**：暗场景只会
让黑边“看起来更厚”，不会让它更薄，所以最小值天然不受暗场景影响。

其余防线：
- 浏览器顶部的工具栏/标签栏是“不黑且不动”的静态行，先把它们从检测区域里排除；
- 上下（或左右）黑边必须大致对称，否则更可能是控制条/侧栏而不是黑边；
- 画面内部必须跨帧有变化，暂停或静态页不动作；
- 各帧黑边厚度波动大时降低置信度（说明有暗场景在干扰）。
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any, Final

import cv2
import numpy as np

from wm.types import Rect

# 窗口截图自带 1px 左右的灰色边框（DWM），会让“整行全黑”的判断失败，先裁掉最外一圈
_EDGE_TRIM: Final[int] = 2
# 缩小后的检测宽度：既够分辨 1% 级别的黑边，又让 8 帧的统计在几毫秒内完成
_SMALL_WIDTH: Final[int] = 480
# 灰度低于它算“黑”（0-255）。播放器的黑边是纯 0；阈值再大，深色画面（约 15~25）会被当成黑边
_BLACK_LEVEL: Final[int] = 8
# 一行/列里亮像素占比达到它才算“画面”（黑边里的弹幕、字幕、进度条都远低于它）
_VIDEO_ROW_FRACTION: Final[float] = 0.3
# 画面段至少占该方向长度的这个比例，否则当作没找到
_MIN_VIDEO_FRACTION: Final[float] = 0.15
# 画面段之后紧贴尽头的窄亮线（进度条、滚动条）不超过该方向长度的这个比例，不算黑边
_THIN_TAIL_FRACTION: Final[float] = 0.04
# 黑边占该方向长度小于它视为没有黑边（缩放取整误差）
_MIN_BAR_FRACTION: Final[float] = 0.015
# 两侧黑边厚度之差不超过该比例才算对称
_SYMMETRY_TOLERANCE: Final[float] = 0.03
# 顶部“不黑且不动”的行视为浏览器外壳：时间标准差小于它即“不动”
_STATIC_STD: Final[float] = 1.5
# 画面内部时间标准差均值低于它视为静止（暂停/静态页）
_PLAYING_STD: Final[float] = 0.8
# 整帧平均亮度低于它视为加载中/黑屏，不判断
_ALL_BLACK_MEAN: Final[float] = 4.0
# 黑边总厚度超过该比例视为异常（几乎整屏都是黑）
_MAX_BAR_TOTAL: Final[float] = 0.8
# 吸附到常见比例的相对误差上限（测得值比标准值小 / 大）
_SNAP_BELOW: Final[float] = 0.02
_SNAP_ABOVE: Final[float] = 0.06

COMMON_RATIOS: Final[tuple[float, ...]] = (
    9 / 16,
    1.0,
    4 / 3,
    16 / 10,
    16 / 9,
    21 / 9,
    2.39,
)


@dataclass(frozen=True)
class VideoDetection:
    """一次黑边检测的结果。

    Attributes:
        region: 参与检测的区域（帧坐标，物理像素）：整帧去掉顶部静态外壳。
        video: 视频画面矩形（帧坐标，物理像素）。
        ratio: 画面宽高比（``video`` 的 w/h）。
        snapped_ratio: 吸附到常见比例后的值；不在容差内则等于 ``ratio``。
        has_bars: 是否检测到有意义的黑边。
        confidence: 0~1。各帧黑边厚度越稳定、帧数越多越高。
    """

    region: Rect
    video: Rect
    ratio: float
    snapped_ratio: float
    has_bars: bool
    confidence: float


def snap_ratio(ratio: float) -> float:
    """把比例吸附到最近的常见比例，否则原样返回。

    容差不对称：画面边缘偏暗只会让黑边“看起来更厚”、画面“看起来更宽”，
    所以测得的比例允许比标准比例大 6%，只允许小 2%。
    """
    best = min(COMMON_RATIOS, key=lambda r: abs(r - ratio) / r)
    err = (ratio - best) / best
    if -_SNAP_BELOW <= err <= _SNAP_ABOVE:
        return best
    return ratio


def _to_small_gray_stack(frames: Sequence[np.ndarray[Any, Any]]) -> np.ndarray[Any, Any]:
    """所有帧转成缩小的灰度 float32 堆栈，形状 ``(n, h, w)``。"""
    height, width = frames[0].shape[:2]
    scale = min(1.0, _SMALL_WIDTH / width)
    size = (max(1, round(width * scale)), max(1, round(height * scale)))
    out = []
    for frame in frames:
        gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY) if frame.ndim == 3 else frame
        small = cv2.resize(gray, size, interpolation=cv2.INTER_AREA)
        out.append(small.astype(np.float32))
    return np.stack(out)


def _leading_run(mask: np.ndarray[Any, Any]) -> int:
    """布尔数组开头连续 True 的个数。"""
    if mask.size == 0 or not mask[0]:
        return 0
    false_at = np.flatnonzero(~mask)
    return int(false_at[0]) if false_at.size else int(mask.size)


def _chrome_top_rows(stack: np.ndarray[Any, Any]) -> int:
    """顶部浏览器外壳的行数：开头连续“不黑且不动”的行。"""
    mean_img = stack.mean(axis=0)
    std_img = stack.std(axis=0)
    row_bright = (mean_img > _BLACK_LEVEL).mean(axis=1) > 0.5
    row_static = std_img.mean(axis=1) < _STATIC_STD
    return _leading_run(row_bright & row_static)


def _video_span(bright_frac: np.ndarray[Any, Any]) -> tuple[int, int] | None:
    """逐行/列“亮像素比例”里最长的一段连续“画面”区间 ``[start, end)``。

    为什么不用“整行全黑”：真实播放器的黑边里有弹幕文字、进度条细线、滚动条，
    整行全黑的判断会被它们打断。画面行的亮像素占比很高（>= ``_VIDEO_ROW_FRACTION``），
    而弹幕行、细线都远低于它或者很窄，取最长连续段就能把它们排除。
    """
    mask = np.concatenate(([False], bright_frac >= _VIDEO_ROW_FRACTION, [False]))
    edges = np.flatnonzero(mask[1:] != mask[:-1])
    if edges.size == 0:
        return None
    starts, ends = edges[0::2], edges[1::2]
    best = int(np.argmax(ends - starts))
    if ends[best] - starts[best] < _MIN_VIDEO_FRACTION * bright_frac.size:
        return None
    return int(starts[best]), int(ends[best])


def _span_bars(bright_frac: np.ndarray[Any, Any]) -> tuple[int, int]:
    """(近侧, 远侧) 黑边厚度。找不到画面段（全黑帧）时按整段算黑边，交给跨帧取最小值淘汰。

    远侧尽头的窄亮线（进度条、滚动条）不算画面，也不算黑边：有效长度截到它的起点。
    """
    length = bright_frac.size
    span = _video_span(bright_frac)
    if span is None:
        return length, length
    start, end = span
    effective_end = length
    thin = np.flatnonzero(bright_frac[end:] >= _VIDEO_ROW_FRACTION)
    if thin.size and length - (end + int(thin[0])) <= (_THIN_TAIL_FRACTION * length):
        effective_end = end + int(thin[0])
    return start, effective_end - end


def _bars_per_frame(
    region: np.ndarray[Any, Any],
) -> tuple[int, int, int, int]:
    """单帧在检测区域内的 (上, 下, 左, 右) 黑边厚度（缩小后的像素）。"""
    bright = region > _BLACK_LEVEL
    top, bottom = _span_bars(bright.mean(axis=1))
    rows = bright[top : region.shape[0] - bottom] if top + bottom < region.shape[0] else bright
    left, right = _span_bars(rows.mean(axis=0))
    return top, bottom, left, right


def _axis_bars(thickness: np.ndarray[Any, Any], length: int) -> tuple[int, int, float]:
    """两侧黑边取各帧最小值并检查对称；返回 (近侧, 远侧, 波动比例)。

    ``thickness`` 形状 ``(n, 2)``。不对称或太薄时返回 (0, 0, 0.0)。
    """
    mins = thickness.min(axis=0)
    near, far = int(mins[0]), int(mins[1])
    if near < _MIN_BAR_FRACTION * length and far < _MIN_BAR_FRACTION * length:
        return 0, 0, 0.0
    if abs(near - far) > _SYMMETRY_TOLERANCE * length:
        return 0, 0, 0.0  # 只有一侧有黑边：更像控制条/侧栏，不采纳
    spread = float((thickness.max(axis=0) - thickness.min(axis=0)).max()) / length
    # 播放器的黑边两侧一样厚；画面边缘偏暗只会让某一侧“看起来更厚”，取小的那侧
    thin = min(near, far)
    return thin, thin, spread


def detect_video_rect(frames: Sequence[np.ndarray[Any, Any]]) -> VideoDetection | None:
    """从多帧截图里找出视频画面矩形。

    Args:
        frames: 同一窗口、时间上分开的多帧截图（BGR 或灰度，尺寸必须一致），建议 6~8 帧、
            间隔 150~250 ms。至少 3 帧才有“最小值”抗暗场景的效果。

    Returns:
        检测结果；帧数不足、尺寸不一致、整屏黑、画面静止（暂停/静态页）、黑边吞掉大半画面
        时返回 ``None``。没有黑边时也返回结果，``has_bars`` 为 ``False``。
    """
    if len(frames) < 3:
        return None
    shape = frames[0].shape[:2]
    if any(f.shape[:2] != shape for f in frames):
        return None
    if min(shape) <= 8 * _EDGE_TRIM:
        return None
    t = _EDGE_TRIM
    det = _detect_trimmed([f[t:-t, t:-t] for f in frames])
    if det is None:
        return None
    return VideoDetection(
        region=Rect(det.region.x + t, det.region.y + t, det.region.width, det.region.height),
        video=Rect(det.video.x + t, det.video.y + t, det.video.width, det.video.height),
        ratio=det.ratio,
        snapped_ratio=det.snapped_ratio,
        has_bars=det.has_bars,
        confidence=det.confidence,
    )


def _detect_trimmed(frames: Sequence[np.ndarray[Any, Any]]) -> VideoDetection | None:
    """``detect_video_rect`` 的主体：帧已去掉最外一圈边框，坐标相对裁剪后的帧。"""
    shape = frames[0].shape[:2]
    full_h, full_w = shape
    stack = _to_small_gray_stack(frames)
    small_h, small_w = stack.shape[1:]
    if float(stack.mean()) < _ALL_BLACK_MEAN:
        return None

    chrome = _chrome_top_rows(stack)
    if chrome >= small_h * 0.6:
        return None  # 几乎整屏都是静态页面，不是视频
    region_stack = stack[:, chrome:, :]
    reg_h = small_h - chrome

    per_frame = np.array([_bars_per_frame(region_stack[i]) for i in range(len(frames))])
    top, bottom, spread_v = _axis_bars(per_frame[:, 0:2], reg_h)
    left, right, spread_h = _axis_bars(per_frame[:, 2:4], small_w)
    if top + bottom > _MAX_BAR_TOTAL * reg_h or left + right > _MAX_BAR_TOTAL * small_w:
        return None

    inner = region_stack[:, top : reg_h - bottom, left : small_w - right]
    if inner.size == 0 or float(inner.std(axis=0).mean()) < _PLAYING_STD:
        return None  # 画面静止

    sx = full_w / small_w
    sy = full_h / small_h
    chrome_px = round(chrome * sy)
    region = Rect(0, chrome_px, full_w, full_h - chrome_px)
    vx = round(left * sx)
    vy = chrome_px + round(top * sy)
    vw = full_w - round(left * sx) - round(right * sx)
    vh = region.height - round(top * sy) - round(bottom * sy)
    video = Rect(vx, vy, vw, vh)

    has_bars = (top + bottom + left + right) > 0
    ratio = vw / vh
    # 黑边厚度各帧波动越大越可能有暗场景干扰；帧数越多越可信
    stability = max(0.0, 1.0 - 8.0 * max(spread_v, spread_h))
    confidence = round(min(1.0, len(frames) / 6.0) * stability, 3)
    return VideoDetection(
        region=region,
        video=video,
        ratio=ratio,
        snapped_ratio=snap_ratio(ratio),
        has_bars=has_bars,
        confidence=confidence,
    )
