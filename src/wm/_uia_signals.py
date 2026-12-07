"""将控件快照汇总为结构信号；不依赖 UI Automation 或 Win32。"""

from __future__ import annotations

import math
from collections.abc import Iterable, Sequence
from dataclasses import dataclass

from wm.types import Rect

# UIA 控件类型 ID（与 uiautomation.ControlType 数值一致，写在这里是为了不在 Linux 上导入该包）
_CT_BUTTON = 50000
_CT_CHECKBOX = 50002
_CT_COMBOBOX = 50003
_CT_EDIT = 50004
_CT_HYPERLINK = 50005
_CT_IMAGE = 50006
_CT_MENU = 50009
_CT_MENUBAR = 50010
_CT_MENUITEM = 50011
_CT_PROGRESSBAR = 50012
_CT_RADIOBUTTON = 50013
_CT_SCROLLBAR = 50014
_CT_SLIDER = 50015
_CT_SPINNER = 50016
_CT_TEXT = 50020
_CT_CUSTOM = 50025
_CT_DOCUMENT = 50030
_CT_WINDOW = 50032
_CT_PANE = 50033
_CT_TOOLTIP = 50022
_CT_THUMB = 50027
_CT_SPLITBUTTON = 50031
_CT_HEADERITEM = 50035
_CT_TITLEBAR = 50037
_CT_SEPARATOR = 50038

# UIA OrientationType：0 = 无，1 = 水平，2 = 垂直
_ORIENTATION_NONE = 0
_ORIENTATION_HORIZONTAL = 1
_ORIENTATION_VERTICAL = 2

# 这些“叶子型”控件的子树里几乎不可能有主内容区或别的滚动区域，跳过它们的子节点
# 可以把跨进程 COM 调用次数砍掉一大半，让 0.5 s 预算尽量覆盖更多有用的层级。
# 控件本身仍会被读取（Name 用于截断统计、Edit 自身的 ScrollPattern 照样记录）。
_NO_DESCEND_TYPES = frozenset(
    {
        _CT_BUTTON,
        _CT_CHECKBOX,
        _CT_COMBOBOX,
        _CT_EDIT,
        _CT_HYPERLINK,
        _CT_IMAGE,
        _CT_MENUBAR,
        _CT_MENUITEM,
        _CT_PROGRESSBAR,
        _CT_RADIOBUTTON,
        _CT_SCROLLBAR,
        _CT_SLIDER,
        _CT_SPINNER,
        _CT_TEXT,
        _CT_TOOLTIP,
        _CT_THUMB,
        _CT_SPLITBUTTON,
        _CT_HEADERITEM,
        _CT_TITLEBAR,
        _CT_SEPARATOR,
    }
)

# Windows 的界面惯例是“点了会弹出对话框的按钮/菜单项以 ... 结尾”（如“另存为...”），
# 这不是文字被截断，统计截断时排除这些控件类型。
_ELLIPSIS_CONVENTION_TYPES = frozenset(
    {_CT_BUTTON, _CT_SPLITBUTTON, _CT_MENUITEM, _CT_MENU, _CT_MENUBAR}
)
_ELLIPSIS_SUFFIXES = ("…", "...")

# ScrollPattern 的 ViewSize 是浮点百分比，留一点余量避免把 99.999 这类舍入误差当成溢出
_FULL_VIEW_EPS = 0.05
_FULL_VIEW_PCT = 100.0

# 主内容区候选的面积差在 2% 以内视为“一样大”，此时优先选真正能滚动的那个
# （常见情况：一个不能滚的外层 Pane 和内层真正滚动的 Document 边框几乎重合）
_MAIN_AREA_TIE_RATIO = 0.98

# 主内容区至少要占窗口可见面积的 30%。更小的可滚动区域（下拉框、侧栏列表、小输入框）
# 不能代表“窗口内容是否装下”，此时宁可报告“没有主内容区”（view_pct 为 None），
# 让 scorer 退回视觉信号，也不要拿一个小控件的滚动比例误导评分。
_MIN_MAIN_AREA_RATIO = 0.30

