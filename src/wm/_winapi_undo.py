"""窗口尺寸、位置与显示状态的内存撤销栈。"""

from __future__ import annotations

import ctypes
import logging
import threading
from collections import deque
from typing import TYPE_CHECKING

from wm._winapi_native import (
    _DEFAULT_UNDO_MAX_STEPS,
    _ERROR_ACCESS_DENIED,
    _SW_SHOWMAXIMIZED,
    _SW_SHOWMINIMIZED,
    _SW_SHOWNORMAL,
    WindowAccessDenied,
)

# ShowWindow 的“按普通态显示但不激活”，撤销时不抢前台焦点。
_SW_SHOWNOACTIVATE = 4

if TYPE_CHECKING:
    from wm._winapi_native import _PlacementData
    from wm.types import Rect, WindowInfo

logger = logging.getLogger(__name__)


class _UndoGroup(list["_WindowSnapshot"]):
    def __init__(self, snapshots: list[_WindowSnapshot], order: int) -> None:
        super().__init__(snapshots)
        self.order = order


class UndoRestoreError(ExceptionGroup):
    """整组已逐窗尝试，异常携带所有未能恢复的窗口。

    它不是 ``OSError`` 子类，调用方的异常边界需要显式捕获它；``str()`` 带上每个
    子异常，日志里能直接看到是哪个窗口、为什么失败。
    """

    restoration_attempted = True

    def __str__(self) -> str:
        details = "; ".join(str(exc) for exc in self.exceptions)
        return f"{self.message}: {details}"


class _WindowSnapshot:
    """撤销栈内部保存的单个窗口状态快照。"""

    __slots__ = ("hwnd", "rect", "show_cmd", "placement")

    def __init__(
        self,
        hwnd: int,
        rect: Rect,
        show_cmd: int,
        placement: _PlacementData | None,
    ) -> None:
        self.hwnd = hwnd
        self.rect = rect
        self.show_cmd = show_cmd
        self.placement = placement


