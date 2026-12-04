"""窗口候选尺寸的纯函数评分。

综合 UI Automation 结构信号与截图视觉信号，计算“内容刚好装下且面积尽量小”的得分。

设计要点（为什么这样写）：

- 本模块只做数学运算，不调用任何 Windows 接口、不读写文件，因此可以在 Linux/macOS
  上用合成图片做完整的单元测试；真实窗口的信号由 ``wm.uia`` / ``wm.capture`` 采集后
  再交给这里。
- 先做“一票否决”（内容被裁掉就直接 ``-inf``），再对剩下的候选按加减分排序。
  否决规则比加权打分更可靠：横向滚动条这种强信号一旦出现，面积再小也不能要。
- 所有阈值与权重集中在 ``ScoreWeights`` 里，便于以后从配置文件读取、按应用调参。
"""

from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass, fields
from typing import TYPE_CHECKING, Any, ClassVar, get_type_hints

import cv2
import numpy as np

if TYPE_CHECKING:
    from wm.types import Rect
    from wm.uia import UiaSignals

# ---------------------------------------------------------------------------
# 常量
# ---------------------------------------------------------------------------

# 被识别为“终端”的进程名（统一转小写后比较）。Claude Code 与 Codex 都运行在 Windows Terminal 里。
_TERMINAL_PROCESSES = frozenset({"windowsterminal.exe"})
# 被识别为“终端”的窗口类名：Windows Terminal 的宿主窗口类、传统控制台（conhost）窗口类。
_TERMINAL_CLASSES = frozenset({"CASCADIA_HOSTING_WINDOW_CLASS", "ConsoleWindowClass"})

# Canny 边缘检测的低 / 高阈值（梯度幅值）。
# 取得比 OpenCV 教程常见的 50/150 更低：浅灰文字（例如 #E6E6E6 背景上的 #CCCCCC 分割线）
# 灰度差只有十几到二十几级，用 3×3 Sobel 算出的梯度约为灰度差的 4 倍，
# 阈值太高会把这些“淡内容”当成留白。截图是无损的，几乎没有噪点，所以低阈值不会误报。
_CANNY_LOW = 20
_CANNY_HIGH = 50

# 标准 SSIM 中的稳定常数（Wang et al. 2004）：C1=(K1·L)^2，C2=(K2·L)^2，L=255。
_SSIM_C1 = (0.01 * 255) ** 2
_SSIM_C2 = (0.03 * 255) ** 2


