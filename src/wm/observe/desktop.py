"""Win32 桌面状态适配层：把真实窗口列表变成 ``DesktopState``。

只在调用时才导入 ``wm.winapi``（它在非 Windows 上无法导入）。
窗口标题只用来算 ``app_id``（浏览器按站点区分），不进入 ``DesktopState``，更不会入库。
"""

from __future__ import annotations

import logging

from wm.observe.stability import DesktopState, DesktopWindow

logger = logging.getLogger(__name__)


def collect_desktop_state() -> DesktopState | None:
    """采集前台所在显示器上的可见窗口（Z 序由上到下）；失败或没有窗口返回 ``None``。

    只取与前台窗口同一显示器的窗口：快照按这块屏的工作区归一化，跨屏混在一起没有意义。
    """
    from wm import winapi
    from wm.arrange.runner import is_fullscreen_window
    from wm.classify import compute_app_id

    try:
        wins = winapi.list_visible_windows()  # EnumWindows 的顺序即 Z 序（最上层在前）
        if not wins:
            return None
        fg = winapi.get_foreground_window()
        anchor = next((w for w in wins if fg is not None and w.hwnd == fg.hwnd), wins[0])
        monitor = anchor.monitor
        out = []
        for w in wins:
            if w.monitor.handle != monitor.handle:
                continue
            maximized = winapi.is_window_maximized(w.hwnd)
            out.append(
                DesktopWindow(
                    hwnd=w.hwnd,
                    app_id=compute_app_id(w),
                    rect=w.rect,
                    maximized=maximized,
                    fullscreen=is_fullscreen_window(w, is_maximized=maximized),
                    minimized=winapi.is_window_minimized(w.hwnd),
                )
            )
        return DesktopState(
            windows=tuple(out),
            work_area=monitor.work_area,
            resolution=monitor.resolution,
            dpi=monitor.dpi,
            foreground_app=compute_app_id(fg) if fg is not None else None,
        )
    except Exception:
        logger.exception("采集桌面状态失败（忽略）")
        return None
