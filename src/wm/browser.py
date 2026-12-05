"""浏览器（Edge / Chrome）专用的窗口信息读取。

浏览器的尺寸预设（见 ``wm.sites``）是按“网页视口”定义的，而我们能设置的是整个窗口，
所以需要知道浏览器外壳（标签栏 + 地址栏 + 书签栏 + 左右边框）占了多少像素：

- ``viewport_rect``：找到网页渲染子窗口（类名 ``Chrome_RenderWidgetHostHWND``）的屏幕矩形；
- ``chrome_size``：窗口矩形减去视口矩形，得到外壳宽高（带合理性检查和兜底值）；
- ``read_url``：尽力用 UI Automation 读地址栏网址，用于更准确地识别站点。

Windows 专用的部分（ctypes.windll、uiautomation）都在函数内部延迟导入，模块本身在
Linux 上可以正常导入；选择、换算、规范化等纯逻辑拆成独立函数并有单元测试。
"""

from __future__ import annotations

import logging
import math
import re
import threading
import time
from collections import deque
from collections.abc import Sequence
from typing import Any

from wm.types import Rect

logger = logging.getLogger(__name__)

BROWSER_PROCESSES: frozenset[str] = frozenset({"msedge.exe", "chrome.exe"})

# Chromium 系浏览器用来渲染网页内容的子窗口类名
_RENDER_WIDGET_CLASS = "Chrome_RenderWidgetHostHWND"

# 外壳尺寸的合理范围（96 dpi 像素）。左右边框加起来不会超过 64，标签栏 + 地址栏 + 书签栏
# + 可能的通知条也不会超过 240；超出说明找错了子窗口（例如开着开发者工具或侧边栏）
_MAX_EXTRA_W = 64
_MAX_EXTRA_H = 240
# 兜底值（96 dpi）：Edge/Chrome 默认样式下左右各约 1 px 边框，标签栏 + 地址栏约 88 px
_FALLBACK_EXTRA_W = 2
_FALLBACK_EXTRA_H = 88

# 地址栏识别：Edge 的地址栏 AutomationId 固定为 view_1020；Chrome 没有稳定的 id，只能认名字
_ADDRESS_BAR_AUTOMATION_IDS = frozenset({"view_1020"})
_ADDRESS_BAR_NAMES = ("地址和搜索栏", "address and search bar")
# 地址栏在控件树里大约第 6～10 层；限制深度和节点数，避免遍历整个网页内容
_URL_SEARCH_MAX_DEPTH = 14
_URL_SEARCH_MAX_NODES = 800

# 不需要补 "https://" 的协议：带 "//" 的都算，另外几个常见的无 "//" 协议单独列出
_SCHEME_WITH_SLASHES = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.\-]*://")
_OPAQUE_SCHEMES = ("about:", "data:", "javascript:", "mailto:", "view-source:", "blob:")


def is_browser(process_name: str) -> bool:
    """进程名是否为支持的 Chromium 系浏览器（不区分大小写，忽略首尾空白）。"""
    return process_name.strip().lower() in BROWSER_PROCESSES


# ---------------------------------------------------------------------------
# 视口矩形
# ---------------------------------------------------------------------------


def pick_viewport(children: Sequence[tuple[str, bool, Rect]]) -> Rect | None:
    """从子窗口列表里选出网页视口。

    浏览器里可能有多个渲染窗口：后台标签页（不可见）、开发者工具、侧边栏、弹出小窗等。
    当前网页总是其中面积最大的那个可见窗口。

    Args:
        children: ``(类名, 是否可见, 屏幕矩形)`` 列表。

    Returns:
        面积最大的可见 ``Chrome_RenderWidgetHostHWND`` 的矩形；没有时返回 ``None``。
        面积相同时取先出现的那个。
    """
    best: Rect | None = None
    best_area = 0
    for class_name, visible, rect in children:
        if class_name != _RENDER_WIDGET_CLASS or not visible:
            continue
        area = rect.width * rect.height
        if rect.width > 0 and rect.height > 0 and area > best_area:
            best, best_area = rect, area
    return best


