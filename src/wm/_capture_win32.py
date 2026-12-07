"""PrintWindow 抓帧与负责其资源生命周期的 GDI 绑定。"""

from __future__ import annotations

import ctypes
from collections.abc import Callable
from ctypes import wintypes
from typing import TYPE_CHECKING, Any

import numpy as np

from wm._capture_image import crop_to_visible

if TYPE_CHECKING:
    from wm._capture_image import ImageU8
    from wm.types import Rect


# PrintWindow 标志：让 DWM 把 DirectComposition / GPU 绘制的内容也渲染进来（Win8.1+）
_PW_RENDERFULLCONTENT = 2

# GDI 常量
_BI_RGB = 0
_DIB_RGB_COLORS = 0

# RedrawWindow 标志：使窗口（含非客户区与子窗口）失效，促使应用重绘一帧
_RDW_INVALIDATE = 0x0001
_RDW_ALLCHILDREN = 0x0080
_RDW_FRAME = 0x0400


class _BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD),
        ("biWidth", wintypes.LONG),
        ("biHeight", wintypes.LONG),
        ("biPlanes", wintypes.WORD),
        ("biBitCount", wintypes.WORD),
        ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD),
        ("biXPelsPerMeter", wintypes.LONG),
        ("biYPelsPerMeter", wintypes.LONG),
        ("biClrUsed", wintypes.DWORD),
        ("biClrImportant", wintypes.DWORD),
    ]


class _BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", _BITMAPINFOHEADER), ("bmiColors", wintypes.DWORD * 1)]


class _GdiLibs:
    """本模块专用的 user32 / gdi32 实例。

    单独创建 ``WinDLL`` 实例来声明函数原型，避免改动 ``wm.winapi`` 中共享实例的
    argtypes；显式声明句柄类型可防止 64 位句柄被截断成 32 位 int。
    """

    def __init__(self) -> None:
        win_dll: Any = getattr(ctypes, "WinDLL")  # noqa: B009 - Linux 上 ctypes 没有 WinDLL
        self.user32: Any = win_dll("user32", use_last_error=True)
        self.gdi32: Any = win_dll("gdi32", use_last_error=True)
        u32, g32 = self.user32, self.gdi32

        u32.GetDC.argtypes = [wintypes.HWND]
        u32.GetDC.restype = wintypes.HDC
        u32.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
        u32.ReleaseDC.restype = ctypes.c_int
        u32.PrintWindow.argtypes = [wintypes.HWND, wintypes.HDC, wintypes.UINT]
        u32.PrintWindow.restype = wintypes.BOOL
        u32.RedrawWindow.argtypes = [wintypes.HWND, ctypes.c_void_p, wintypes.HANDLE, wintypes.UINT]
        u32.RedrawWindow.restype = wintypes.BOOL
        u32.IsHungAppWindow.argtypes = [wintypes.HWND]
        u32.IsHungAppWindow.restype = wintypes.BOOL

        g32.CreateCompatibleDC.argtypes = [wintypes.HDC]
        g32.CreateCompatibleDC.restype = wintypes.HDC
        g32.DeleteDC.argtypes = [wintypes.HDC]
        g32.DeleteDC.restype = wintypes.BOOL
        g32.CreateDIBSection.argtypes = [
            wintypes.HDC,
            ctypes.POINTER(_BITMAPINFO),
            wintypes.UINT,
            ctypes.POINTER(ctypes.c_void_p),
            wintypes.HANDLE,
            wintypes.DWORD,
        ]
        g32.CreateDIBSection.restype = wintypes.HBITMAP
        g32.SelectObject.argtypes = [wintypes.HDC, wintypes.HGDIOBJ]
        g32.SelectObject.restype = wintypes.HGDIOBJ
        g32.DeleteObject.argtypes = [wintypes.HGDIOBJ]
        g32.DeleteObject.restype = wintypes.BOOL
        g32.GdiFlush.argtypes = []
        g32.GdiFlush.restype = wintypes.BOOL