# ---------------------------------------------------------------------------
# 权重与输入
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class ScoreWeights:
    """评分用的全部阈值与权重（不可变，可从配置读取）。

    总分公式（未被否决时）::

        total = w_content * content_frac
              - w_whitespace * whitespace
              - w_area * area_frac
              - w_truncated * min(truncated, truncated_cap)

    Attributes:
        h_view_min_pct: 横向可视比例下限（%）。UIA 报告的 ``h_view_pct`` 低于它就说明
            横向内容被裁掉了一部分，直接否决。取 99 而不是 100，是为了容忍个别应用
            因舍入报告 99.x% 的情况。
        ssim_veto: 布局突变判定的 SSIM 上限（配合元素数变化使用）。与上一候选相比
            结构相似度低于它，且元素数变化超过 ``element_change_veto``，视为“网页切成了
            手机布局 / 侧栏收起”之类的突变而否决。
        element_change_veto: 布局突变判定的元素数相对变化下限（0.30 表示 30%）。
        ssim_only_veto: 拿不到元素数（任一侧 UIA 缺失或元素数为 0）时，仅凭 SSIM 判定
            突变的上限。故意设得比 ``ssim_veto`` 低很多：很多正常页面在变窄时文字会重排
            （换行位置全变），SSIM 会明显下降但内容并没有丢；只有在没有第二个信号佐证时，
            必须是“几乎完全不像了”才否决，避免把正常重排误判为突变。
        w_content: “一屏可见内容量”的奖励权重（每 1.0 = 一整个工作区高度的内容）。
            必须大于 ``w_area``：对于纵向溢出的长内容，窗口加高 Δh 时内容奖励增加
            ``w_content·Δh/H``，面积惩罚只增加 ``w_area·(w/W)·Δh/H``，而窗口宽 ``w``
            不超过工作区宽 ``W``，所以只要 ``w_content > w_area``，更高的窗口总是更优，
            一直加高到探测器的 90% 高度上限为止；反之窗口会被压到最矮，长网页一屏只看几行。
        w_whitespace: 留白比例的惩罚权重（每 1.0 = 整张截图都是留白）。
        w_area: 面积占工作区比例的惩罚权重（每 1.0 = 占满整个工作区）。
        w_truncated: 每个被省略号截断的文本控件的惩罚。
        truncated_cap: 截断数计入惩罚的上限（个）。超长列表里可能有成百上千个截断项，
            不封顶的话这一项会压倒其它所有信号。
        terminal_min_cols: 终端窗口“装下”的最少列数。Claude Code / Codex 的界面在
            120 列以下会折行难看。
        terminal_char_width_96dpi: 100% 缩放（96 DPI）下终端单个字符宽度（像素）。
            Windows Terminal 默认字体 Cascadia Mono 12pt = 16px，字形步进宽度约
            1200/2048 em ≈ 9.38px，这里取 9.4；故意略偏大，宁可要求窗口宽一点，也不要
            估多了列数导致实际不足 120 列。会按 ``dpi / 96`` 放大。
        terminal_padding_px: 96 DPI 下终端窗口里不显示字符的水平宽度（左右内边距约
            8px×2 + 滚动条约 17px + 边框，取整为 40px）。会按 ``dpi / 96`` 放大。
        fallback_work_area_width: 未提供工作区时用作参考的宽度（像素），默认开发者显示器 2560。
        fallback_work_area_height: 未提供工作区时用作参考的高度（像素），默认 1440。
        ssim_size: 计算 SSIM 前把两张图缩到的边长（像素）。64×64 足够捕捉“侧栏没了 / 变成
            单栏”这种大结构变化，又能忽略文字细节，而且计算只要不到 1 ms。
    """

    h_view_min_pct: float = 99.0
    ssim_veto: float = 0.6
    element_change_veto: float = 0.30
    ssim_only_veto: float = 0.35
    w_content: float = 1.5
    w_whitespace: float = 0.6
    w_area: float = 1.0
    w_truncated: float = 0.05
    truncated_cap: int = 10
    terminal_min_cols: int = 120
    terminal_char_width_96dpi: float = 9.4
    terminal_padding_px: float = 40.0
    fallback_work_area_width: int = 2560
    fallback_work_area_height: int = 1440
    ssim_size: int = 64

    # 必须为正数的字段：为 0 或负数会导致除零或无意义的缩放。
    _POSITIVE_FIELDS: ClassVar[frozenset[str]] = frozenset(
        {
            "terminal_char_width_96dpi",
            "fallback_work_area_width",
            "fallback_work_area_height",
            "ssim_size",
        }
    )

    def __post_init__(self) -> None:
        """校验数值范围，尽早暴露配置错误，而不是在打分时才出现除零。"""
        for name in self._POSITIVE_FIELDS:
            if getattr(self, name) <= 0:
                raise ValueError(f"ScoreWeights.{name} 必须为正数，实际为 {getattr(self, name)!r}")
        if self.truncated_cap < 0:
            raise ValueError(f"ScoreWeights.truncated_cap 不能为负，实际为 {self.truncated_cap!r}")
        if self.terminal_padding_px < 0:
            raise ValueError(
                f"ScoreWeights.terminal_padding_px 不能为负，实际为 {self.terminal_padding_px!r}"
            )

    @classmethod
    def from_mapping(cls, d: Mapping[str, object]) -> ScoreWeights:
        """从字典（例如解析后的配置文件）构造权重。

        - 未知的键会被忽略：配置文件里可能有其它模块的设置，或者旧版本留下的字段，
          不应该因此让程序启动失败。
        - 已知的键会做类型校验：``float`` 字段接受 int/float，``int`` 字段只接受 int；
          ``bool`` 虽然在 Python 里是 int 的子类，但 ``True`` 当权重几乎一定是写错了，所以拒绝。

        Args:
            d: 键为字段名、值为数字的映射。

        Returns:
            新的 ``ScoreWeights`` 实例，未出现的字段使用默认值。

        Raises:
            TypeError: 某个已知字段的值类型不对。
            ValueError: 数值超出允许范围（见 ``__post_init__``）。
        """
        hints = get_type_hints(cls)
        kwargs: dict[str, Any] = {}
        for f in fields(cls):
            if f.name not in d:
                continue
            value = d[f.name]
            expected = hints[f.name]
            if isinstance(value, bool):
                raise TypeError(f"ScoreWeights.{f.name} 不能是布尔值：{value!r}")
            if expected is float:
                if not isinstance(value, int | float):
                    raise TypeError(f"ScoreWeights.{f.name} 需要数字，实际为 {value!r}")
                if not math.isfinite(value):
                    raise ValueError(f"ScoreWeights.{f.name} 必须是有限数，实际为 {value!r}")
                kwargs[f.name] = float(value)
            else:  # int 字段
                if not isinstance(value, int):
                    raise TypeError(f"ScoreWeights.{f.name} 需要整数，实际为 {value!r}")
                kwargs[f.name] = value
        return cls(**kwargs)