def viewport_rect(hwnd: int) -> Rect | None:
    """读取浏览器窗口中网页视口的屏幕矩形（物理像素）。

    只读窗口管理器的数据（EnumChildWindows / IsWindowVisible / GetWindowRect），
    不会向浏览器进程发消息，所以不会因为浏览器卡住而阻塞。

    Returns:
        视口矩形；不在 Windows 上、窗口已关闭或找不到渲染窗口时返回 ``None``。
    """
    try:
        # 复用 uia / winapi 里已经声明好 64 位安全原型的 user32 封装
        from wm.uia import _get_user32
        from wm.winapi import _get_libs, _get_outer_rect_raw, _rect_from_win32

        user32 = _get_libs().user32
        children: list[tuple[str, bool, Rect]] = []
        for child, class_name in _get_user32().child_windows(hwnd):
            if class_name != _RENDER_WIDGET_CLASS:
                continue  # 只给候选窗口读矩形，少做几次系统调用
            visible = bool(user32.IsWindowVisible(child))
            # 子窗口没有 DWM 阴影边，GetWindowRect 拿到的就是实际屏幕区域
            children.append((class_name, visible, _rect_from_win32(_get_outer_rect_raw(child))))
        return pick_viewport(children)
    except Exception:
        logger.debug("读取浏览器视口失败 hwnd=%s", hwnd, exc_info=True)
        return None


def chrome_size(window: Rect, viewport: Rect | None, dpi: int) -> tuple[int, int]:
    """计算浏览器外壳占用的宽高 ``(extra_w, extra_h)``（物理像素）。

    设置窗口尺寸时用 ``视口目标尺寸 + 外壳尺寸`` 得到窗口尺寸。

    Args:
        window: 窗口可见边框矩形（物理像素）。
        viewport: ``viewport_rect`` 的结果，可为 ``None``。
        dpi: 窗口所在显示器的 DPI，用于把合理范围和兜底值换算成物理像素。

    Returns:
        实测差值在合理范围（``0 <= extra_w <= 64``、``0 <= extra_h <= 240``，按 DPI 缩放）
        内时返回实测值，否则返回兜底值 ``(2, 88 * dpi / 96)``。
    """
    fallback = (_FALLBACK_EXTRA_W, math.floor(_FALLBACK_EXTRA_H * dpi / 96 + 0.5))
    if viewport is None:
        return fallback
    extra_w = window.width - viewport.width
    extra_h = window.height - viewport.height
    if 0 <= extra_w <= _MAX_EXTRA_W * dpi / 96 and 0 <= extra_h <= _MAX_EXTRA_H * dpi / 96:
        return (extra_w, extra_h)
    if 0 <= extra_w <= window.width // 2 and 0 <= extra_h <= window.height // 2:
        # 比常见外壳大，但仍然合理：竖排标签页展开、Copilot 侧栏、停靠的开发者工具。
        # 这时更要相信实测值——用兜底的 2 px 会让网页视口比目标窄几百像素，正好把
        # 网页挤进更窄的一档（审核 S3）
        return (extra_w, extra_h)
    return fallback


# ---------------------------------------------------------------------------
# 地址栏网址（尽力而为）
# ---------------------------------------------------------------------------


def normalize_url(raw: str) -> str | None:
    """把地址栏里显示的文字规范成完整网址。

    Edge/Chrome 默认隐藏 ``https://``（显示 ``bilibili.com/video/...``），这里补回去，
    方便 ``urlsplit`` 解析主机名。

    Returns:
        规范后的网址；空字符串或含空白（用户正在输入搜索词）时返回 ``None``。
    """
    text = raw.strip()
    if not text or any(ch.isspace() for ch in text):
        return None
    if _SCHEME_WITH_SLASHES.match(text) or text.lower().startswith(_OPAQUE_SCHEMES):
        return text
    return "https://" + text


