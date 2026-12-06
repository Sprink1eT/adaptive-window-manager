"""DWM 内容幻影（华丽档，**实验性**）：幻影里是目标窗口真实的实时画面。

做法：
1. 调用方先把真实窗口 ``SetWindowPos`` 到新矩形（结果立即生效，这一步不由本模块负责）；
2. 本模块用 ``DwmRegisterThumbnail`` 把该窗口的画面投到自己的置顶透明窗口上，每帧只改目标矩形
   （``DwmUpdateThumbnailProperties``，由 DWM 合成，几乎不占 CPU，也不触发应用重排）；
3. 动画期间把真实窗口设成 alpha=0 的分层窗口，避免屏幕上同时有“两个窗口”；
4. 到位后恢复 alpha 并拆掉缩略图。

风险（所以放在实验开关后面，由真机原型验证）：把窗口设成分层窗口对 DirectX / Chromium 类应用
可能有副作用，且缩略图是否随 alpha 一起变透明各系统表现不同。任何一步失败都立即恢复原样。
"""

from __future__ import annotations

import ctypes
import sys
from ctypes import wintypes

from PySide6.QtCore import QRect, Qt
from PySide6.QtGui import QPainter, QPaintEvent
from PySide6.QtWidgets import QApplication, QWidget

from wm.types import Rect
from wm.ui import motion
from wm.ui.overlay import overlay_window_flags

_DWM_TNP_RECTDESTINATION = 0x1
_DWM_TNP_OPACITY = 0x4
_DWM_TNP_VISIBLE = 0x8
_DWM_TNP_SOURCECLIENTAREAONLY = 0x10
_GWL_EXSTYLE = -20
_WS_EX_LAYERED = 0x80000
_LWA_ALPHA = 0x2
_MIN_TRAVEL_PX = 6


class _RECT(ctypes.Structure):
    _fields_ = [("left", wintypes.LONG), ("top", wintypes.LONG),
                ("right", wintypes.LONG), ("bottom", wintypes.LONG)]  # fmt: skip


class _THUMB_PROPS(ctypes.Structure):
    _fields_ = [
        ("dwFlags", wintypes.DWORD),
        ("rcDestination", _RECT),
        ("rcSource", _RECT),
        ("opacity", ctypes.c_ubyte),
        ("fVisible", wintypes.BOOL),
        ("fSourceClientAreaOnly", wintypes.BOOL),
    ]


def supported() -> bool:
    return sys.platform == "win32"