@dataclass
class ScoreInput:
    """单次候选尺寸评分所需的全部输入信号。

    Attributes:
        rect: 当前被测候选窗口的可见边框矩形，单位：物理像素。
        uia: 当前候选尺寸下采集到的 UIA 结构信号；采集失败或不可用时为 ``None``。
        image: 当前候选尺寸下的窗口 BGR 截图数组（形状 ``(height, width, 3)``，物理像素）；
            截图不可用时为 ``None``。
        prev_image: 上一个候选尺寸的窗口 BGR 截图数组，用于检测网页响应式切换或侧栏收起等
            布局突变；首个候选或未提供时为 ``None``。
        work_area: 窗口所在显示器的工作区，用来把面积和内容高度归一化；``None`` 时按
            ``ScoreWeights.fallback_work_area_*``（默认 2560×1440）计算。
        prev_uia: 上一个候选尺寸的 UIA 信号，用于计算元素数变化；没有时为 ``None``。
        process_name: 进程名（如 ``"WindowsTerminal.exe"``），用于识别终端窗口。
        class_name: 窗口类名，用于识别终端窗口。
        dpi: 窗口所在显示器的 DPI（96 = 100% 缩放），用于估算终端字符宽度。
        char_width_px: 已知的终端字符宽度（物理像素，例如从截图测得或来自配置）；
            ``None`` 时按 ``ScoreWeights.terminal_char_width_96dpi × dpi/96`` 估算。
    """

    rect: Rect
    uia: UiaSignals | None
    image: np.ndarray[Any, Any] | None
    prev_image: np.ndarray[Any, Any] | None
    work_area: Rect | None = None
    prev_uia: UiaSignals | None = None
    process_name: str = ""
    class_name: str = ""
    dpi: int = 96
    char_width_px: float | None = None


# ---------------------------------------------------------------------------
# 图像工具（公共纯函数）
# ---------------------------------------------------------------------------


def _to_gray_u8(image: np.ndarray[Any, Any]) -> np.ndarray[Any, Any]:
    """把任意常见格式的图像转成 2 维 uint8 灰度图。

    支持灰度 ``(h, w)``、单通道 ``(h, w, 1)``、BGR ``(h, w, 3)``、BGRA ``(h, w, 4)``。
    非 uint8 的数据会先裁剪到 0–255 再转换（截图模块给的就是 uint8，这里只是兜底）。
    """
    arr = np.asarray(image)
    if arr.size == 0 and arr.ndim in (2, 3):
        # 空图像：OpenCV 的 cvtColor 不接受空输入，直接给一张同尺寸的空灰度图
        return np.zeros(arr.shape[:2], dtype=np.uint8)
    if arr.dtype != np.uint8:
        arr = np.clip(arr, 0, 255).astype(np.uint8)
    if arr.ndim == 2:
        return np.ascontiguousarray(arr)
    if arr.ndim == 3:
        channels = arr.shape[2]
        if channels == 1:
            return np.ascontiguousarray(arr[:, :, 0])
        if channels == 3:
            return np.asarray(cv2.cvtColor(arr, cv2.COLOR_BGR2GRAY))
        if channels == 4:
            return np.asarray(cv2.cvtColor(arr, cv2.COLOR_BGRA2GRAY))
    raise ValueError(f"不支持的图像形状：{arr.shape}")