def _capture_printwindow(
    hwnd: int,
    get_gdi: Callable[[], _GdiLibs],
    get_window_rects: Callable[[int], tuple[Rect, Rect]],
) -> ImageU8:
    """用 ``PrintWindow(PW_RENDERFULLCONTENT)`` 把窗口画到内存位图里再裁剪。

    步骤：创建与屏幕兼容的内存 DC → 创建 32 位自顶向下的 DIB（像素直接可读）→
    选入 DC → 让窗口把自己画进来 → 复制并裁剪 → 在 finally 中按创建的逆序释放所有 GDI 句柄
    （GDI 句柄是进程级有限资源，泄漏多了整个程序会画不出东西）。

    Raises:
        CaptureError: 窗口无响应、尺寸无效或 GDI / PrintWindow 调用失败。
    """
    from wm.capture import CaptureError

    gdi = get_gdi()
    u32, g32 = gdi.user32, gdi.gdi32
    # PrintWindow 本质上是给目标窗口发 WM_PRINT 并等它画完；窗口“未响应”时会一直卡住，
    # 所以先用 IsHungAppWindow（系统判定“5 秒没处理消息”）挡掉
    if u32.IsHungAppWindow(hwnd):
        raise CaptureError(f"窗口无响应，跳过 PrintWindow (hwnd=0x{hwnd:X})")
    outer, visible = get_window_rects(hwnd)
    width, height = outer.width, outer.height
    if width <= 0 or height <= 0:
        raise CaptureError(f"窗口尺寸无效 {width}x{height} (hwnd=0x{hwnd:X})")

    screen_dc = mem_dc = bitmap = old_obj = None
    try:
        screen_dc = u32.GetDC(None)
        if not screen_dc:
            raise CaptureError("GetDC 失败")
        mem_dc = g32.CreateCompatibleDC(screen_dc)
        if not mem_dc:
            raise CaptureError("CreateCompatibleDC 失败")

        bmi = _BITMAPINFO()
        bmi.bmiHeader.biSize = ctypes.sizeof(_BITMAPINFOHEADER)
        bmi.bmiHeader.biWidth = width
        bmi.bmiHeader.biHeight = -height  # 负数 = 自顶向下，第 0 行就是图像顶部
        bmi.bmiHeader.biPlanes = 1
        bmi.bmiHeader.biBitCount = 32  # BGRA，每行天然 4 字节对齐，无需处理行填充
        bmi.bmiHeader.biCompression = _BI_RGB
        bits = ctypes.c_void_p()
        bitmap = g32.CreateDIBSection(
            mem_dc, ctypes.byref(bmi), _DIB_RGB_COLORS, ctypes.byref(bits), None, 0
        )
        if not bitmap or not bits.value:
            raise CaptureError("CreateDIBSection 失败")
        old_obj = g32.SelectObject(mem_dc, bitmap)

        if not u32.PrintWindow(hwnd, mem_dc, _PW_RENDERFULLCONTENT):
            err = getattr(ctypes, "get_last_error")()  # noqa: B009 - 仅 Windows 有此函数
            raise CaptureError(f"PrintWindow 失败 (hwnd=0x{hwnd:X}, err={err})")
        g32.GdiFlush()  # 确保 GDI 批处理的绘制已真正写入位图内存

        buffer = (ctypes.c_ubyte * (width * height * 4)).from_address(bits.value)
        bgra = np.frombuffer(buffer, dtype=np.uint8).reshape(height, width, 4)
        # crop_to_visible 会复制数据，之后释放位图是安全的
        return crop_to_visible(bgra, outer, visible)
    finally:
        if old_obj and mem_dc:
            g32.SelectObject(mem_dc, old_obj)
        if bitmap:
            g32.DeleteObject(bitmap)
        if mem_dc:
            g32.DeleteDC(mem_dc)
        if screen_dc:
            u32.ReleaseDC(None, screen_dc)