class UndoStack:
    """窗口位置与尺寸操作的内存撤销栈（默认最多保留 20 步）。

    作为撤销安全网，任何移动、缩放或自动探测开始前都应将受影响窗口压栈。
    由于 ``WindowInfo`` 不包含窗口显示状态字段，压栈时会主动调用
    ``GetWindowPlacement`` 记录 ``showCmd``（普通/最大化/最小化）与
    ``rcNormalPosition``，还原时先恢复显示状态，再更新普通态尺寸。
    """

    def __init__(self, max_steps: int = _DEFAULT_UNDO_MAX_STEPS) -> None:
        if max_steps <= 0:
            raise ValueError(f"撤销栈容量必须大于 0，收到: {max_steps}")
        self._stack: deque[list[_WindowSnapshot]] = deque(maxlen=max_steps)
        self._lock = threading.RLock()
        self._next_order = 0

    def __len__(self) -> int:
        """返回当前撤销栈中已保存的操作步数。"""
        return len(self._stack)

    def push(self, windows: list[WindowInfo]) -> object | None:
        """将一批受影响窗口的当前状态压入撤销栈。

        Args:
            windows: 即将被修改的窗口快照列表（含句柄与原始可见边框，单位：物理像素）。

        Returns:
            撤销组身份令牌；空输入返回 None。
        """
        from wm.winapi import _get_window_placement

        if not windows:
            return None
        snapshots: list[_WindowSnapshot] = []
        for win in windows:
            placement = _get_window_placement(win.hwnd)
            show_cmd = placement.show_cmd if placement is not None else _SW_SHOWNORMAL
            snapshots.append(
                _WindowSnapshot(
                    hwnd=win.hwnd,
                    rect=win.rect,
                    show_cmd=show_cmd,
                    placement=placement,
                )
            )
        with self._lock:
            self._next_order += 1
            group = _UndoGroup(snapshots, self._next_order)
            self._stack.append(group)
            return group

    def append_to_group(self, window: WindowInfo, token: object) -> None:
        """在窗口变动前追加快照；组已被替换时拒绝写入。"""
        from wm.winapi import _get_window_placement

        placement = _get_window_placement(window.hwnd)
        show_cmd = placement.show_cmd if placement is not None else _SW_SHOWNORMAL
        with self._lock:
            self._check_group(token)
            if all(s.hwnd != window.hwnd for s in self._stack[-1]):
                self._stack[-1].append(
                    _WindowSnapshot(window.hwnd, window.rect, show_cmd, placement)
                )

    def _check_group(self, token: object) -> None:
        if not self._stack or self._stack[-1] is not token:
            raise RuntimeError("撤销组已不存在或不再位于栈顶")

    def discard_group(self, token: object) -> bool:
        with self._lock:
            self._check_group(token)
            self._stack.pop()
            return True

    def pop_group(self, token: object) -> bool:
        with self._lock:
            self._check_group(token)
            snapshots = self._stack.pop()
            self._restore_group(snapshots)
        return True

    def restore_group_snapshot(self, token: object) -> None:
        """恢复保留的原始快照，不读取或弹出其他撤销组。"""
        if not isinstance(token, list) or not all(isinstance(s, _WindowSnapshot) for s in token):
            raise ValueError("无效的撤销组令牌")
        with self._lock:
            self._restore_group(token)
            for index, group in enumerate(self._stack):
                if group is token:
                    del self._stack[index]
                    break

    def restore_group_windows(self, token: object, hwnds: set[int]) -> None:
        with self._lock:
            self._check_group(token)
            assert isinstance(token, _UndoGroup)
            self._restore_group(token, hwnds)
            token[:] = [snap for snap in token if snap.hwnd not in hwnds]

    def retain_group(self, token: object, hwnds: set[int]) -> None:
        with self._lock:
            self._check_group(token)
            self._stack[-1][:] = [s for s in self._stack[-1] if s.hwnd in hwnds]

    def discard_last(self) -> bool:
        """丢弃栈顶记录而不还原窗口（用于“压栈后发现什么都没动”的空操作）。

        Returns:
            栈非空并成功丢弃返回 ``True``，否则 ``False``。
        """
        with self._lock:
            if not self._stack:
                return False
            self._stack.pop()
            return True

    def pop_and_restore(self) -> bool:
        """弹出栈顶记录并依次恢复对应窗口的原始位置、尺寸与显示状态。

        已关闭的窗口会被安全跳过；先恢复显示状态，再更新普通态尺寸。

        Returns:
            若撤销栈非空并完成本次出栈恢复返回 ``True``；若撤销栈为空则返回 ``False``。
        """
        with self._lock:
            if not self._stack:
                return False
            snapshots = self._stack.pop()
            self._restore_group(snapshots)
        return True

    def _restore_group(
        self, snapshots: list[_WindowSnapshot], hwnds: set[int] | None = None
    ) -> None:
        from wm.winapi import _get_libs

        libs = _get_libs()
        errors: list[Exception] = []
        for snap in snapshots:
            if (
                (hwnds is not None and snap.hwnd not in hwnds)
                or not snap.hwnd
                or not libs.user32.IsWindow(snap.hwnd)
            ):
                continue
            if isinstance(snapshots, _UndoGroup) and any(
                isinstance(group, _UndoGroup)
                and group.order > snapshots.order
                and any(new.hwnd == snap.hwnd for new in group)
                for group in self._stack
            ):
                logger.warning("窗口 %s 属于更新的撤销组，跳过恢复", snap.hwnd)
                continue
            try:
                self._restore_snapshot(snap)
            except Exception as exc:  # noqa: BLE001 - 其他窗口仍需恢复
                errors.append(RuntimeError(f"窗口 {snap.hwnd} 恢复失败: {exc}"))
        if errors:
            raise UndoRestoreError("撤销窗口失败", errors)

    def discard_top(self) -> bool:
        """只弹出栈顶记录、不还原任何窗口。

        用于“窗口已经被别人还原过”的场景：例如自动探测被取消或失败时，Prober 已在
        ``finally`` 里把窗口恢复到探测前状态；此时再 ``pop_and_restore`` 会对最大化窗口
        再执行一次“先还原普通尺寸、再最大化”，造成一次可见的闪烁。

        Returns:
            撤销栈非空并已丢弃栈顶记录返回 ``True``；撤销栈为空返回 ``False``。
        """
        return self.discard_last()

    def _restore_snapshot(self, snap: _WindowSnapshot) -> None:
        """恢复单个窗口快照对应的尺寸与显示状态。

        显示状态没变就不调用 ``ShowWindow``：它带激活语义，撤销一个普通态窗口不该
        抢走前台焦点。需要从最大化/最小化回到普通态时用 ``SW_SHOWNOACTIVATE``。
        """
        from wm.winapi import _get_window_placement, set_window_rect

        current = _get_window_placement(snap.hwnd)
        if current is None or current.show_cmd != snap.show_cmd:
            self._show_window(snap)
        if snap.show_cmd in (_SW_SHOWMAXIMIZED, _SW_SHOWMINIMIZED):
            self._set_placement_keep_state(snap)
            return
        set_window_rect(snap.hwnd, snap.rect)

    @staticmethod
    def _show_window(snap: _WindowSnapshot) -> None:
        from wm.winapi import _get_libs

        cmd = _SW_SHOWNOACTIVATE if snap.show_cmd == _SW_SHOWNORMAL else snap.show_cmd
        ctypes.set_last_error(0)
        prev_visible = _get_libs().user32.ShowWindow(snap.hwnd, cmd)
        err = ctypes.get_last_error()
        if not prev_visible and err == _ERROR_ACCESS_DENIED:
            raise WindowAccessDenied(snap.hwnd, "恢复窗口显示状态失败（可能为管理员提权窗口）")

    @staticmethod
    def _set_placement_keep_state(snap: _WindowSnapshot) -> None:
        """保持 showCmd，只更新保存的普通态位置，避免普通态操作取消最大化。"""
        from ctypes import wintypes

        from wm.winapi import _WINDOWPLACEMENT, _get_libs

        data = snap.placement
        if data is None:
            raise RuntimeError("窗口缺少普通态位置快照")
        placement = _WINDOWPLACEMENT()
        placement.length = ctypes.sizeof(_WINDOWPLACEMENT)
        placement.flags = data.flags
        placement.showCmd = snap.show_cmd
        placement.ptMinPosition = wintypes.POINT(*data.min_pos)
        placement.ptMaxPosition = wintypes.POINT(*data.max_pos)
        placement.rcNormalPosition = wintypes.RECT(*data.normal_rect)
        ctypes.set_last_error(0)
        if not _get_libs().user32.SetWindowPlacement(snap.hwnd, ctypes.byref(placement)):
            raise ctypes.WinError(ctypes.get_last_error())
