"""Windows 下读取和遍历 UIA 控件，并按需唤醒 Chromium 无障碍树。"""

from __future__ import annotations

import functools
import importlib
import logging
import threading
import time
from collections import deque
from collections.abc import Callable, Sequence
from types import ModuleType
from typing import Any

from wm._uia_signals import (
    _CT_SCROLLBAR,
    _HWND_BACKED_TYPES,
    _NO_DESCEND_TYPES,
    _ORIENTATION_NONE,
    NodeInfo,
)
from wm._uia_worker import _Collector
from wm.types import Rect

logger = logging.getLogger("wm.uia")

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
# IAccessible 接口 IID，用于把 WM_GETOBJECT 返回的 LRESULT 换回对象并立即释放
_IID_IACCESSIBLE = "{618736E0-3C3D-11CF-810C-00AA00389B71}"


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
    hwnd: int,
    collector: _Collector,
    max_depth: int,
    *,
    wake_chromium: bool,
    get_uia: Callable[[], ModuleType],
    get_user32: Callable[[], _User32],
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
    auto = get_uia()

    render_hwnds: list[int] = []
    try:
        api = get_user32()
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