def _blank_margins(image: np.ndarray[Any, Any]) -> tuple[int, int, int, int, int, int]:
    """统计图像四周“没有任何边缘”的连续行 / 列数。

    做法：灰度 → Canny 边缘 → 找出至少含一个边缘像素的行和列，第一行 / 最后一行、
    第一列 / 最后一列之外的部分就是外围空白。用边缘而不是“颜色是否等于背景色”，
    是因为深色主题、渐变背景下背景色并不固定，而“有没有笔画轮廓”与主题无关。

    Canny 不会在图像边界本身产生边缘，所以“紧贴窗口左边的深色侧栏”只会在它的右侧
    轮廓处有边缘，侧栏本身会被误当成留白。为此先在四周补 1 像素的“背景色”再检测：
    背景色取图像最外一圈像素中出现最多的灰度值（大多数情况下就是页面底色），这样与底色
    不同的内容贴边时，在补边处也会产生边缘。

    Returns:
        ``(top, bottom, left, right, height, width)``：上 / 下 / 左 / 右空白的行数或列数，
        以及图像高宽。整张图没有边缘时 ``top = bottom = height``、``left = right = width``。
    """
    gray = _to_gray_u8(image)
    height, width = gray.shape
    if height == 0 or width == 0:
        return 0, 0, 0, 0, height, width
    ring = np.concatenate((gray[0, :], gray[-1, :], gray[:, 0], gray[:, -1]))
    background = int(np.bincount(ring, minlength=256).argmax())
    padded = cv2.copyMakeBorder(gray, 1, 1, 1, 1, cv2.BORDER_CONSTANT, value=background)
    edges = cv2.Canny(padded, _CANNY_LOW, _CANNY_HIGH)
    rows = np.flatnonzero(edges.any(axis=1))
    cols = np.flatnonzero(edges.any(axis=0))
    if rows.size == 0:
        return height, height, width, width, height, width
    # 补边后的坐标减 1 才是原图坐标；落在补边上的边缘归到最近的原图行 / 列
    first_row = min(max(int(rows[0]) - 1, 0), height - 1)
    last_row = min(max(int(rows[-1]) - 1, 0), height - 1)
    first_col = min(max(int(cols[0]) - 1, 0), width - 1)
    last_col = min(max(int(cols[-1]) - 1, 0), width - 1)
    top = first_row
    bottom = height - 1 - last_row
    left = first_col
    right = width - 1 - last_col
    return top, bottom, left, right, height, width


def whitespace_ratio(image: np.ndarray[Any, Any]) -> float:
    """计算截图外围留白占整张图的比例。

    先求出“所有边缘像素的外接矩形”（内容包围盒），留白比例 = 1 − 包围盒面积 / 总面积。
    这样上下空白行和左右空白列重叠的四个角只算一次，不会重复扣。

    窗口越宽、越高而内容不变，外围空白就越多，所以它用来惩罚“窗口比内容大”。

    Args:
        image: BGR / BGRA / 灰度图像数组。

    Returns:
        ``[0, 1]`` 区间的留白比例：纯色图（无任何内容）为 ``1.0``；内容贴满四边为 ``0.0``；
        空图像（高或宽为 0）按“没有内容”返回 ``1.0``。
    """
    top, bottom, left, right, height, width = _blank_margins(image)
    total = height * width
    if total == 0:
        return 1.0
    if top >= height:  # 没有任何边缘
        return 1.0
    content_area = (height - top - bottom) * (width - left - right)
    return float(min(1.0, max(0.0, 1.0 - content_area / total)))


def vertical_blank_fraction(image: np.ndarray[Any, Any]) -> float:
    """计算截图上下两端空白行占图像高度的比例（用于估算真正有内容的高度）。

    Args:
        image: BGR / BGRA / 灰度图像数组。

    Returns:
        ``[0, 1]`` 区间的比例；纯色图或空图像为 ``1.0``。
    """
    top, bottom, _left, _right, height, _width = _blank_margins(image)
    if height == 0 or top >= height:
        return 1.0
    return float((top + bottom) / height)