def _is_address_bar(automation_id: str, name: str) -> bool:
    """按 AutomationId / 名称判断一个 Edit 控件是不是地址栏（不区分大小写，名称按包含匹配）。"""
    if automation_id in _ADDRESS_BAR_AUTOMATION_IDS:
        return True
    lowered = name.casefold()
    return any(candidate in lowered for candidate in _ADDRESS_BAR_NAMES)


def _find_address_bar_value(auto: Any, hwnd: int, deadline: float) -> str | None:
    """在浏览器顶层窗口的控件树里广度优先找地址栏，读出它的值。只在 Windows 上运行。"""
    root = auto.ControlFromHandle(hwnd)
    if root is None:
        return None
    edit_type = auto.ControlType.EditControl
    document_type = auto.ControlType.DocumentControl
    queue: deque[tuple[Any, int]] = deque([(root, 0)])
    visited = 0
    while queue and visited < _URL_SEARCH_MAX_NODES and time.monotonic() < deadline:
        ctrl, depth = queue.popleft()
        visited += 1
        control_type = ctrl.ControlType
        if control_type == edit_type and _is_address_bar(
            str(ctrl.AutomationId or ""), str(ctrl.Name or "")
        ):
            return str(ctrl.GetValuePattern().Value)
        # 网页内容（Document）下面可能有成千上万个节点，地址栏不在里面，直接跳过
        if control_type == document_type or depth >= _URL_SEARCH_MAX_DEPTH:
            continue
        for child in ctrl.GetChildren():
            queue.append((child, depth + 1))
    return None


def read_url(hwnd: int, timeout_s: float = 0.3) -> str | None:
    """尽力读取浏览器当前标签页的网址。

    这是**尽力而为**的功能：依赖 Edge/Chrome 的界面结构（地址栏的 AutomationId / 名称），
    浏览器改版、语言不同、地址栏正在编辑或 UIA 无响应时都会读不到，调用方必须能接受
    ``None``（退回按标题识别站点）。它依赖真实的 Windows 窗口，无法在 Linux 上测试；
    能测的纯逻辑在 ``normalize_url`` 和 ``_is_address_bar`` 里。

    为什么开线程：UIA 调用会跨进程等浏览器响应，浏览器卡住时可能等很久。这里把读取放进
    守护线程，调用方最多等 ``timeout_s`` 秒；超时后线程被放弃（守护线程不会拖住进程退出），
    线程内部也会在截止时间后停止遍历。

    Args:
        hwnd: 浏览器顶层窗口句柄。
        timeout_s: 最长等待时间，单位：秒。

    Returns:
        规范化后的网址（见 ``normalize_url``）；任何失败或超时都返回 ``None``。
    """
    result: list[str | None] = [None]
    deadline = time.monotonic() + max(0.0, timeout_s)

    def _worker() -> None:
        try:
            # 复用 wm.uia 的初始化：在锁里导入 uiautomation、关闭它的文件日志，并以
            # 本线程初始化 COM。不用 UIAutomationInitializerInThread，因为它退出时会
            # CoUninitialize；如果全局 IUIAutomation 单例恰好是在本线程创建的，
            # 反初始化后其他线程再用就可能崩溃（详见 wm.uia 模块说明）。
            from wm.uia import _get_uia, _uia_available

            if not _uia_available():
                return
            auto = _get_uia()
            raw = _find_address_bar_value(auto, hwnd, deadline)
            result[0] = normalize_url(raw) if raw is not None else None
        except Exception:
            logger.debug("读取浏览器地址栏失败 hwnd=%s", hwnd, exc_info=True)

    thread = threading.Thread(target=_worker, name="wm-browser-url", daemon=True)
    thread.start()
    thread.join(max(0.0, timeout_s))
    if thread.is_alive():
        logger.debug("读取浏览器地址栏超时 hwnd=%s timeout=%.2fs", hwnd, timeout_s)
        return None
    return result[0]
