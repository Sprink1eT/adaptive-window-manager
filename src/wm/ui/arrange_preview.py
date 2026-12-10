"""能力 B 排布预览：按 ``Ctrl+Alt+L`` 后在屏幕上用半透明浮层展示求解器给出的候选排布。

数据来源只有一处：``wm.arrange`` 的求解结果（``ArrangePlan`` / ``LayoutCandidate`` /
``WindowPlacement``）。本模块**只读**这些结果，不重算几何、不改求解逻辑；窗口的应用名和
“未测量”标记来自求解时的窗口输入（``ArrangeWindowInput``）。

界面约束（和探测浮层、结果卡片一致，否则会干扰用户正在用的窗口）：

1. **不抢焦点**：``WindowDoesNotAcceptFocus``（Win32 ``WS_EX_NOACTIVATE``）+
   ``WA_ShowWithoutActivating`` + 控件全部 ``NoFocus``。目标窗口保持前台。
2. **不进任务栏**：``Qt.Tool``。
3. **幽灵框鼠标穿透**：``WindowTransparentForInput``，点击直接落到下面的窗口上。

按键怎么在不抢焦点的前提下收到：浮层没有键盘焦点，所以预览期间用 Win32 ``RegisterHotKey``
临时注册单键热键（和探测 / 微调期间注册 Esc、方向键是同一套做法），收到 ``WM_HOTKEY`` 后
走 ``handle_key``；预览一结束立刻注销。注册 / 注销通过 ``KeyGrabber`` 协议注入，默认实现是
``wm.hotkey.HotkeyManager``，测试里换成假实现，避免单元测试真的抢走全局按键。

键位：``Tab`` / ``Shift+Tab`` 切候选，``Enter`` 应用，``Esc`` 取消，方向键选窗口，
``P`` 设为主角，``X`` 排除，``L`` 锁定，``?`` 展开“为什么这样排”。

视觉全部来自 ``wm.ui.tokens`` 与当前 ``Theme``：幽灵框用 ``accent.selection`` 填充、
``accent.fill`` 描边，选中项加 ``SIZE["focus_stroke"]`` 粗的 ``accent.text`` 焦点环；
底部提示面板是 Mica 浮层（``FluentWindow``），圆角、间距、字号都取令牌，没有颜色字面量。
"""

from __future__ import annotations

import inspect
import logging
from collections.abc import Callable
from dataclasses import replace

from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    LayoutCandidate,
    WindowRole,
)
from wm.ui import _arrange_preview_common as _common
from wm.ui import _arrange_preview_gallery as _gallery
from wm.ui._arrange_preview_common import (
    CANDIDATE_BADGE,
    COST_LABELS,
    DIM_ALPHA,
    GHOST_RADIUS,
    KEY_HINTS,
    ROLE_LABELS,
    UNMEASURED_LABEL,
    GhostBox,
    KeyGrabber,
    app_display_name,
    app_qualifier,
    build_boxes,
    default_selection,
    hud_window_flags,
    key_action,
    neighbor_index,
    preview_window_flags,
)
from wm.ui._arrange_preview_gallery import (
    demo_plan,
    preview_canvas,
)
from wm.ui._arrange_preview_overlay import ArrangePreviewOverlay
from wm.ui._arrange_preview_panel import _HudPanel as _HudPanel
from wm.ui.widgets import KeyCaps as KeyCaps

# 保留原模块的直接导入路径，不影响已有调用方。
APPLY_LABEL = _common.APPLY_LABEL
CANCEL_LABEL = _common.CANCEL_LABEL
FOCUS_RING = _common.FOCUS_RING
GHOST_STROKE = _common.GHOST_STROKE
HINT_COLUMNS = _common.HINT_COLUMNS
HUD_CONTENT_WIDTH = _common.HUD_CONTENT_WIDTH
HUD_MAX_WIDTH = _common.HUD_MAX_WIDTH
LABEL_INSET = _common.LABEL_INSET
RELAX_LABEL = _common.RELAX_LABEL
SELECTED_LABEL = _common.SELECTED_LABEL
STACK_INSET = _common.STACK_INSET
TITLE = _common.TITLE
TOTAL_COST_LABEL = _common.TOTAL_COST_LABEL
UNPLACED_LABEL = _common.UNPLACED_LABEL
WHY_COLUMNS = _common.WHY_COLUMNS
_center = _common._center
_font = _common._font
DEMO_SCENARIO = _gallery.DEMO_SCENARIO
_mark_unmeasured = _gallery._mark_unmeasured
_PreviewCanvas = _gallery._PreviewCanvas

