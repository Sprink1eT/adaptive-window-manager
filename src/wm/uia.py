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
import math
import queue
import sys
import threading
import time
from collections import deque
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass, field
from types import ModuleType
from typing import Any

from wm.types import Rect

logger = logging.getLogger(__name__)

# ---------------------------------------------------------------------------
# 常量
# ---------------------------------------------------------------------------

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

# --- Chromium / Electron 无障碍唤醒 ---
_WM_GETOBJECT = 0x003D
_OBJID_CLIENT = -4
_SMTO_ABORTIFHUNG = 0x0002
_WAKE_TIMEOUT_MS = 100
# 唤醒消息总共最多占用的时间，给真正的遍历留出大部分 0.5 s 预算
_WAKE_TOTAL_BUDGET_S = 0.15
# 同一个顶层窗口在这么长时间内只唤醒一次，避免每次探测都打扰目标进程
_WAKE_INTERVAL_S = 60.0
_WAKE_HISTORY_MAX = 256
_CHROMIUM_TOP_CLASS_PREFIX = "Chrome_WidgetWin_"
_CHROMIUM_RENDER_CLASS = "Chrome_RenderWidgetHostHWND"
_MAX_RENDER_TARGETS = 4
_MAX_CHILD_ENUM = 512
# 可能对应一个原生 HWND 的控件类型：只对这些类型读 NativeWindowHandle 来去重
_HWND_BACKED_TYPES = frozenset({_CT_PANE, _CT_DOCUMENT, _CT_WINDOW, _CT_CUSTOM})
# IAccessible 接口 IID，用于把 WM_GETOBJECT 返回的 LRESULT 换回对象并立即释放
_IID_IACCESSIBLE = "{618736E0-3C3D-11CF-810C-00AA00389B71}"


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


# ---------------------------------------------------------------------------
# 线程 / 超时层
# ---------------------------------------------------------------------------


class _Collector:
    """工作线程与调用方共享的结果收集器。

    工作线程每读完一个控件就 ``add`` 一次；调用方等到超时后调用 ``stop_and_snapshot``
    拿走当前已收集的部分。之后工作线程再 ``add`` 会得到 ``False``，据此尽快退出。
    """

    def __init__(self, deadline: float) -> None:
        self.deadline = deadline
        self.done = threading.Event()
        self.error: Exception | None = None
        # 遍历是否因为到达截止时间而提前结束。工作线程可能恰好在截止时刻自己收尾并
        # 设置 done，调用方会以为“正常完成”；这个标志避免把截断的结果误报为完整结果。
        self.hit_deadline = False
        self._stop = threading.Event()
        self._lock = threading.Lock()
        self._nodes: list[NodeInfo] = []
        self._info: dict[str, str] = {}

    def should_stop(self) -> bool:
        """调用方已取走结果，或已过截止时间。遍历循环在每个控件之间检查一次。"""
        if self._stop.is_set():
            return True
        if time.monotonic() >= self.deadline:
            self.hit_deadline = True
            return True
        return False

    def add(self, node: NodeInfo) -> bool:
        """追加一个控件；调用方已取走结果时返回 ``False``，遍历应立即结束。"""
        with self._lock:
            if self._stop.is_set():
                return False
            self._nodes.append(node)
            return True

    def set_info(self, key: str, value: str) -> None:
        """记录一条诊断信息（例如是否发送了 Chromium 唤醒），供命令行自测打印。"""
        with self._lock:
            self._info[key] = value

    def stop_and_snapshot(self) -> tuple[list[NodeInfo], dict[str, str]]:
        """通知工作线程停止，并返回此刻已收集的控件与诊断信息的副本。"""
        with self._lock:
            self._stop.set()
            return list(self._nodes), dict(self._info)


# 遍历函数签名：(hwnd, 收集器, 最大深度) -> None。测试里可以注入假的遍历函数。
Walker = Callable[[int, _Collector, int], None]


@dataclass
class _Job:
    """交给工作线程的一次遍历任务。"""

    hwnd: int
    max_depth: int
    walker: Walker
    collector: _Collector

    def execute(self) -> None:
        """运行遍历函数；任何异常都记录到收集器里，绝不让它杀死工作线程。"""
        try:
            self.walker(self.hwnd, self.collector, self.max_depth)
        except Exception as exc:  # 第三方 COM 调用可能抛出任意异常
            self.collector.error = exc
        finally:
            self.collector.done.set()