# 判定“看得见的横向滚动条”的最小尺寸（物理像素）：太短的多半是装饰或折叠状态
_MIN_SCROLLBAR_LENGTH_PX = 32
_MIN_SCROLLBAR_THICKNESS_PX = 2
# 滚动条通常贴着滚动区域的下边缘，判断是否属于主内容区时把区域向外放宽几像素
_SCROLLBAR_REGION_MARGIN_PX = 4

# 可能对应一个原生 HWND 的控件类型：只对这些类型读 NativeWindowHandle 来去重
_HWND_BACKED_TYPES = frozenset({_CT_PANE, _CT_DOCUMENT, _CT_WINDOW, _CT_CUSTOM})


# ---------------------------------------------------------------------------
# 公共数据结构
# ---------------------------------------------------------------------------


@dataclass
class UiaSignals:
    """从目标窗口 UI Automation 树提取的结构化可读性信号。

    Attributes:
        has_h_scrollbar: 是否检测到有效横向滚动条（内容在水平方向溢出时通常为 ``True``）。
        h_view_pct: 横向可视区域占总内容的百分比，来源为 ``ScrollPattern.HorizontalViewSize``，
            取值范围 ``0–100``（单位：%）；窗口不支持横向滚动模式时为 ``None``。
        v_view_pct: 纵向可视区域占总内容的百分比，来源为 ``ScrollPattern.VerticalViewSize``，
            取值范围 ``0–100``（单位：%）；窗口不支持纵向滚动模式时为 ``None``。
        truncated_text_count: 检测到疑似被省略号（如 ``"…"`` 或 ``"..."``）截断的文本控件数量，
            单位：个。
        element_count: 本次遍历到的有效 UI 控件总数，用于识别布局折叠或空树兜底，单位：个。
        timed_out: 遍历是否因超时被提前截断。为 ``True`` 时上面各项只基于已遍历的部分，
            ``element_count`` 偏小、主内容区可能没找到，评分时应降低 UIA 信号的权重。
    """

    has_h_scrollbar: bool
    h_view_pct: float | None
    v_view_pct: float | None
    truncated_text_count: int
    element_count: int
    timed_out: bool = False


@dataclass(frozen=True)
class NodeInfo:
    """遍历时从单个 UIA 控件读出的少量属性快照。

    只保存汇总需要的字段，让 ``summarize`` 成为不依赖 Windows 的纯函数。

    Attributes:
        depth: 在控件树中的深度，根窗口为 ``0``。
        control_type: UIA ControlType ID（例如 ``50014`` 表示 ScrollBar）。
        name: 控件的 ``Name`` 属性（可能为空字符串）。
        rect: 控件边框（屏幕坐标，物理像素）；读取失败时为 ``None``。
        is_offscreen: UIA ``IsOffscreen``；屏幕外的控件不参与任何统计。
        has_scroll_pattern: 是否支持 ScrollPattern。
        h_scrollable: ScrollPattern.HorizontallyScrollable。
        h_view_size: ScrollPattern.HorizontalViewSize（0–100，%），读取失败为 ``None``。
        v_scrollable: ScrollPattern.VerticallyScrollable。
        v_view_size: ScrollPattern.VerticalViewSize（0–100，%），读取失败为 ``None``。
        orientation: UIA ``Orientation``（0 无 / 1 水平 / 2 垂直），只对 ScrollBar 读取。
        class_name: 控件类名，只对滚动相关控件读取，供命令行自测打印。
        is_enabled: UIA ``IsEnabled``，只对 ScrollBar 读取；被禁用的滚动条（内容不溢出时
            有的程序仍画出一根灰色滚动条）不算“有横向滚动条”。
    """

    depth: int
    control_type: int
    name: str = ""
    rect: Rect | None = None
    is_offscreen: bool = False
    has_scroll_pattern: bool = False
    h_scrollable: bool = False
    h_view_size: float | None = None
    v_scrollable: bool = False
    v_view_size: float | None = None
    orientation: int = _ORIENTATION_NONE
    class_name: str = ""
    is_enabled: bool = True


