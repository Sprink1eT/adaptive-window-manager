"""窗口截图的“布局签名”：用来发现布局断点（纯图像分析，不依赖 Windows）。

为什么需要它：探测器会把窗口宽度一步步改小 / 改大，每一步截一张图。响应式界面在某些宽度
会“换挡”——侧栏消失、三栏变两栏、卡片网格从 5 列变成 4 列。这些宽度就是断点。
只要给每张截图算一个能区分“挡位”的小签名，相邻两步签名不同，就说明中间跨过了断点。

签名由两部分组成：

- **分隔线**（``separators``）：贯穿区域大部分高度的竖直边缘，即窗格边界。
  可能是 1px 的浅色 / 深色线，也可能只是背景色的台阶（侧栏比主区暗一点）。
- **内容列数**（``columns``）：把每个 x 是否“有内容”投影成一维剖面，用间距阈值把
  字间 / 词间的小空隙填平、保留卡片之间的沟槽（gutter），再数有几段连续内容。

设计取舍：

- 只看水平方向的灰度差（相邻像素左右之差）。竖线、文字笔画、图片纹理都会产生水平差；
  贯穿全宽的横线（标题栏下沿、分割横线）只在两端有水平差，天然不会被算成“内容”。
- 先把行数降采样到约 360 行（``INTER_AREA`` 等于“竖直方向求平均再抽行”），x 方向保持
  原分辨率：分隔线只有 1px 宽，x 方向绝不能缩；而竖直方向抽行几乎不丢信息，
  还让 2560×1392 的截图在几毫秒内算完。先求平均再抽行（而不是直接隔行取）是为了
  避免点状虚线这类“隔行出现”的图案被抽样恰好抽没。
- 所有像素阈值都按 ``dpi / 96`` 缩放，150% 缩放下界面元素整体放大 1.5 倍，阈值也一样。
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any

import cv2
import numpy as np

# ---------------------------------------------------------------------------
# 常量（像素值都是 96 DPI 下的数值，使用时乘以 dpi/96）
# ---------------------------------------------------------------------------

# 默认跳过的顶部标题栏高度。Win11 标题栏约 32px，Electron / VS Code 系自绘标题栏约 30–40px；
# 取 40 能把它整体切掉。标题栏里的按钮、标签页横贯全宽，会把内容列之间的沟槽“填满”。
_TITLE_BAND_PX = 40

# 降采样后的目标行数。360 行足够统计“某个 x 在多少行里出现边缘”，又让计算量与窗口高度无关。
_TARGET_ROWS = 360

# --- 分隔线 ---
# 相邻像素灰度差 ≥ 这个值就算“这一行在这里有竖直边缘”。截图是无损的，纯色背景的差恰好是 0，
# 所以阈值可以很低：深色主题里窗格之间的背景差常常只有 8–15 级（#1E1E1E 对 #2B2B2B），
# 1px 分隔线也常只差十几级。3 级以下的差只来自渐变背景，不算边缘。
_SEP_DIFF = 3
# 在 ≥ 70% 的行里都有边缘，才算“贯穿区域大部分高度”。留 30% 余量给选中行高亮、
# 窗格顶部的工具栏、底部状态栏等把分隔线局部“盖住”的地方。
_SEP_MIN_COVERAGE = 0.7
# “突出度”：分隔线所在 x 的覆盖率必须比两侧邻域高出这么多。
# 照片、视频播放器这类纹理区域每个 x 的覆盖率都接近 100%，但它们是“一片”而不是“一条”，
# 靠这一条与真正的细线区分开。
_SEP_MIN_PROMINENCE = 0.35
# 距离在这个范围内的候选分隔线合并成一条（1px 线会产生左右两个边缘；线旁边还可能有阴影）。
_SEP_MERGE_PX = 4
# 离区域左右边缘这么近的竖线视为窗口边框，不算窗格边界。
_SEP_EDGE_MARGIN_PX = 6

# --- 内容列 ---
# 前景阈值：灰度差 ≥ 24 才算内容（文字、图标、图片）。比分隔线阈值高得多，
# 这样淡淡的背景台阶、浅色卡片底色都不会变成“内容”；文字对背景的对比度通常 ≥ 60 级，
# 即使降采样时被平均掉一部分也仍高于 24。
_FG_DIFF = 24
# 间距阈值：两段内容之间的空白 < 16px 视为同一块（填平），≥ 16px 视为沟槽（分开）。
# 为什么是 16 而不是 scorer 里的 24：
#   - 词间空格：14–16px 正文字体约 4–5px，32px 的大标题也只有 8–10px；中文没有空格，
#     字与字之间只有 1–3px。所以 < 16 的空隙基本都是“同一段文字内部”。
#   - 卡片 / 网格沟槽：常见设计系统的最小 gutter 是 16px（Material 16/24，Bootstrap 24），
#     B 站视频卡片网格的列间距是 20px 左右。用 24 会把 20px 的沟槽填平，数不出列。
_GAP_PX = 16
# 宽度不足 24px 的内容块忽略（零散的小图标、滚动条滑块、孤立的标点），它们不构成“列”。
_MIN_RUN_PX = 24
# 竖线剔除：某个 x 在 ≥ 5% 的行里有前景，而且两侧邻域的前景覆盖率都不到它的 1/2.5，
# 就认为是一条细竖线（分隔线、滚动条边、缩进参考线），不是内容。
_LINE_MIN_COVERAGE = 0.05
_LINE_RATIO = 2.5
# 邻域的取法：中心 ±2 个位置是“线本身”（1px 线会占两个相邻的差分位置），
# 再往外到 ±10 是用来比较的两侧邻域。
_NEAR = 2
_FAR = 10


# ---------------------------------------------------------------------------
# 公共数据结构
# ---------------------------------------------------------------------------


# keeps_layout：分隔线“还在原位”的容差（96 DPI 像素 / 相对位置）
_SEPARATOR_MATCH_PX = 8
_SEPARATOR_MATCH_RATIO = 0.015
# 一个 x 至少在多少比例的行里有前景才算“有内容的列”
_MIN_COL_COVERAGE = 0.02
# keeps_layout：每个窗格至少保留的宽度（96 DPI）。依据调研报告：正文栏舒适宽度 560–780 px，
# 取下限 560（实测 480 时微信聊天区、Antigravity 编辑区都偏窄）；
# 起始就比这窄的窗格（侧栏）只要求不比起始更窄。
MIN_PANE_PX = 560


@dataclass(frozen=True)
class LayoutSignature:
    """一张截图的布局签名。所有 x 坐标都是相对分析区域左边缘的像素（原始分辨率）。"""

    width: int  # 分析区域宽度（像素）
    separators: tuple[int, ...]  # 窗格边界的 x，升序
    columns: int  # 内容列块数；空白图为 0
    content_left: int  # 第一个内容像素的 x（没有内容时为 0）
    content_right: int  # 最后一个内容像素的 x + 1（没有内容时为 0）

    @property
    def content_width(self) -> int:
        """内容整体占据的宽度（从最左内容到最右内容）。"""
        return max(0, self.content_right - self.content_left)

    @property
    def panes(self) -> int:
        """窗格数 = 分隔线数 + 1。"""
        return len(self.separators) + 1


def _blank(width: int) -> LayoutSignature:
    """空白 / 无法分析时的签名：没有分隔线、没有内容。"""
    return LayoutSignature(
        width=max(0, width), separators=(), columns=0, content_left=0, content_right=0
    )


# ---------------------------------------------------------------------------
# 内部工具
# ---------------------------------------------------------------------------


def _to_gray(image: np.ndarray[Any, Any]) -> np.ndarray[Any, Any] | None:
    """把截图转成 2 维 uint8 灰度图；形状不认识时返回 ``None``（调用方给空白签名）。

    兼容灰度 ``(h, w)``、单通道 ``(h, w, 1)``、BGR、BGRA；其它通道数只取第一个通道。
    非 uint8 的输入先裁剪到 0–255，保证“永不抛异常”。
    """
    arr = np.asarray(image)
    if arr.ndim not in (2, 3) or arr.size == 0:
        return None
    if arr.dtype != np.uint8:
        as_float = np.nan_to_num(arr.astype(np.float64), nan=0.0, posinf=0.0, neginf=0.0)
        arr = np.clip(np.rint(as_float), 0, 255).astype(np.uint8)
    if arr.ndim == 2:
        return np.ascontiguousarray(arr)
    channels = arr.shape[2]
    if channels == 3:
        return np.asarray(cv2.cvtColor(np.ascontiguousarray(arr), cv2.COLOR_BGR2GRAY))
    if channels == 4:
        return np.asarray(cv2.cvtColor(np.ascontiguousarray(arr), cv2.COLOR_BGRA2GRAY))
    return np.ascontiguousarray(arr[:, :, 0])


def _resolve_region(
    shape: tuple[int, ...], region: tuple[int, int, int, int] | None, scale: float
) -> tuple[int, int, int, int]:
    """把 ``region`` 规范成图像内部的 ``(x, y, w, h)``，越界部分裁掉，宽高可能为 0。

    ``region`` 为 ``None`` 时去掉顶部标题栏；图像太矮（不比标题栏高）时退回整张图，
    否则就什么也分析不了了。
    """
    img_h, img_w = int(shape[0]), int(shape[1])
    if region is None:
        band = int(round(_TITLE_BAND_PX * scale))
        if img_h > band:
            return 0, band, img_w, img_h - band
        return 0, 0, img_w, img_h
    rx, ry, rw, rh = (int(v) for v in region)
    x0 = min(max(rx, 0), img_w)
    y0 = min(max(ry, 0), img_h)
    x1 = min(max(rx + max(rw, 0), x0), img_w)
    y1 = min(max(ry + max(rh, 0), y0), img_h)
    return x0, y0, x1 - x0, y1 - y0


def _side_means(values: np.ndarray[Any, Any], near: int, far: int) -> np.ndarray[Any, Any]:
    """对每个位置 i，返回左邻域 ``[i-far, i-near)`` 与右邻域 ``(i+near, i+far]`` 均值中较大的那个。

    用前缀和一次算完所有位置（O(n)）。邻域落到数组外的部分直接截掉；整个邻域都在外面时
    均值按 0 处理——区域边缘本来就是“外面什么都没有”。
    """
    n = values.shape[0]
    prefix = np.concatenate(([0.0], np.cumsum(values, dtype=np.float64)))
    idx = np.arange(n)

    def window_mean(
        start: np.ndarray[Any, Any], stop: np.ndarray[Any, Any]
    ) -> np.ndarray[Any, Any]:
        start = np.clip(start, 0, n)
        stop = np.clip(stop, 0, n)
        count = np.maximum(stop - start, 0)
        total = prefix[np.maximum(stop, start)] - prefix[start]
        return np.where(count > 0, total / np.maximum(count, 1), 0.0)

    left = window_mean(idx - far, idx - near)
    right = window_mean(idx + near + 1, idx + far + 1)
    return np.asarray(np.maximum(left, right))


def _runs(mask: np.ndarray[Any, Any]) -> list[tuple[int, int]]:
    """一维布尔数组里所有连续 True 段，返回 ``[(start, stop), ...]``（stop 不含）。"""
    padded = np.concatenate(([0], mask.astype(np.int8), [0]))
    change = np.flatnonzero(np.diff(padded))
    return [(int(a), int(b)) for a, b in zip(change[0::2], change[1::2], strict=True)]


def _find_separators(diff: np.ndarray[Any, Any], width: int, scale: float) -> tuple[int, ...]:
    """在水平差分图里找贯穿大部分高度的竖直边缘，返回它们的 x（像素坐标）。

    差分图第 i 列是像素 i 与 i+1 之间的灰度差，所以边缘 i 对应的“边界 x”记为 i+1：
    背景台阶就是新颜色的第一个像素；1px 线会在 i=L-1 和 i=L 各有一个边缘，合并后取覆盖率
    最高的那个，结果落在线本身的 x=L 上（误差不超过 1px，对比较挡位无影响）。
    """
    rows = diff.shape[0]
    coverage = np.count_nonzero(diff >= _SEP_DIFF, axis=0) / float(rows)
    prominence = coverage - _side_means(coverage, _NEAR, _FAR)
    candidate = (coverage >= _SEP_MIN_COVERAGE) & (prominence >= _SEP_MIN_PROMINENCE)
    margin = max(1, int(round(_SEP_EDGE_MARGIN_PX * scale)))
    xs = np.arange(coverage.shape[0]) + 1  # 边缘 i → 边界 x = i+1
    candidate &= (xs >= margin) & (xs <= width - margin)
    hits = np.flatnonzero(candidate)
    if hits.size == 0:
        return ()

    merge = max(1, int(round(_SEP_MERGE_PX * scale)))
    result: list[int] = []
    group = [int(hits[0])]
    for i in hits[1:]:
        if int(i) - group[-1] <= merge:
            group.append(int(i))
            continue
        result.append(_best_in_group(group, coverage))
        group = [int(i)]
    result.append(_best_in_group(group, coverage))
    return tuple(result)


def _best_in_group(group: list[int], coverage: np.ndarray[Any, Any]) -> int:
    """一组相邻候选里覆盖率最高的那个（并列取最左），换算成边界 x。"""
    best = max(group, key=lambda i: (float(coverage[i]), -i))
    return best + 1


def _content_runs(diff: np.ndarray[Any, Any], scale: float) -> list[tuple[int, int]]:
    """数内容列块：返回每块的像素范围 ``[(left, right), ...]``（right 不含），从左到右。

    步骤：

    1. 前景：灰度差 ≥ ``_FG_DIFF`` 的位置；统计每个 x 在多少行里出现前景。
    2. 剔除细竖线：两侧都很“空”、自己却很“满”的 x 是分隔线 / 滚动条边，不是内容。
       否则一条竖在沟槽中间的线会把沟槽劈成两半，两半都小于阈值，被填平后两列合成一列。
    3. 填平 < ``_GAP_PX`` 的空隙（字间、词间），保留 ≥ ``_GAP_PX`` 的沟槽。
    4. 去掉宽度 < ``_MIN_RUN_PX`` 的碎块。

    坐标换算：差分位置 i 表示像素 i 与 i+1 之间。内容从像素 x0 开始时，进入边缘在 i=x0-1；
    在像素 x1 结束时，离开边缘在 i=x1。所以差分段 ``[a, b]`` 对应像素 ``[a+1, b+1)``，
    左右边界都正好落在内容像素上。
    """
    rows = diff.shape[0]
    fg_coverage = np.count_nonzero(diff >= _FG_DIFF, axis=0) / float(rows)
    line_like = (fg_coverage >= _LINE_MIN_COVERAGE) & (
        fg_coverage >= _LINE_RATIO * _side_means(fg_coverage, _NEAR, _FAR)
    )
    # 至少在 2% 的行里出现才算“这一列有内容”：一整行横贯全宽的状态栏 / 工具栏只占
    # 很少几行，不该把所有列之间的沟槽都填上（审核发现：一行状态栏就让列数恒为 1）
    has_content = (fg_coverage >= _MIN_COL_COVERAGE) & ~line_like

    gap = max(1, int(round(_GAP_PX * scale)))
    min_run = max(1, int(round(_MIN_RUN_PX * scale)))

    # 填平内部的小空隙。一段空白有 k 个差分位置，对应像素空隙 k+1（见上面的坐标换算）。
    filled = has_content.copy()
    runs = _runs(has_content)
    for (_, prev_stop), (next_start, _) in zip(runs, runs[1:], strict=False):
        if (next_start - prev_stop) + 1 < gap:
            filled[prev_stop:next_start] = True

    blocks: list[tuple[int, int]] = []
    for start, stop in _runs(filled):
        left, right = start + 1, stop  # 差分段 [start, stop-1] → 像素 [start+1, stop)
        if right - left >= min_run:
            blocks.append((left, right))
    return blocks


# ---------------------------------------------------------------------------
# 公共接口
# ---------------------------------------------------------------------------


def analyze_layout(
    image: np.ndarray[Any, Any],
    *,
    dpi: int = 96,
    region: tuple[int, int, int, int] | None = None,
) -> LayoutSignature:
    """计算截图的布局签名。

    Args:
        image: 窗口可见边框内的截图，BGR uint8 ``(h, w, 3)``；灰度、BGRA 也接受。
        dpi: 窗口所在显示器的 DPI，所有像素阈值按 ``dpi / 96`` 缩放。
        region: ``(x, y, w, h)``，只分析图像里的这一块；``None`` 表示整张图去掉顶部
            ``round(40 * dpi / 96)`` 像素的标题栏。越界部分自动裁掉。

    Returns:
        ``LayoutSignature``；空图、过小的图、形状奇怪的输入都返回 ``columns == 0`` 的签名，
        从不抛异常——探测器在循环里调用它，一张坏截图不应该打断整个探测。
    """
    scale = (dpi if dpi > 0 else 96) / 96.0
    try:
        arr = np.asarray(image)
        if arr.ndim not in (2, 3) or arr.size == 0:
            return _blank(0)
        x, y, w, h = _resolve_region(arr.shape, region, scale)
        if w <= 0 or h <= 0:
            return _blank(w)
        # 先裁剪再转灰度：只处理需要的像素，省时间
        gray = _to_gray(arr[y : y + h, x : x + w])
        if gray is None or w < 2:
            return _blank(w)

        # 竖直方向求平均并抽行，x 方向保持原分辨率（理由见模块说明）
        target_rows = min(h, _TARGET_ROWS)
        if target_rows < h:
            gray = cv2.resize(gray, (w, target_rows), interpolation=cv2.INTER_AREA)
        # 水平差分 |g[x+1] - g[x]|；cv2.absdiff 直接在 uint8 上算，不会溢出
        diff = np.asarray(cv2.absdiff(gray[:, 1:], gray[:, :-1]))

        separators = _find_separators(diff, w, scale)
        blocks = _content_runs(diff, scale)
        if not blocks:
            return LayoutSignature(
                width=w, separators=separators, columns=0, content_left=0, content_right=0
            )
        return LayoutSignature(
            width=w,
            separators=separators,
            columns=len(blocks),
            content_left=blocks[0][0],
            content_right=blocks[-1][1],
        )
    except (cv2.error, ValueError, TypeError, OverflowError):
        # 兜底：任何意外输入（例如 object 数组）都退化成空白签名
        return _blank(0)


def same_layout(a: LayoutSignature, b: LayoutSignature) -> bool:
    """两张截图是否处于同一个布局“挡位”：分隔线数相同且内容列数相同。

    为什么只比数量、不比位置和宽度：在同一个挡位里，改变窗口宽度只会让“弹性窗格”
    （聊天区、编辑器）变宽变窄，或让居中内容两侧的留白变多变少——分隔线的位置会移动，
    内容宽度会变，但窗格个数、卡片列数不变。跨过断点时才会有窗格出现 / 消失、
    网格少一列，这正好体现在数量上。比位置反而会把每一步宽度变化都误判成断点。
    """
    return len(a.separators) == len(b.separators) and a.columns == b.columns


def keeps_layout(
    ref: LayoutSignature,
    cur: LayoutSignature,
    *,
    dpi: int = 96,
    min_pane_px: int = MIN_PANE_PX,
    column_tolerance: int = 0,
) -> bool:
    """``cur`` 是否保住了 ``ref`` 的布局：列数相同、窗格没少，而且每个窗格都没被挤扁。

    “挤扁”是 2026-12-05 第三轮实测发现的：Claude 桌面版缩到 728 px 时三栏都还在，
    但中间的对话栏只剩 117 px，根本没法用。所以除了数窗格，还要求每个窗格的宽度
    不低于 ``min(它在起始布局里的宽度, min_pane_px)``。

    ``column_tolerance`` 是允许内容列数**减少**的数量（增加不算掉档）。默认 0 要求列数
    完全相同。多窗格应用里“列数”随正文内容抖动（实测微信聊天记录 5/6 列、Antigravity
    代码 7/8 列来回跳），有分隔线时传 1：少一列算抖动，少两列以上仍算布局变了
    （比如没有分隔线、只靠背景色分开的窗格消失，或网格从 4 列变 2 列）。

    为什么不直接用 ``same_layout`` 比数量（2026-12-05 在 Claude 桌面版上实测）：宽度在
    1100–1160 px 之间来回试时，分隔线数在 3 和 4 之间跳——某一宽度下正文里恰好有一条
    够长的竖边（代码块、输入框边框）被当成了分隔线。多出来的线不代表布局变了；
    真正的断点是**原来的窗格消失**（分隔线没了）或网格少了一列。

    “还在”的判定：改窗口宽度时窗格分隔线有三种移动方式，满足任一即可——
    - 贴左：左侧栏宽度固定，分隔线的 x 不变；
    - 贴右：右侧面板宽度固定，分隔线到右边缘的距离不变；
    - 按比例：两栏按比例分配（如 50/50），分隔线的相对位置不变。
    """
    if column_tolerance <= 0:
        if ref.columns != cur.columns:
            return False
    elif ref.columns - cur.columns > column_tolerance:
        return False
    tol = max(2, round(_SEPARATOR_MATCH_PX * max(dpi, 1) / 96))
    if len(cur.separators) == len(ref.separators):
        # 数量相同：同一档里弹性窗格的边界会不规则地移动（实测 Claude 在 1600–1660 px
        # 之间分隔线位置会跳），按顺序一一对应，不比位置
        matched = list(cur.separators)
    elif len(cur.separators) < len(ref.separators) or ref.width <= 0 or cur.width <= 0:
        return False
    else:
        # 分隔线变多了：原来的每条线都要还在原位（多出来的是正文里的长竖边）
        found = [_find_separator(x0, ref.width, cur, tol) for x0 in ref.separators]
        if any(x is None for x in found):
            return False
        matched = [x for x in found if x is not None]
    floor = round(min_pane_px * max(dpi, 1) / 96)
    for w0, w1 in zip(
        _pane_widths(ref.separators, ref.width), _pane_widths(matched, cur.width), strict=True
    ):
        if w1 < min(w0, floor) - tol:
            return False
    return True


def _find_separator(x0: int, width0: int, cur: LayoutSignature, tol: int) -> int | None:
    """在 ``cur`` 里找和起始分隔线 ``x0`` 对应的那条：贴左、贴右或按比例不变。"""
    right0 = width0 - x0
    ratio0 = x0 / width0
    for x in cur.separators:
        if (
            abs(x - x0) <= tol
            or abs((cur.width - x) - right0) <= tol
            or abs(x / cur.width - ratio0) <= _SEPARATOR_MATCH_RATIO
        ):
            return x
    return None


def _pane_widths(separators: Sequence[int], width: int) -> list[int]:
    """分隔线把宽度切成的各个窗格的宽度（从左到右）。"""
    edges = [0, *sorted(separators), width]
    return [b - a for a, b in zip(edges, edges[1:], strict=False)]


def describe(sig: LayoutSignature) -> dict[str, float]:
    """把签名压成扁平的数字字典，方便写日志 / 调试输出。"""
    return {
        "panes": float(sig.panes),
        "columns": float(sig.columns),
        "content_width": float(sig.content_width),
        "width": float(sig.width),
        **{f"sep{i}": float(x) for i, x in enumerate(sig.separators, start=1)},
    }