class _Worker(threading.Thread):
    """长期存活的 UIA 工作线程，一次只处理一个任务。

    为什么不每次新开线程：COM 需要按线程初始化，而 ``uiautomation`` 的全局
    ``IUIAutomation`` 单例是在第一个使用它的线程里创建的。让少数几个线程长期存活、
    从不 ``CoUninitialize``，可以保证这个单例所在的 COM 环境一直有效，也避免每次
    探测都新建线程、重复初始化 COM。只有当前线程卡死时才换新线程。
    （COM 线程模型的完整假设见模块文档字符串。）
    """

    def __init__(self, index: int) -> None:
        super().__init__(name=f"wm-uia-{index}", daemon=True)
        self.idle = threading.Event()
        self.idle.set()
        self._jobs: queue.SimpleQueue[_Job | None] = queue.SimpleQueue()

    def submit(self, job: _Job) -> None:
        """投递任务（调用方需已确认线程空闲）。"""
        self.idle.clear()
        self._jobs.put(job)

    def abandon(self) -> None:
        """放弃该线程：卡住的调用返回后，它读到哨兵 ``None`` 就会退出。"""
        self._jobs.put(None)

    def run(self) -> None:
        while True:
            job = self._jobs.get()
            if job is None:
                return
            job.execute()
            self.idle.set()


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


@dataclass
class _ReadResult:
    """一次读取的完整结果（信号 + 原始控件 + 诊断信息），命令行自测用。"""

    signals: UiaSignals
    nodes: list[NodeInfo] = field(default_factory=list)
    info: dict[str, str] = field(default_factory=dict)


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


def _safe_get(getter: Callable[[], Any], default: Any = None) -> Any:
    """读取一个 UIA 属性；控件消失或不支持时（COMError 等）返回默认值而不是中断遍历。"""
    try:
        return getter()
    except Exception:  # COMError / ValueError / AttributeError 都按“读不到”处理
        return default


def _rect_from_uia(raw: Any) -> Rect | None:
    """把 uiautomation 的 Rect（left/top/right/bottom）转换为 ``wm.types.Rect``。"""
    if raw is None:
        return None
    try:
        left, top = int(raw.left), int(raw.top)
        width, height = int(raw.right) - left, int(raw.bottom) - top
    except (AttributeError, TypeError, ValueError):
        return None
    if width <= 0 or height <= 0:
        return None
    return Rect(x=left, y=top, width=width, height=height)


def _to_float(value: Any) -> float | None:
    """把 COM 返回值转成浮点数，失败返回 ``None``。"""
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


_MISSING = object()


def _control_type_of(ctrl: Any) -> int | None:
    """取得控件类型，尽量不发起跨进程调用。

    uiautomation 创建 Control 对象时已经读过一次 ControlType（用它选择 ButtonControl、
    TextControl 等子类），并把值存在 ``searchProperties["ControlType"]`` 里，直接复用即可；
    取不到时才再调用一次 ``ControlType`` 属性。控件已消失时返回 ``None``。
    """
    props = getattr(ctrl, "searchProperties", None)
    if isinstance(props, dict):
        cached = props.get("ControlType")
        if isinstance(cached, int):
            return cached
    value = _safe_get(lambda: int(ctrl.ControlType))
    return value if isinstance(value, int) else None


def _native_handle(ctrl: Any) -> int:
    """读取控件对应的原生窗口句柄；不是 HWND 控件或读取失败时为 0。"""
    value = _safe_get(lambda: int(ctrl.NativeWindowHandle), 0)
    return value if isinstance(value, int) else 0