logger = logging.getLogger(__name__)


# --------------------------------------------------------------------------- 浮层


__all__ = [
    "CANDIDATE_BADGE",
    "COST_LABELS",
    "DIM_ALPHA",
    "GHOST_RADIUS",
    "KEY_HINTS",
    "ROLE_LABELS",
    "UNMEASURED_LABEL",
    "ArrangePreviewOverlay",
    "GhostBox",
    "KeyGrabber",
    "app_display_name",
    "app_qualifier",
    "build_boxes",
    "default_selection",
    "demo_plan",
    "hud_window_flags",
    "key_action",
    "neighbor_index",
    "preview_canvas",
    "preview_window_flags",
]


# ---------------------------------------------------------------------------
# 接入点：供 ``wm.arrange.runner`` 的 ``preview_handler`` 使用
# ---------------------------------------------------------------------------

_ACTIVE_OVERLAY: ArrangePreviewOverlay | None = None


def with_primary(request: ArrangeRequest, hwnd: int) -> ArrangeRequest | None:
    """把 ``hwnd`` 设为主角：原主角降为伴随窗口，其余角色不动；无需改动时返回 ``None``。

    排除 / 锁定的窗口不参与角色调整（它们是障碍物，不是候选主角）。
    """
    target = next((w for w in request.windows if w.hwnd == hwnd), None)
    if target is None or target.pinned or target.role in (WindowRole.PRIMARY, WindowRole.EXCLUDED):
        return None
    windows = tuple(
        replace(w, role=WindowRole.PRIMARY)
        if w.hwnd == hwnd
        else replace(w, role=WindowRole.COMPANION)
        if w.role is WindowRole.PRIMARY
        else w
        for w in request.windows
    )
    return replace(request, windows=windows)


def show_arrange_preview(
    plan: ArrangePlan,
    request: ArrangeRequest,
    on_confirm: Callable[[LayoutCandidate], None],
    on_cancel: Callable[[], None],
    *,
    hotkeys: KeyGrabber | None = None,
) -> ArrangePreviewOverlay:
    """显示排布预览浮层；用户按 Enter 时用选中的候选回调 ``on_confirm``，Esc 回调 ``on_cancel``。

    同一时间只保留一个浮层：再次调用会先关闭上一个（视为取消，不回调）。
    ``hotkeys`` 传应用共用的 ``HotkeyManager``，预览期间 Tab/Enter/Esc 才能在不抢焦点时生效。

    点卡片或按 ``P`` 把窗口设为主角：用同一份请求（只改角色）重新求解，再刷新浮层；
    之后 Enter 应用的是新方案里的候选。
    """
    global _ACTIVE_OVERLAY
    if _ACTIVE_OVERLAY is not None:
        _ACTIVE_OVERLAY.hide_preview()
        _ACTIVE_OVERLAY.deleteLater()
    overlay = ArrangePreviewOverlay(hotkeys=hotkeys)
    current_request, current_plan = request, plan  # 重新求解后整体替换

    def _accepted(index: int) -> None:
        if 0 <= index < len(current_plan.candidates):
            candidate = overlay.accepted_candidate
            if candidate is not None:
                original = current_plan.candidates[index]
                try:
                    inspect.signature(on_confirm).bind(candidate, original=original)
                except (TypeError, ValueError):
                    on_confirm(candidate)
                else:
                    on_confirm(candidate, original=original)  # type: ignore[call-arg]

    def _role_requested(hwnd: int, role: WindowRole) -> None:
        nonlocal current_request, current_plan
        if role is not WindowRole.PRIMARY:
            return
        updated = with_primary(current_request, hwnd)
        if updated is None:
            return
        from wm.arrange.search import solve

        new_plan = solve(updated)
        if not new_plan.candidates:
            logger.info("设为主角后求解没有候选，保持原方案")
            return
        current_request, current_plan = updated, new_plan
        overlay.show_plan(new_plan, updated.windows, updated.work_area)

    overlay.accepted.connect(_accepted)
    overlay.cancelled.connect(on_cancel)
    overlay.role_change_requested.connect(_role_requested)
    _ACTIVE_OVERLAY = overlay
    overlay.show_plan(plan, request.windows, request.work_area)
    return overlay