def _prepare_for_ssim(image: np.ndarray[Any, Any], size: int) -> np.ndarray[Any, Any]:
    """灰度化 → 轻微模糊 → 缩放到 ``size × size`` → float64。

    先模糊再缩小，是为了让文字这类高频细节被抹平，SSIM 只反映大块结构（侧栏、栏数、
    卡片网格）是否变化；否则窗口每变窄一点、文字换行位置一变，相似度就会大幅波动。
    """
    gray = _to_gray_u8(image)
    if gray.size == 0:
        return np.zeros((size, size), dtype=np.float64)
    if min(gray.shape) >= 3:
        gray = cv2.GaussianBlur(gray, (3, 3), 0)
    small = cv2.resize(gray, (size, size), interpolation=cv2.INTER_AREA)
    return np.asarray(small, dtype=np.float64)


def structural_similarity(
    a: np.ndarray[Any, Any], b: np.ndarray[Any, Any], size: int = 64
) -> float:
    """计算两张图（尺寸可以不同）的结构相似度 SSIM。

    两张图先各自缩到同样的 ``size × size`` 灰度图，再用 7×7 高斯窗口（σ=1.5）计算
    局部 SSIM，最后取平均。没有依赖 scikit-image，用 OpenCV 的高斯滤波求局部均值 /
    方差 / 协方差即可。

    Args:
        a: 第一张图（BGR / BGRA / 灰度）。
        b: 第二张图（BGR / BGRA / 灰度），尺寸可与 ``a`` 不同。
        size: 缩放后的边长（像素），必须 ≥ 1。

    Returns:
        ``[-1, 1]`` 区间的平均 SSIM：完全相同为 ``1.0``，越不相似越小。
    """
    if size < 1:
        raise ValueError(f"size 必须 ≥ 1，实际为 {size}")
    x = _prepare_for_ssim(a, size)
    y = _prepare_for_ssim(b, size)

    def blur(m: np.ndarray[Any, Any]) -> np.ndarray[Any, Any]:
        # 局部加权平均：等价于 SSIM 论文里的高斯窗口
        return np.asarray(cv2.GaussianBlur(m, (7, 7), 1.5, borderType=cv2.BORDER_REFLECT))

    mu_x = blur(x)
    mu_y = blur(y)
    var_x = blur(x * x) - mu_x * mu_x
    var_y = blur(y * y) - mu_y * mu_y
    cov_xy = blur(x * y) - mu_x * mu_y
    numerator = (2 * mu_x * mu_y + _SSIM_C1) * (2 * cov_xy + _SSIM_C2)
    denominator = (mu_x**2 + mu_y**2 + _SSIM_C1) * (var_x + var_y + _SSIM_C2)
    ssim_map = numerator / denominator
    return float(np.clip(ssim_map.mean(), -1.0, 1.0))


# ---------------------------------------------------------------------------
# 终端相关
# ---------------------------------------------------------------------------


def is_terminal(process_name: str, class_name: str) -> bool:
    """根据进程名或窗口类名判断是否为终端窗口。

    进程名比较不区分大小写（不同 API 返回的大小写可能不一致）；类名是 Win32 注册时
    确定的固定字符串，按原样比较。
    """
    return process_name.lower() in _TERMINAL_PROCESSES or class_name in _TERMINAL_CLASSES


def estimate_terminal_columns(
    width_px: float,
    dpi: int,
    char_width_px: float | None = None,
    weights: ScoreWeights | None = None,
) -> float:
    """估算终端窗口在给定宽度下每行能显示的字符列数。

    列数 = (窗口宽度 − 内边距与滚动条) ÷ 字符宽度。字符宽度与内边距都按 ``dpi / 96``
    缩放：150% 缩放时同样的 12pt 字体占 1.5 倍物理像素。

    Args:
        width_px: 窗口可见宽度，单位：物理像素。
        dpi: 显示器 DPI；≤ 0 时按 96 处理。
        char_width_px: 已知字符宽度（物理像素）；``None`` 或 ≤ 0 时用权重里的默认值估算。
        weights: 评分权重；``None`` 时用默认值。

    Returns:
        估算列数（可以是小数），不小于 0。
    """
    w = weights or ScoreWeights()
    scale = (dpi if dpi > 0 else 96) / 96.0
    char_width = (
        char_width_px
        if char_width_px is not None and char_width_px > 0
        else w.terminal_char_width_96dpi * scale
    )
    usable = max(0.0, width_px - w.terminal_padding_px * scale)
    return usable / char_width