def _read_node(
    ctrl: Any, depth: int, scroll_pattern_id: int, control_type: int | None = None
) -> NodeInfo | None:
    """读取单个控件的属性。每个属性都是一次跨进程 COM 调用，因此按需读取。

    屏幕外的控件只读 IsOffscreen 就返回，调用方据此跳过整棵子树。
    控件在读取过程中消失（IsOffscreen 都读不到）时返回 ``None``。
    """
    if control_type is None:
        control_type = _control_type_of(ctrl)
    if control_type is None:
        return None  # 控件已经消失
    offscreen_raw = _safe_get(lambda: ctrl.IsOffscreen, _MISSING)
    if offscreen_raw is _MISSING:
        return None  # 控件已经消失
    is_offscreen = bool(offscreen_raw)
    if is_offscreen:
        return NodeInfo(depth=depth, control_type=control_type, is_offscreen=True)

    rect = _rect_from_uia(_safe_get(lambda: ctrl.BoundingRectangle))
    name = _safe_get(lambda: ctrl.Name, "") or ""

    has_scroll = False
    h_scrollable = v_scrollable = False
    h_view: float | None = None
    v_view: float | None = None
    # GetPattern 内部已吞掉 COMError，不支持时返回 None
    pattern = _safe_get(lambda: ctrl.GetPattern(scroll_pattern_id))
    if pattern is not None:
        has_scroll = True
        h_scrollable = bool(_safe_get(lambda: pattern.HorizontallyScrollable, False))
        v_scrollable = bool(_safe_get(lambda: pattern.VerticallyScrollable, False))
        h_view = _to_float(_safe_get(lambda: pattern.HorizontalViewSize))
        v_view = _to_float(_safe_get(lambda: pattern.VerticalViewSize))

    orientation = _ORIENTATION_NONE
    is_enabled = True
    if control_type == _CT_SCROLLBAR:
        orientation = int(_safe_get(lambda: ctrl.Orientation, _ORIENTATION_NONE) or 0)
        is_enabled = bool(_safe_get(lambda: ctrl.IsEnabled, True))

    class_name = ""
    if has_scroll or control_type == _CT_SCROLLBAR:
        class_name = _safe_get(lambda: ctrl.ClassName, "") or ""

    return NodeInfo(
        depth=depth,
        control_type=control_type,
        name=str(name),
        rect=rect,
        is_offscreen=is_offscreen,
        has_scroll_pattern=has_scroll,
        h_scrollable=h_scrollable,
        h_view_size=h_view,
        v_scrollable=v_scrollable,
        v_view_size=v_view,
        orientation=orientation,
        class_name=str(class_name),
        is_enabled=is_enabled,
    )


def _uia_walk(
    hwnd: int, collector: _Collector, max_depth: int, *, wake_chromium: bool = True
) -> None:
    """广度优先遍历窗口的 UIA 控件树，把可见控件逐个放进收集器。

    为什么用广度优先：超时截断时，先拿到的是浅层的大容器（主内容区、滚动条通常在
    较浅的层级），比深度优先钻进某个列表的几百个子项更有用。

    Args:
        hwnd: 目标顶层窗口句柄。
        collector: 结果收集器，同时提供停止标志与截止时间。
        max_depth: 最大深度（根为 0）；该深度的控件会被读取，但不再展开其子节点。
        wake_chromium: 是否先给 Chromium/Electron 窗口发送无障碍唤醒消息。
    """
    auto = _get_uia()

    render_hwnds: list[int] = []
    try:
        api = _get_user32()
        targets = _wake_targets(hwnd, api.class_name(hwnd), api.child_windows(hwnd))
        render_hwnds = [h for h in targets if h != hwnd]
        if wake_chromium and targets and not collector.should_stop():
            sent = _wake_chromium_accessibility(api, hwnd, targets, collector.deadline)
            collector.set_info("chromium_wake", str(sent))
    except Exception:  # 唤醒只是锦上添花，失败不影响遍历
        logger.debug("检测/唤醒 Chromium 窗口失败", exc_info=True)

    if collector.should_stop():
        return
    scroll_pattern_id = int(auto.PatternId.ScrollPattern)

    # 队列元素：(控件, 深度, 是否为 Chromium 渲染窗口子树的根)
    pending: deque[tuple[Any, int, bool]] = deque()
    # Chromium/Electron 的网页 Document（带 ScrollPattern）藏在很深的层级，前面还有大量
    # 浏览器外壳控件（标签栏、地址栏、书签栏）。直接从渲染窗口 Chrome_RenderWidgetHostHWND
    # 开始、并放在队首，约 0.3 s 内就能读到网页文档；深度记为 1（真实深度未知）。
    for render_hwnd in render_hwnds:
        render_root = _safe_get(functools.partial(auto.ControlFromHandle, render_hwnd))
        if render_root is not None:
            pending.append((render_root, 1, True))
    # 根窗口取不到（例如窗口刚关闭）时不抛异常，至少保留已放进队列的渲染窗口子树
    root = _safe_get(functools.partial(auto.ControlFromHandle, hwnd))
    if root is not None:
        pending.append((root, 0, False))
    render_set = set(render_hwnds)

    while pending:
        if collector.should_stop():
            return
        ctrl, depth, is_render_root = pending.popleft()
        control_type = _control_type_of(ctrl)
        if control_type is None:
            continue
        # 去重：从根窗口遍历时又走到了已经作为队首单独遍历过的渲染窗口，整棵跳过。
        # 只对可能对应 HWND 的控件类型多读一次 NativeWindowHandle，其余控件不额外花费。
        if (
            render_set
            and not is_render_root
            and control_type in _HWND_BACKED_TYPES
            and _native_handle(ctrl) in render_set
        ):
            continue
        node = _read_node(ctrl, depth, scroll_pattern_id, control_type)
        if node is None or node.is_offscreen:
            continue  # 屏幕外的子树整棵跳过，既省时间又符合“只看用户能看到的”
        if not collector.add(node):
            return
        if depth >= max_depth or node.control_type in _NO_DESCEND_TYPES:
            continue
        child = _safe_get(ctrl.GetFirstChildControl)
        while child is not None:
            pending.append((child, depth + 1, False))
            if collector.should_stop():
                return
            child = _safe_get(child.GetNextSiblingControl)