# ---------------------------------------------------------------------------
# 汇总层：纯函数
# ---------------------------------------------------------------------------


def _intersect(a: Rect, b: Rect) -> Rect | None:
    """返回两个矩形的交集；不相交（或只相切）时返回 ``None``。"""
    left = max(a.x, b.x)
    top = max(a.y, b.y)
    right = min(a.x + a.width, b.x + b.width)
    bottom = min(a.y + a.height, b.y + b.height)
    if right <= left or bottom <= top:
        return None
    return Rect(x=left, y=top, width=right - left, height=bottom - top)


def _expand(rect: Rect, margin: int) -> Rect:
    """把矩形向四周各放宽 ``margin`` 像素。"""
    return Rect(
        x=rect.x - margin,
        y=rect.y - margin,
        width=rect.width + 2 * margin,
        height=rect.height + 2 * margin,
    )


def _visible_part(rect: Rect | None, clip: Rect | None) -> Rect | None:
    """返回控件在窗口内实际可见的部分（裁剪到窗口矩形）。

    UIA 给出的边框可能超出窗口（例如网页里很长的文档元素），只有落在窗口内的
    那部分才是用户能看到的，比较“哪个区域最大”时必须先裁剪。
    """
    if rect is None or rect.width <= 0 or rect.height <= 0:
        return None
    if clip is None:
        return rect
    return _intersect(rect, clip)


def _is_scrollable_any(node: NodeInfo) -> bool:
    """该控件当前是否真的能在任一方向滚动（内容有溢出）。"""
    return node.h_scrollable or node.v_scrollable


def _pick_main_area(nodes: Iterable[NodeInfo], clip: Rect | None) -> NodeInfo | None:
    """在带 ScrollPattern 的控件里选出“主内容区”。

    规则：可见面积（裁剪到窗口后）最大的那个；面积相差不到 2% 的几个候选里，
    优先选真正能滚动的，再优先选面积更大的，最后优先选更深（更具体）的控件。
    有窗口边框时，候选必须至少占窗口可见面积的 30%（见 ``_MIN_MAIN_AREA_RATIO``）。

    Args:
        nodes: 遍历得到的控件列表。
        clip: 窗口可见边框；为 ``None`` 时不裁剪。

    Returns:
        主内容区控件；没有任何带 ScrollPattern 且可见的控件时返回 ``None``。
    """
    candidates: list[tuple[NodeInfo, int]] = []
    for node in nodes:
        if node.is_offscreen or not node.has_scroll_pattern:
            continue
        visible = _visible_part(node.rect, clip)
        if visible is None:
            continue
        candidates.append((node, visible.width * visible.height))
    if clip is not None:
        min_area = clip.width * clip.height * _MIN_MAIN_AREA_RATIO
        candidates = [(n, a) for n, a in candidates if a >= min_area]
    if not candidates:
        return None
    max_area = max(area for _, area in candidates)
    near_largest = [(n, a) for n, a in candidates if a >= max_area * _MAIN_AREA_TIE_RATIO]
    best, _ = max(
        near_largest, key=lambda item: (_is_scrollable_any(item[0]), item[1], item[0].depth)
    )
    return best


def _view_pct(scrollable: bool, view_size: float | None) -> float | None:
    """把 ScrollPattern 的 ViewSize 规整成 0–100 的百分比。

    按 UIA 规范，某方向不可滚动时可视比例就是 100%（有的实现会返回 -1 之类的哨兵值，
    这里统一成 100）。可滚动但读数失败或不是有限数时返回 ``None``。
    """
    if not scrollable:
        return _FULL_VIEW_PCT
    if view_size is None or not math.isfinite(view_size):
        return None
    return min(_FULL_VIEW_PCT, max(0.0, float(view_size)))