# ---------------------------------------------------------------------------
# 打分
# ---------------------------------------------------------------------------


def _veto(breakdown: dict[str, float], key: str) -> tuple[float, dict[str, float]]:
    """记录否决原因并返回负无穷。"""
    breakdown[key] = 1.0
    breakdown["total"] = float("-inf")
    return float("-inf"), breakdown


def score(inp: ScoreInput, weights: ScoreWeights | None = None) -> tuple[float, dict[str, float]]:
    """根据结构信号与视觉信号对单个候选尺寸打分。

    **一票否决**（返回 ``-inf``，明细里对应 ``veto_*`` 键为 ``1.0``）：

    - ``veto_invalid_rect``：矩形宽或高 ≤ 0。
    - ``veto_h_scrollbar``：UIA 检测到横向滚动条（非终端）。
    - ``veto_h_view``：``h_view_pct < h_view_min_pct``（非终端）。
    - ``veto_layout_mutation``：与上一候选相比布局突变（非终端，需要两张截图）：
      有元素数时 SSIM < ``ssim_veto`` 且元素数相对变化 > ``element_change_veto``；
      没有元素数时 SSIM < ``ssim_only_veto``。
    - ``veto_terminal_columns``：终端估算列数 < ``terminal_min_cols``。

    终端窗口不做滚动条类否决（终端没有横向滚动，“装下”由列数规则代替），也不做 SSIM
    突变否决（终端变窄时文字重新折行是正常现象，不代表布局切换）。

    **加减分**（未被否决时）::

        total = w_content·content_frac − w_whitespace·whitespace
                − w_area·area_frac − w_truncated·min(truncated, truncated_cap)

    其中 ``content_frac`` = 估算的“有内容的高度” ÷ 工作区高度：

    - UIA 报告纵向溢出（``v_view_pct < 100``）时，视口里塞满了内容，内容高度 ≈ 窗口高度。
      不直接用 ``v_view_pct`` 当奖励：两万像素长的网页上，窗口加高几百像素 ``v_view_pct``
      几乎不变，面积惩罚就会把窗口一路压到最矮。
    - 否则（装得下或不知道），内容高度 ≈ 窗口高度 × (1 − 截图上下空白行比例)；
      窗口越高只会多出空白行，内容高度不变，于是面积惩罚让它不要无谓地变高。
    - 既非溢出又没有截图时无法估计，记 0 并置 ``content_frac_unknown = 1``。

    **明细键**（``breakdown``）：

    - 始终存在：``is_terminal``、``uia_missing``、``v_view_pct``（无数据为 −1）、
      ``area_frac``、``area_ref_fallback``（1 表示没给工作区、按默认 2560×1440 归一化）、
      ``truncated``（封顶前的原始个数）、``total``。
    - 视情况存在：``ssim``、``element_change``（算过才有）、``terminal_columns``（终端才有）、
      各 ``veto_*``（被否决时）。
    - 未被否决时还有：``v_overflow``、``vertical_blank``、``content_frac``、
      ``content_frac_unknown``、``whitespace``、``whitespace_missing``，以及各项带符号的
      贡献值 ``score_content``、``score_whitespace``、``score_area``、``score_truncated``
      （它们相加即 ``total``）。

    Args:
        inp: 包含候选矩形、UIA 信号、截图与上下文的 ``ScoreInput``。
        weights: 阈值与权重；``None`` 时使用 ``ScoreWeights()`` 默认值。

    Returns:
        二元组 ``(total_score, breakdown)``：综合得分（越大越优，被否决为 ``-inf``）
        和各分项明细。
    """
    w = weights or ScoreWeights()
    rect = inp.rect
    uia = inp.uia
    terminal = is_terminal(inp.process_name, inp.class_name)

    # 归一化参考区域：优先用真实工作区，否则退回开发者显示器尺寸
    if inp.work_area is not None and inp.work_area.width > 0 and inp.work_area.height > 0:
        ref_w, ref_h = inp.work_area.width, inp.work_area.height
        ref_fallback = 0.0
    else:
        ref_w, ref_h = w.fallback_work_area_width, w.fallback_work_area_height
        ref_fallback = 1.0

    v_view_pct = uia.v_view_pct if uia is not None else None
    truncated = uia.truncated_text_count if uia is not None else 0

    breakdown: dict[str, float] = {
        "is_terminal": 1.0 if terminal else 0.0,
        "uia_missing": 1.0 if uia is None else 0.0,
        "v_view_pct": float(v_view_pct) if v_view_pct is not None else -1.0,
        "area_frac": max(0, rect.width) * max(0, rect.height) / (ref_w * ref_h),
        "area_ref_fallback": ref_fallback,
        "truncated": float(truncated),
    }

    # ---- 一票否决 ----
    if rect.width <= 0 or rect.height <= 0:
        return _veto(breakdown, "veto_invalid_rect")

    if terminal:
        cols = estimate_terminal_columns(rect.width, inp.dpi, inp.char_width_px, w)
        breakdown["terminal_columns"] = cols
        if cols < w.terminal_min_cols:
            return _veto(breakdown, "veto_terminal_columns")
    else:
        if uia is not None and uia.has_h_scrollbar:
            return _veto(breakdown, "veto_h_scrollbar")
        if uia is not None and uia.h_view_pct is not None and uia.h_view_pct < w.h_view_min_pct:
            return _veto(breakdown, "veto_h_view")
        if inp.image is not None and inp.prev_image is not None:
            ssim = structural_similarity(inp.image, inp.prev_image, w.ssim_size)
            breakdown["ssim"] = ssim
            element_change: float | None = None
            if uia is not None and inp.prev_uia is not None and inp.prev_uia.element_count > 0:
                prev_count = inp.prev_uia.element_count
                element_change = abs(uia.element_count - prev_count) / prev_count
                breakdown["element_change"] = element_change
            if element_change is not None:
                mutated = ssim < w.ssim_veto and element_change > w.element_change_veto
            else:
                mutated = ssim < w.ssim_only_veto
            if mutated:
                return _veto(breakdown, "veto_layout_mutation")

    # ---- 加减分 ----
    if inp.image is not None:
        whitespace = whitespace_ratio(inp.image)
        vertical_blank = vertical_blank_fraction(inp.image)
        breakdown["whitespace_missing"] = 0.0
    else:
        whitespace = 0.0
        vertical_blank = 0.0
        breakdown["whitespace_missing"] = 1.0

    overflow = v_view_pct is not None and v_view_pct < 100.0
    if overflow:
        # 纵向溢出：视口被内容填满（滚动条还能往下滚），可见内容高度就是窗口高度
        content_height = float(rect.height)
        content_unknown = 0.0
    elif inp.image is not None:
        # 装得下或不知道：只算真正有笔画的那一段高度
        content_height = rect.height * (1.0 - vertical_blank)
        content_unknown = 0.0
    else:
        content_height = 0.0
        content_unknown = 1.0
    content_frac = content_height / ref_h

    breakdown["v_overflow"] = 1.0 if overflow else 0.0
    breakdown["vertical_blank"] = vertical_blank
    breakdown["content_frac"] = content_frac
    breakdown["content_frac_unknown"] = content_unknown
    breakdown["whitespace"] = whitespace

    score_content = w.w_content * content_frac
    score_whitespace = -w.w_whitespace * whitespace
    score_area = -w.w_area * breakdown["area_frac"]
    score_truncated = -w.w_truncated * min(truncated, w.truncated_cap)
    total = score_content + score_whitespace + score_area + score_truncated

    breakdown["score_content"] = score_content
    breakdown["score_whitespace"] = score_whitespace
    breakdown["score_area"] = score_area
    breakdown["score_truncated"] = score_truncated
    breakdown["total"] = total
    return total, breakdown