# ---------------------------------------------------------------------------
# Chromium / Electron 无障碍唤醒
# ---------------------------------------------------------------------------
#
# Chromium 内核（Edge、Chrome、Electron 应用如 Antigravity / VS Code）为了省资源，
# 默认不构建网页内容的无障碍树，只有检测到辅助技术（屏幕阅读器等）在访问时才打开。
# 它的检测方式之一：渲染窗口（类名 Chrome_RenderWidgetHostHWND）收到
# WM_GETOBJECT(OBJID_CLIENT) 请求，就认为有 MSAA/UIA 客户端，于是开启网页无障碍树。
# 树是异步构建的，所以**第一次唤醒往往要到下一次读取才看得到网页内容**；
# 这里按顶层窗口限频（60 秒一次），不要求用户改浏览器启动参数。
#
# 副作用提示：Electron 应用（VS Code 系）在检测到无障碍客户端后可能提示或进入
# “屏幕阅读器优化”模式；如有困扰，可在该应用设置 editor.accessibilitySupport = off，
# 或调用 read_signals(..., wake_chromium=False)。

_wake_lock = threading.Lock()
_wake_history: dict[int, float] = {}


def _wake_targets(top_hwnd: int, top_class: str, children: Sequence[tuple[int, str]]) -> list[int]:
    """根据顶层窗口类名与子窗口（句柄, 类名）列表，决定要给哪些窗口发唤醒消息（纯函数）。

    Returns:
        需要发送 ``WM_GETOBJECT`` 的窗口句柄列表；不是 Chromium 窗口时为空列表。
    """
    renders = [h for h, cls in children if cls == _CHROMIUM_RENDER_CLASS][:_MAX_RENDER_TARGETS]
    is_chromium_top = top_class.startswith(_CHROMIUM_TOP_CLASS_PREFIX)
    if not renders and not is_chromium_top:
        return []
    return [top_hwnd, *renders]


def _wake_due(top_hwnd: int, now: float) -> bool:
    """限频检查：同一顶层窗口 ``_WAKE_INTERVAL_S`` 秒内只唤醒一次（只检查，不记录）。"""
    with _wake_lock:
        last = _wake_history.get(top_hwnd)
        return last is None or now - last >= _WAKE_INTERVAL_S


def _record_wake(top_hwnd: int, now: float) -> None:
    """记录一次成功发送的唤醒。只有真的发出了消息才记录，否则下次还会重试。"""
    with _wake_lock:
        if len(_wake_history) >= _WAKE_HISTORY_MAX:
            _wake_history.clear()
        _wake_history[top_hwnd] = now