class DwmGhost(QWidget):
    """实时画面幻影窗口（单例使用）。``play`` 之前真实窗口必须已经在新矩形。"""

    def __init__(self) -> None:
        super().__init__(None, overlay_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self._thumb = ctypes.c_void_p()
        self._src = 0
        self._hid_src = False
        self._saved_ex = 0
        self._spring: motion.RectSpring | None = None
        self._clock_id: int | None = None
        self._origin = (0, 0)  # 幻影窗口左上角（物理像素）
        self._hold = 0.0
        self.last_error = ""

    @property
    def active(self) -> bool:
        return self._clock_id is not None

    def play(self, hwnd: int, old: Rect, new: Rect, *, hide_source: bool = True) -> bool:
        """播放 ``old → new``（物理像素）；任何失败都返回 ``False`` 并保证真实窗口可见。"""
        if not supported() or not motion.rich_motion():
            return False
        self.stop()
        a = (float(old.x), float(old.y), float(old.x + old.width), float(old.y + old.height))
        b = (float(new.x), float(new.y), float(new.x + new.width), float(new.y + new.height))
        if max(abs(p - q) for p, q in zip(a, b, strict=True)) < _MIN_TRAVEL_PX:
            return False
        try:
            dwm = ctypes.windll.dwmapi  # type: ignore[attr-defined]
            left, top = int(min(a[0], b[0])) - 8, int(min(a[1], b[1])) - 8
            right, bottom = int(max(a[2], b[2])) + 8, int(max(a[3], b[3])) + 8
            self._origin = (left, top)
            dpr = self.devicePixelRatioF() or 1.0
            self.setGeometry(
                QRect(
                    round(left / dpr),
                    round(top / dpr),
                    round((right - left) / dpr),
                    round((bottom - top) / dpr),
                )
            )
            self.show()
            hr = dwm.DwmRegisterThumbnail(
                wintypes.HWND(int(self.winId())), wintypes.HWND(hwnd), ctypes.byref(self._thumb)
            )
            if hr != 0 or not self._thumb:
                self.last_error = f"DwmRegisterThumbnail hr=0x{hr & 0xFFFFFFFF:08X}"
                self.stop()
                return False
            self._src = hwnd
            if hide_source:
                self._hide_source(hwnd)
            self._spring = motion.RectSpring(a, "smooth")
            self._spring.retarget(b, stagger=False)
            self._hold = 0.04
            self._push(a)
            self._clock_id = motion.FrameClock.shared().subscribe(self._on_frame)
            return True
        except Exception as exc:  # noqa: BLE001 - 原型：任何异常都回到“没动画”
            self.last_error = repr(exc)
            self.stop()
            return False

    # -- 真实窗口隐藏 / 恢复 -------------------------------------------------

    def _hide_source(self, hwnd: int) -> None:
        u32 = ctypes.windll.user32  # type: ignore[attr-defined]
        self._saved_ex = u32.GetWindowLongW(hwnd, _GWL_EXSTYLE)
        u32.SetWindowLongW(hwnd, _GWL_EXSTYLE, self._saved_ex | _WS_EX_LAYERED)
        u32.SetLayeredWindowAttributes(hwnd, 0, 0, _LWA_ALPHA)
        self._hid_src = True

    def _restore_source(self) -> None:
        if self._hid_src and self._src:
            u32 = ctypes.windll.user32  # type: ignore[attr-defined]
            if u32.IsWindow(self._src):
                u32.SetLayeredWindowAttributes(self._src, 0, 255, _LWA_ALPHA)
                if not self._saved_ex & _WS_EX_LAYERED:
                    u32.SetWindowLongW(self._src, _GWL_EXSTYLE, self._saved_ex)
                    u32.RedrawWindow(self._src, None, None, 0x0001 | 0x0004 | 0x0080)
        self._hid_src = False

    # -- 帧 ------------------------------------------------------------------

    def _push(self, e: tuple[float, float, float, float]) -> None:
        ox, oy = self._origin
        props = _THUMB_PROPS()
        props.dwFlags = _DWM_TNP_RECTDESTINATION | _DWM_TNP_VISIBLE | _DWM_TNP_OPACITY
        props.rcDestination = _RECT(
            round(e[0]) - ox, round(e[1]) - oy, round(e[2]) - ox, round(e[3]) - oy
        )
        props.opacity = 255
        props.fVisible = True
        ctypes.windll.dwmapi.DwmUpdateThumbnailProperties(self._thumb, ctypes.byref(props))  # type: ignore[attr-defined]

    def _on_frame(self, dt: float) -> None:
        sp = self._spring
        if sp is None or not self._thumb:
            self.stop()
            return
        try:
            self._push(sp.step(dt))
        except Exception:  # noqa: BLE001
            self.stop()
            return
        if sp.at_rest:
            self._hold -= dt
            if self._hold <= 0:
                self.stop()

    def stop(self) -> None:
        if self._clock_id is not None:
            motion.FrameClock.shared().unsubscribe(self._clock_id)
            self._clock_id = None
        self._restore_source()  # 先恢复真实窗口，再拆缩略图，避免中间一帧什么都没有
        if self._thumb and supported():
            ctypes.windll.dwmapi.DwmUnregisterThumbnail(self._thumb)  # type: ignore[attr-defined]
        self._thumb = ctypes.c_void_p()
        self._spring = None
        self._src = 0
        self.hide()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802 - Qt 命名
        del event
        QPainter(self).end()  # 画面全部由 DWM 缩略图合成


_ghost: DwmGhost | None = None


def play_live_ghost(hwnd: int, old: Rect, new: Rect) -> bool:
    """GUI 线程调用：播放实时画面幻影；返回是否成功开始。"""
    global _ghost  # noqa: PLW0603
    if QApplication.instance() is None:
        return False
    if _ghost is None:
        _ghost = DwmGhost()
    return _ghost.play(hwnd, old, new)


__all__ = ["DwmGhost", "play_live_ghost", "supported"]