def _is_visible_h_scrollbar(node: NodeInfo, region: Rect | None) -> bool:
    """判断一个控件是不是“看得见的横向滚动条”。

    条件：控件类型是 ScrollBar、不在屏幕外、未被禁用、方向为水平（Orientation 缺失时按宽是高的
    两倍以上推断）、尺寸不是一条细线，且与 ``region``（主内容区或整个窗口）有足够重叠。
    """
    if node.control_type != _CT_SCROLLBAR or node.is_offscreen or not node.is_enabled:
        return False
    if node.rect is None:
        return False
    rect = node.rect
    if node.orientation == _ORIENTATION_VERTICAL:
        return False
    if node.orientation != _ORIENTATION_HORIZONTAL and rect.width < 2 * rect.height:
        return False
    visible = (
        rect if region is None else _intersect(rect, _expand(region, _SCROLLBAR_REGION_MARGIN_PX))
    )
    if visible is None:
        return False
    return (
        visible.width >= _MIN_SCROLLBAR_LENGTH_PX and visible.height >= _MIN_SCROLLBAR_THICKNESS_PX
    )


def _looks_truncated(node: NodeInfo) -> bool:
    """判断控件名称是否像被省略号截断的文字。

    排除两类误报：
    - 按钮/菜单项以 "..." 结尾是“会弹出对话框”的界面惯例，不算截断；
    - 名称只有省略号本身（如 VS Code 的“...”更多按钮）也不算。
    """
    if node.is_offscreen or node.control_type in _ELLIPSIS_CONVENTION_TYPES:
        return False
    name = node.name.strip()
    for suffix in _ELLIPSIS_SUFFIXES:
        if name.endswith(suffix):
            body = name[: -len(suffix)].strip(" .…")
            return bool(body)
    return False


def summarize(
    nodes: Sequence[NodeInfo],
    window_rect: Rect | None,
    *,
    timed_out: bool = False,
) -> UiaSignals:
    """把遍历得到的控件列表汇总成 ``UiaSignals``（纯函数，不调用任何 Windows API）。

    Args:
        nodes: 遍历收集到的控件（可以是超时前的部分结果）。
        window_rect: 窗口可见边框（物理像素），用于裁剪控件面积；为 ``None`` 时退回到
            根控件（``depth == 0``）的边框，再没有就不裁剪。
        timed_out: 原样写入结果的 ``timed_out`` 字段。

    Returns:
        汇总后的结构信号。没有任何带 ScrollPattern 的可见控件时，两个 ``*_view_pct`` 为 ``None``。
    """
    visible_nodes = [n for n in nodes if not n.is_offscreen]

    clip = window_rect
    if clip is None:
        clip = next((n.rect for n in visible_nodes if n.depth == 0 and n.rect is not None), None)

    main = _pick_main_area(visible_nodes, clip)
    h_pct: float | None = None
    v_pct: float | None = None
    has_h = False
    if main is not None:
        h_pct = _view_pct(main.h_scrollable, main.h_view_size)
        v_pct = _view_pct(main.v_scrollable, main.v_view_size)
        # HorizontallyScrollable 为真本身就意味着横向有溢出；读不到比例时也按溢出处理
        has_h = main.h_scrollable and (h_pct is None or h_pct < _FULL_VIEW_PCT - _FULL_VIEW_EPS)

    if not has_h:
        # 没有 ScrollPattern 的框架（或模式说不能滚但界面上确实有滚动条）时，
        # 退而看有没有可见的横向 ScrollBar 控件；有主内容区时只认主内容区里的，
        # 避免把侧栏、标签栏之类小区域的滚动条算进来。
        region = _visible_part(main.rect, clip) if main is not None else clip
        has_h = any(_is_visible_h_scrollbar(n, region) for n in visible_nodes)

    return UiaSignals(
        has_h_scrollbar=has_h,
        h_view_pct=h_pct,
        v_view_pct=v_pct,
        truncated_text_count=sum(1 for n in visible_nodes if _looks_truncated(n)),
        element_count=len(visible_nodes),
        timed_out=timed_out,
    )


def _empty_signals(*, timed_out: bool = False) -> UiaSignals:
    """UIA 不可用或出错时返回的“什么也没读到”信号。"""
    return UiaSignals(
        has_h_scrollbar=False,
        h_view_pct=None,
        v_view_pct=None,
        truncated_text_count=0,
        element_count=0,
        timed_out=timed_out,
    )