class _User32:
    """本模块自用的 user32 / oleacc 函数原型（独立实例，不影响 wm.winapi 的配置）。"""

    def __init__(self) -> None:
        import ctypes
        from ctypes import wintypes

        self.ctypes = ctypes
        # WINFUNCTYPE / WinDLL 只在 Windows 版 ctypes 中存在，Linux 上做类型检查时需忽略
        self.enum_proc_type: Any = ctypes.WINFUNCTYPE(  # type: ignore[attr-defined,unused-ignore]
            wintypes.BOOL, wintypes.HWND, wintypes.LPARAM
        )
        u32: Any = ctypes.WinDLL("user32", use_last_error=True)  # type: ignore[attr-defined,unused-ignore]
        u32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
        u32.GetClassNameW.restype = ctypes.c_int
        u32.EnumChildWindows.argtypes = [wintypes.HWND, self.enum_proc_type, wintypes.LPARAM]
        u32.EnumChildWindows.restype = wintypes.BOOL
        u32.SendMessageTimeoutW.argtypes = [
            wintypes.HWND,
            wintypes.UINT,
            wintypes.WPARAM,
            wintypes.LPARAM,
            wintypes.UINT,
            wintypes.UINT,
            ctypes.POINTER(ctypes.c_ssize_t),
        ]
        u32.SendMessageTimeoutW.restype = ctypes.c_ssize_t
        self.user32 = u32
        oleacc: Any = ctypes.WinDLL("oleacc")  # type: ignore[attr-defined,unused-ignore]
        oleacc.ObjectFromLresult.argtypes = [
            ctypes.c_ssize_t,
            ctypes.c_void_p,
            wintypes.WPARAM,
            ctypes.c_void_p,
        ]
        oleacc.ObjectFromLresult.restype = ctypes.c_long
        self.oleacc = oleacc

    def class_name(self, hwnd: int) -> str:
        buf = self.ctypes.create_unicode_buffer(256)
        if self.user32.GetClassNameW(hwnd, buf, 256) <= 0:
            return ""
        return str(buf.value)

    def child_windows(self, hwnd: int) -> list[tuple[int, str]]:
        """枚举所有后代子窗口（句柄, 类名）。只读窗口管理器数据，不会向目标进程发消息。"""
        result: list[tuple[int, str]] = []

        def _callback(child: int, _lparam: int) -> bool:
            if child:
                result.append((int(child), self.class_name(int(child))))
            return len(result) < _MAX_CHILD_ENUM

        self.user32.EnumChildWindows(hwnd, self.enum_proc_type(_callback), 0)
        return result

    def send_get_object(self, hwnd: int, timeout_ms: int) -> int:
        """带超时发送 WM_GETOBJECT(OBJID_CLIENT)，返回对方的 LRESULT（失败为 0）。

        SMTO_ABORTIFHUNG：目标进程已被系统判定为“未响应”时立即返回，不白等。
        """
        # LRESULT 是有符号的指针宽度整数，按 c_ssize_t 读取，失败时的负值不会被误当成大正数
        result = self.ctypes.c_ssize_t(0)
        ok = self.user32.SendMessageTimeoutW(
            hwnd,
            _WM_GETOBJECT,
            0,
            _OBJID_CLIENT,
            _SMTO_ABORTIFHUNG,
            max(1, timeout_ms),
            self.ctypes.byref(result),
        )
        return int(result.value) if ok else 0

    def release_lresult(self, lresult: int) -> None:
        """把 WM_GETOBJECT 返回的 LRESULT 换回 COM 对象并立刻释放。

        服务端用 LresultFromObject 为我们准备了一个对象引用，客户端不取走的话这份
        引用会一直挂在目标进程里；这里取出后随即释放，避免泄漏。
        """
        if lresult <= 0:
            return
        # comtypes 是 uiautomation 的依赖，只在 Windows 上存在，用 import_module 延迟导入
        comtypes: Any = importlib.import_module("comtypes")
        iid = comtypes.GUID(_IID_IACCESSIBLE)
        punk = self.ctypes.POINTER(comtypes.IUnknown)()
        self.oleacc.ObjectFromLresult(lresult, self.ctypes.byref(iid), 0, self.ctypes.byref(punk))
        # comtypes 的接口指针在被回收时会自动调用 Release()，这里显式删除让它立即发生
        del punk


_user32_cache: _User32 | None = None


def _get_user32() -> _User32:
    global _user32_cache
    if _user32_cache is None:
        _user32_cache = _User32()
    return _user32_cache


