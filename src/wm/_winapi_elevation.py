"""进程提权（管理员权限）检测。

排布要移动别的窗口，而 UIPI 不允许低完整性进程操作高完整性窗口；
提前识别出这类窗口，才能把它们当作障碍物而不是“可移动窗口”。
"""

from __future__ import annotations

import ctypes
from ctypes import wintypes
from functools import cache

from wm._winapi_native import _PROCESS_QUERY_LIMITED_INFORMATION
from wm._winapi_query import _get_window_pid

_TOKEN_QUERY = 0x0008
_TOKEN_ELEVATION_CLASS = 20  # TokenElevation


class _TOKEN_ELEVATION(ctypes.Structure):
    _fields_ = (("TokenIsElevated", wintypes.DWORD),)


_FUNCS: tuple[ctypes.WinDLL, ctypes.WinDLL] | None = None


def _libs() -> tuple[ctypes.WinDLL, ctypes.WinDLL]:
    """延迟加载并声明 64 位安全的函数原型（句柄默认按 int 截断会出错）。"""
    global _FUNCS
    if _FUNCS is None:
        k32 = ctypes.WinDLL("kernel32", use_last_error=True)
        adv = ctypes.WinDLL("advapi32", use_last_error=True)
        k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        k32.OpenProcess.restype = wintypes.HANDLE
        k32.GetCurrentProcess.restype = wintypes.HANDLE
        k32.CloseHandle.argtypes = [wintypes.HANDLE]
        k32.CloseHandle.restype = wintypes.BOOL
        adv.OpenProcessToken.argtypes = [
            wintypes.HANDLE,
            wintypes.DWORD,
            ctypes.POINTER(wintypes.HANDLE),
        ]
        adv.OpenProcessToken.restype = wintypes.BOOL
        adv.GetTokenInformation.argtypes = [
            wintypes.HANDLE,
            ctypes.c_int,
            ctypes.c_void_p,
            wintypes.DWORD,
            ctypes.POINTER(wintypes.DWORD),
        ]
        adv.GetTokenInformation.restype = wintypes.BOOL
        _FUNCS = (k32, adv)
    return _FUNCS


def _token_is_elevated(process: int) -> bool | None:
    """读取进程令牌的提权标志；任何一步失败返回 ``None``。"""
    k32, adv = _libs()
    token = wintypes.HANDLE()
    if not adv.OpenProcessToken(process, _TOKEN_QUERY, ctypes.byref(token)):
        return None
    try:
        info = _TOKEN_ELEVATION()
        returned = wintypes.DWORD(0)
        ok = adv.GetTokenInformation(
            token,
            _TOKEN_ELEVATION_CLASS,
            ctypes.byref(info),
            ctypes.sizeof(info),
            ctypes.byref(returned),
        )
        return bool(info.TokenIsElevated) if ok else None
    finally:
        k32.CloseHandle(token)


@cache
def is_self_elevated() -> bool:
    """本进程自己是否已提权（进程生命周期内不变，故缓存）；查不到按未提权处理（后续同级判断更保守）。"""
    k32, _ = _libs()
    return bool(_token_is_elevated(k32.GetCurrentProcess()))


def is_process_elevated(pid: int, *, self_elevated: bool | None = None) -> bool:
    """目标进程相对本进程是否“更高权限”，即我们无法移动它的窗口。

    - 本进程已提权：同级可以互相移动，返回 ``False``。
    - 打不开进程或读不到令牌：拿不到信息时保守处理，当作提权（障碍物），
      宁可少移动一个窗口，也不让它进入预览后在应用时被 UIPI 拒绝。
    """
    if self_elevated is None:
        self_elevated = is_self_elevated()
    if self_elevated:
        return False
    if pid <= 0:
        return True
    k32, _ = _libs()
    handle = k32.OpenProcess(_PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not handle:
        return True
    try:
        elevated = _token_is_elevated(handle)
    finally:
        k32.CloseHandle(handle)
    return True if elevated is None else elevated


def is_window_elevated(hwnd: int) -> bool:
    """窗口所属进程是否比本进程权限更高（见 ``is_process_elevated``）。"""
    return is_process_elevated(_get_window_pid(hwnd))