def _wake_chromium_accessibility(
    api: _User32, hwnd: int, targets: Sequence[int], deadline: float
) -> int:
    """给 Chromium/Electron 窗口发送无障碍唤醒消息。

    Args:
        api: user32/oleacc 封装（测试时可替换为假对象）。
        hwnd: 顶层窗口句柄（限频按它计算）。
        targets: ``_wake_targets`` 选出的目标窗口。
        deadline: ``time.monotonic()`` 截止时间。每条消息的超时不超过 100 ms，
            全部消息合计不超过 150 ms，也不会越过该截止时间。

    Returns:
        实际发送了消息的窗口个数；不是 Chromium 窗口或处于限频期内时为 ``0``。
    """
    if not targets or not _wake_due(hwnd, time.monotonic()):
        return 0
    wake_deadline = min(deadline, time.monotonic() + _WAKE_TOTAL_BUDGET_S)
    sent = 0
    for target in targets:
        remaining_ms = int((wake_deadline - time.monotonic()) * 1000)
        if remaining_ms <= 0:
            break
        lresult = api.send_get_object(target, min(_WAKE_TIMEOUT_MS, remaining_ms))
        sent += 1
        try:
            api.release_lresult(lresult)
        except Exception:
            logger.debug("释放 WM_GETOBJECT 返回对象失败", exc_info=True)
    if sent:
        _record_wake(hwnd, time.monotonic())
    return sent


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


# ---------------------------------------------------------------------------
# 命令行自测入口（延迟导入 argparse，避免影响模块冷导入耗时）
# ---------------------------------------------------------------------------

_CONTROL_TYPE_NAMES = {
    50000: "Button",
    50002: "CheckBox",
    50003: "ComboBox",
    50004: "Edit",
    50005: "Hyperlink",
    50006: "Image",
    50007: "ListItem",
    50008: "List",
    50009: "Menu",
    50010: "MenuBar",
    50011: "MenuItem",
    50014: "ScrollBar",
    50018: "Tab",
    50019: "TabItem",
    50020: "Text",
    50021: "ToolBar",
    50023: "Tree",
    50024: "TreeItem",
    50025: "Custom",
    50026: "Group",
    50028: "DataGrid",
    50029: "DataItem",
    50030: "Document",
    50032: "Window",
    50033: "Pane",
    50036: "Table",
}


def _format_pct(value: float | None) -> str:
    return "None" if value is None else f"{value:.1f}%"


def _format_node(node: NodeInfo, *, is_main: bool) -> str:
    """把一个“值得关注”的控件格式化成一行，供 --dump 打印。"""
    tags = []
    if is_main:
        tags.append("MAIN")
    if node.has_scroll_pattern:
        tags.append("SCROLL")
    if node.control_type == _CT_SCROLLBAR:
        orient = {1: "H", 2: "V"}.get(node.orientation, "?")
        tags.append(f"SCROLLBAR-{orient}")
    if _looks_truncated(node):
        tags.append("TRUNC")
    ct = _CONTROL_TYPE_NAMES.get(node.control_type, str(node.control_type))
    r = node.rect
    rect = f"({r.x},{r.y} {r.width}x{r.height})" if r is not None else "(无边框)"
    line = f"[{'/'.join(tags)}] depth={node.depth} {ct} class={node.class_name!r} rect={rect}"
    if node.has_scroll_pattern:
        line += (
            f" H={'可滚' if node.h_scrollable else '不可滚'}"
            f" {_format_pct(_view_pct(node.h_scrollable, node.h_view_size))}"
            f" V={'可滚' if node.v_scrollable else '不可滚'}"
            f" {_format_pct(_view_pct(node.v_scrollable, node.v_view_size))}"
        )
    name = node.name.strip().replace("\n", " ")
    if name:
        line += f" name={name[:60]!r}"
    return line


def _is_interesting(node: NodeInfo) -> bool:
    return node.has_scroll_pattern or node.control_type == _CT_SCROLLBAR or _looks_truncated(node)


def _parse_hwnd_arg(text: str) -> int:
    """解析十进制或 0x 十六进制的窗口句柄；格式不对时返回 0（由调用方提示用户）。"""
    try:
        return int(text.strip(), 0)
    except ValueError:
        return 0


def _cli_main(argv: list[str] | None = None) -> int:
    """命令行自测：读取指定窗口（默认前台窗口）的 UIA 信号并打印。"""
    import argparse

    parser = argparse.ArgumentParser(
        prog="python -m wm.uia",
        description="UI Automation 结构信号自测工具（坐标单位：物理像素）",
    )
    parser.add_argument("--hwnd", help="目标窗口句柄（十进制或 0x 十六进制）；省略则读取前台窗口")
    parser.add_argument(
        "--delay", type=float, default=3.0, help="省略 --hwnd 时，等待几秒再读前台窗口（默认 3）"
    )
    parser.add_argument("--timeout", type=float, default=0.5, help="单次读取超时，秒（默认 0.5）")
    parser.add_argument(
        "--max-depth", type=int, default=_DEFAULT_MAX_DEPTH, help="遍历深度上限（默认 12）"
    )
    parser.add_argument(
        "--repeat",
        type=int,
        default=2,
        help="连续读取次数（默认 2：Chromium/Electron 首次唤醒往往第二次才生效）",
    )
    parser.add_argument("--gap", type=float, default=1.0, help="两次读取之间的间隔，秒（默认 1）")
    parser.add_argument(
        "--dump", type=int, default=0, metavar="N", help="打印最后一次读取中前 N 个值得关注的控件"
    )
    parser.add_argument("--no-wake", action="store_true", help="不发送 Chromium 无障碍唤醒消息")
    args = parser.parse_args(argv)

    # 先校验参数再导入 wm.winapi：参数写错时给出友好提示，而不是一大段异常堆栈
    hwnd = 0
    if args.hwnd:
        hwnd = _parse_hwnd_arg(args.hwnd)
        if hwnd <= 0:
            print(
                f"--hwnd 参数无效：{args.hwnd!r}，应为大于 0 的十进制或 0x 十六进制整数"
                "（示例：--hwnd 0x1A2B3C 或 --hwnd 1715004）"
            )
            return 2

    from wm.winapi import enable_dpi_awareness, get_foreground_window, get_window_info

    # 必须在导入 uiautomation 之前启用 Per-Monitor V2，否则坐标可能被系统缩放
    enable_dpi_awareness()

    if not hwnd:
        print(f"请在 {args.delay:g} 秒内切换到要测试的窗口……", flush=True)
        time.sleep(max(0.0, args.delay))
        fg = get_foreground_window()
        if fg is None:
            print("没有找到可用的前台窗口。")
            return 1
        hwnd = fg.hwnd

    try:
        info = get_window_info(hwnd)
    except (OSError, ValueError) as exc:
        print(
            f"无法读取窗口 0x{hwnd:X}：{exc}"
            "（窗口可能已关闭，可用 python -m wm.winapi --list 查看）"
        )
        return 1
    r = info.rect
    print(
        f"hwnd=0x{hwnd:08X} | process={info.process_name or '<unknown>'} | "
        f"class={info.class_name} | visible=({r.x}, {r.y}, {r.width}x{r.height}) | "
        f"dpi={info.monitor.dpi} | title={info.title}"
    )

    if not _uia_available():
        print("UI Automation 不可用（需要 Windows 并安装 uiautomation 包）。")
        return 1

    walker: Walker = functools.partial(_uia_walk, wake_chromium=not args.no_wake)
    result: _ReadResult | None = None
    for i in range(max(1, args.repeat)):
        if i > 0:
            time.sleep(max(0.0, args.gap))
        started = time.perf_counter()
        result = _read(hwnd, args.timeout, args.max_depth, walker, info.rect)
        elapsed_ms = (time.perf_counter() - started) * 1000
        s = result.signals
        wake = result.info.get("chromium_wake", "-")
        print(
            f"第 {i + 1} 次: has_h_scrollbar={s.has_h_scrollbar} | "
            f"h_view_pct={_format_pct(s.h_view_pct)} | v_view_pct={_format_pct(s.v_view_pct)} | "
            f"truncated_text_count={s.truncated_text_count} | element_count={s.element_count} | "
            f"timed_out={s.timed_out} | 耗时={elapsed_ms:.0f} ms | chromium_wake={wake}"
        )

    if args.dump > 0 and result is not None:
        main = _pick_main_area([n for n in result.nodes if not n.is_offscreen], info.rect)
        interesting = [n for n in result.nodes if _is_interesting(n)]
        shown = min(args.dump, len(interesting))
        print(f"值得关注的控件共 {len(interesting)} 个，显示前 {shown} 个：")
        for node in interesting[: args.dump]:
            print("  " + _format_node(node, is_main=node is main))
        if main is None:
            print("  （没有找到带 ScrollPattern 的可见控件：h_view_pct / v_view_pct 为 None）")
    return 0


if __name__ == "__main__":
    raise SystemExit(_cli_main(sys.argv[1:]))
