"""多窗口布局方案应用：批量移动、回读校验、重解与整组撤销（任务 37）。

通过 Protocol 与底层 Win32 窗口操作解耦：本模块顶层不 import ctypes / wm.winapi / Qt，
只有 ``Win32Backend`` 在真正被使用时才惰性导入，因此 Linux 上用假后端即可完整测试。

流程概览（为什么这样做见各函数注释）：
1. 把所有受影响窗口一次性压入撤销栈，保证“整组一次撤销”；
2. 先还原最大化窗口，再按“先缩小后放大”的顺序批量移动；
3. 叠放格窗口按最近使用顺序抬起，不最小化；
4. 等窗口稳定后回读可见边框，与目标差 >4 px 说明窗口有自己的最小尺寸，
   把实测值写回请求并重解，最多 ``max_rounds`` 轮；
5. 提权窗口拒绝移动：记入 ``failed_hwnds``，把它当障碍物重解；
6. 任何异常都整组还原，不留半成品。
"""

from __future__ import annotations

import contextlib
import logging
import time
import uuid
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field, replace
from typing import TYPE_CHECKING, Any, Protocol

from wm.arrange.stack_cycle import StackCycler
from wm.types import ArrangePlan, ArrangeRequest, LayoutCandidate, Rect

if TYPE_CHECKING:
    from wm.winapi import UndoStack

# 回读时位置/尺寸偏差超过该像素数，视为窗口未能到位。
_VERIFY_TOLERANCE_PX = 4
# 等待窗口稳定（重绘、动画）的轮询间隔与最大次数；测试可把间隔改成 0。
_SETTLE_INTERVAL_S = 0.03
_SETTLE_MAX_POLLS = 6
logger = logging.getLogger(__name__)


class WindowBackend(Protocol):
    """应用层与操作系统窗口 API 之间的最小抽象协议。

    以下为可选扩展方法（后端有则用，没有则跳过），均通过 ``getattr`` 探测：
    ``set_window_rects(items) -> dict[int, bool]`` 批量移动；
    ``is_maximized(hwnd) -> bool`` / ``restore_window(hwnd)`` 还原最大化窗口；
    ``raise_window(hwnd)`` 抬到最上层（叠放格用）；
    ``push_undo(hwnds)`` / ``pop_undo() -> bool`` 整组撤销（含 showCmd）。
    """

    def get_window_rect(self, hwnd: int) -> Rect:
        """读取窗口当前可见边框矩形（物理像素）。"""
        ...

    def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
        """设置窗口可见边框矩形，返回是否成功；无权限时可抛 ``PermissionError``。"""
        ...


@dataclass(frozen=True)
class ApplyResult:
    """批量应用候选布局方案后的执行结果。

    Attributes:
        applied_hwnds: 成功移动到目标位置的窗口句柄元组。
        failed_hwnds: 移动失败（例如提权窗口拒绝访问）的窗口句柄元组。
        skipped_hwnds: 未参与移动（如 ``unplaced=True`` 或未变化）的窗口句柄元组。
        rounds: 实际执行的“应用 + 回读校验”轮次（最多 2 轮重解）。
        re_solved: 过程中是否因最小尺寸限制或权限拒绝触发了重解。
        undo_group_id: 整组撤销栈记录标识；未写入撤销栈时为 ``None``。
        errors: 失败窗口句柄到错误说明的映射。
        final_rects: 最终生效的窗口可见边框映射（含回读校验与重解后的结果），
            供预览/结果提示卡片与场景记忆使用。
    """

    applied_hwnds: tuple[int, ...] = ()
    failed_hwnds: tuple[int, ...] = ()
    skipped_hwnds: tuple[int, ...] = ()
    rounds: int = 0
    re_solved: bool = False
    undo_group_id: str | None = None
    errors: dict[int, str] = field(default_factory=dict)
    final_rects: dict[int, Rect] = field(default_factory=dict)


# 全局共享的撤销栈与叠放轮换器：默认后端每次 apply 都是新实例，状态必须跨实例存活。
_SHARED_UNDO: UndoStack | None = None
_SHARED_STACK_CYCLER: StackCycler = StackCycler()


def get_shared_stack_cycler() -> StackCycler:
    """获取进程内共享的叠放组轮换状态器。"""
    return _SHARED_STACK_CYCLER


def _shared_undo() -> UndoStack:
    """惰性创建共享撤销栈（导入 wm.winapi 只在真正用到 Win32 时发生）。"""
    global _SHARED_UNDO
    if _SHARED_UNDO is None:
        from wm.winapi import UndoStack

        _SHARED_UNDO = UndoStack()
    return _SHARED_UNDO


class Win32Backend:
    """基于 ``wm.winapi`` 与 ``DeferWindowPos`` 的真实窗口后端（仅 Windows）。"""

    def __init__(self, undo_stack: UndoStack | None = None) -> None:
        self._undo_stack = undo_stack
        self._undo_token: object | None = None

    def _undo(self) -> UndoStack:
        """优先使用调用方传入的撤销栈，缺省回退到模块级共享撤销栈。"""
        return self._undo_stack if self._undo_stack is not None else _shared_undo()

    def get_window_rect(self, hwnd: int) -> Rect:
        """读取可见边框（DWM 扩展边框，物理像素）。"""
        from wm import winapi

        return winapi.get_window_info(hwnd).rect

    def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
        """单窗口设置；沿用 ``winapi.set_window_rect`` 的阴影边补偿，无权限抛 PermissionError。"""
        from wm import winapi

        winapi.set_window_rect(hwnd, rect)
        return True

    def set_window_rects(self, items: Sequence[tuple[int, Rect]]) -> dict[int, bool]:
        """用 ``DeferWindowPos`` 一次提交整批移动，减少中间态闪烁。

        任何一步失败（句柄失效、DeferWindowPos 返回 0）都会终止批处理，
        未处理的窗口返回 ``False``，由调用方逐个回退到单窗口接口。
        """
        import ctypes
        from ctypes import wintypes

        from wm import winapi

        results = {hwnd: False for hwnd, _ in items}
        if not items:
            return results
        user32: Any = winapi._get_libs().user32
        user32.BeginDeferWindowPos.argtypes = [ctypes.c_int]
        user32.BeginDeferWindowPos.restype = ctypes.c_void_p
        user32.DeferWindowPos.argtypes = [
            ctypes.c_void_p,
            wintypes.HWND,
            wintypes.HWND,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_uint,
        ]
        user32.DeferWindowPos.restype = ctypes.c_void_p
        user32.EndDeferWindowPos.argtypes = [ctypes.c_void_p]
        user32.EndDeferWindowPos.restype = wintypes.BOOL

        hdwp = user32.BeginDeferWindowPos(len(items))
        if not hdwp:
            return results
        queued: list[int] = []
        for hwnd, rect in items:
            left, top, right, bottom = winapi._get_invisible_margins(hwnd)
            new_hdwp = user32.DeferWindowPos(
                hdwp,
                hwnd,
                None,
                rect.x - left,
                rect.y - top,
                rect.width + left + right,
                rect.height + top + bottom,
                winapi._SWP_NOZORDER | winapi._SWP_NOACTIVATE,
            )
            if not new_hdwp:
                # 失败后旧句柄已被系统释放，只能停止；已排队的窗口仍会提交。
                break
            hdwp = new_hdwp
            queued.append(hwnd)
        if user32.EndDeferWindowPos(hdwp):
            for hwnd in queued:
                results[hwnd] = True
        return results

    def is_maximized(self, hwnd: int) -> bool:
        """窗口是否处于最大化或最小化状态（需要先还原）。"""
        from wm import winapi

        return winapi.is_window_maximized(hwnd) or winapi.is_window_minimized(hwnd)

    def get_show_cmd(self, hwnd: int) -> int:
        from wm import winapi

        placement = winapi._get_window_placement(hwnd)
        if placement is None:
            raise RuntimeError(f"无法读取窗口 {hwnd} 的显示状态")
        return int(placement.show_cmd)

    def restore_window(self, hwnd: int) -> None:
        """还原最大化/最小化窗口（SW_RESTORE）。"""
        from wm import winapi

        winapi._get_libs().user32.ShowWindow(hwnd, 9)

    def raise_window(self, hwnd: int) -> None:
        """不激活地把窗口抬到 Z 序最上（SWP_NOMOVE|NOSIZE|NOACTIVATE，置于 HWND_TOP）。"""
        from wm import winapi

        winapi._get_libs().user32.SetWindowPos(hwnd, 0, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010)

    def push_undo(self, hwnds: Sequence[int]) -> None:
        """把整组窗口的当前状态（含 showCmd）作为一步压入撤销栈。"""
        from wm import winapi

        self._undo_token = self._undo().push([winapi.get_window_info(h) for h in hwnds])

    def extend_undo(self, hwnds: Sequence[int]) -> None:
        """新窗口进入重解时，在移动前把它们加入原撤销组。"""
        from wm import winapi

        if self._undo_token is None:
            raise RuntimeError("没有可追加的撤销组")
        for hwnd in hwnds:
            self._undo().append_to_group(winapi.get_window_info(hwnd), self._undo_token)

    def discard_undo(self) -> bool:
        """丢弃最近一步撤销记录（本次排布实际没有移动任何窗口时使用）。"""
        return self._undo().discard_group(self._undo_token)

    def pop_undo(self) -> bool:
        """整组撤销最近一步。"""
        return self._undo().pop_group(self._undo_token)

    def restore_undo_snapshot(self) -> None:
        self._undo().restore_group_snapshot(self._undo_token)

    def retain_undo(self, hwnds: set[int]) -> None:
        self._undo().retain_group(self._undo_token, hwnds)

    def restore_undo_windows(self, hwnds: set[int]) -> None:
        self._undo().restore_group_windows(self._undo_token, hwnds)


def undo_last_group() -> bool:
    """撤销最近一次由默认 ``Win32Backend`` 应用的整组排布。"""
    return _shared_undo().pop_and_restore()


@dataclass
class _RoundOutcome:
    """单轮应用的内部记录。"""

    moved: list[int] = field(default_factory=list)
    unchanged: list[int] = field(default_factory=list)
    denied: list[int] = field(default_factory=list)
    errors: dict[int, str] = field(default_factory=dict)
    restored: list[int] = field(default_factory=list)


# 窗口移动监听：界面层注册后，每次批量落位会收到 [(旧矩形, 新矩形), ...]（用于轨迹幻影）
_move_listener: Callable[[list[tuple[Rect, Rect]]], None] | None = None


def set_move_listener(listener: Callable[[list[tuple[Rect, Rect]]], None] | None) -> None:
    """注册（或取消）窗口移动监听；监听器的任何异常都不会影响落位。"""
    global _move_listener  # noqa: PLW0603 - 进程级单例
    _move_listener = listener


def _notify_moves(moves: list[tuple[Rect, Rect]]) -> None:
    if _move_listener is None or not moves:
        return
    with contextlib.suppress(Exception):  # 动画不能拖垮排布
        _move_listener(moves)


def _within(a: Rect, b: Rect, tol: int = _VERIFY_TOLERANCE_PX) -> bool:
    """两个矩形四项差值是否都在容差内。"""
    return (
        abs(a.x - b.x) <= tol
        and abs(a.y - b.y) <= tol
        and abs(a.width - b.width) <= tol
        and abs(a.height - b.height) <= tol
    )


def _move_order(items: list[tuple[int, Rect, Rect]]) -> list[tuple[int, Rect]]:
    """先缩小后放大：按“目标面积 - 当前面积”升序，避免放大窗口时短暂重叠或越界。"""
    ordered = sorted(
        items, key=lambda it: (it[1].width * it[1].height - it[2].width * it[2].height, it[0])
    )
    return [(hwnd, target) for hwnd, target, _ in ordered]


def _apply_round(
    backend: WindowBackend,
    targets: dict[int, Rect],
    originals: dict[int, Rect],
) -> _RoundOutcome:
    """执行一轮移动：还原最大化 -> 先缩后放 -> 批量提交 -> 失败者逐个回退。"""
    out = _RoundOutcome()
    is_max = getattr(backend, "is_maximized", None)
    restore = getattr(backend, "restore_window", None)
    pending: list[tuple[int, Rect, Rect]] = []
    for hwnd, target in targets.items():
        if is_max is not None and restore is not None and is_max(hwnd):
            restore(hwnd)
            out.restored.append(hwnd)
            current = backend.get_window_rect(hwnd)
        else:
            current = backend.get_window_rect(hwnd)
        if _within(current, target, 0):
            out.unchanged.append(hwnd)
        else:
            pending.append((hwnd, target, current))
        originals.setdefault(hwnd, current)
    ordered = _move_order(pending)
    _currents = {hwnd: cur for hwnd, _t, cur in pending}

    batch = getattr(backend, "set_window_rects", None)
    done: dict[int, bool] = batch(ordered) if batch is not None and ordered else {}
    for hwnd, target in ordered:
        if done.get(hwnd):
            out.moved.append(hwnd)
            continue
        try:
            ok = backend.set_window_rect(hwnd, target)
        except PermissionError as exc:  # 提权窗口：记下来当障碍物重解
            out.denied.append(hwnd)
            out.errors[hwnd] = f"拒绝访问: {exc}"
            continue
        if ok:
            out.moved.append(hwnd)
        else:
            out.denied.append(hwnd)
            out.errors[hwnd] = "set_window_rect 返回失败"
    moved_now = {hwnd for hwnd, _t in ordered if hwnd in out.moved}
    _notify_moves([(_currents[h], t) for h, t in ordered if h in moved_now])
    return out


def _read_settled(backend: WindowBackend, hwnd: int) -> Rect:
    """轮询读取可见边框，直到连续两次一致（窗口重绘/动画结束）或达到上限。"""
    last = backend.get_window_rect(hwnd)
    for _ in range(_SETTLE_MAX_POLLS):
        if _SETTLE_INTERVAL_S > 0:
            time.sleep(_SETTLE_INTERVAL_S)
        cur = backend.get_window_rect(hwnd)
        if cur == last:
            return cur
        last = cur
    return last


def _raise_stacks(backend: WindowBackend, candidate: LayoutCandidate, skip: set[int]) -> None:
    """叠放格：约定组内元组按“最近使用在前”，从后往前抬起，最近使用的最终在最上。"""
    raise_fn = getattr(backend, "raise_window", None)
    if raise_fn is None:
        return
    for group in candidate.stack_groups:
        for hwnd in reversed(group):
            if hwnd not in skip:
                raise_fn(hwnd)


def _rollback(backend: WindowBackend, originals: dict[int, Rect], has_undo: bool) -> list[str]:
    """优先撤销，失败后尝试保留的完整快照，并向调用方报告所有失败。"""
    errors: list[str] = []
    pop = getattr(backend, "pop_undo", None)
    if has_undo and pop is not None:
        try:
            if pop():
                return errors
            raise RuntimeError("撤销栈返回失败")
        except Exception as exc:  # noqa: BLE001
            logger.exception("撤销栈回滚失败")
            errors.append(f"撤销栈回滚失败: {_error_detail(exc)}")
            if getattr(exc, "restoration_attempted", False):
                return errors
        restore = getattr(backend, "restore_undo_snapshot", None)
        if restore is not None:
            try:
                restore()
                return errors
            except Exception as exc:  # noqa: BLE001
                logger.exception("撤销快照回滚失败")
                errors.append(f"撤销快照回滚失败: {_error_detail(exc)}")
                return errors
        # 撤销可能已经部分成功；未知恢复状态时不能对其他窗口再次强制只改矩形。
        return errors
    for hwnd, rect in originals.items():
        try:
            if not backend.set_window_rect(hwnd, rect):
                raise RuntimeError("还原窗口返回失败")
        except Exception as exc:  # noqa: BLE001
            logger.exception("窗口 %s 回滚失败", hwnd)
            errors.append(f"窗口 {hwnd} 回滚失败: {type(exc).__name__}: {exc}")
    return errors


def _error_detail(exc: Exception) -> str:
    if isinstance(exc, ExceptionGroup):
        return "; ".join(
            _error_detail(item) for item in exc.exceptions if isinstance(item, Exception)
        )
    return f"{type(exc).__name__}: {exc}"


def _re_solve_request(
    request: ArrangeRequest,
    backend: WindowBackend,
    too_big: dict[int, Rect],
    denied: set[int],
) -> ArrangeRequest:
    """把实测最小尺寸写回请求；提权窗口移出求解并作为障碍物。"""
    windows = []
    obstacles = list(request.obstacles)
    for w in request.windows:
        if w.hwnd in denied:
            obstacles.append(backend.get_window_rect(w.hwnd))
            continue
        actual = too_big.get(w.hwnd)
        if actual is not None:
            old_w, old_h = w.envelope.min_size
            new_min = (max(old_w, actual.width), max(old_h, actual.height))
            win_min = w.window.min_size or (0, 0)
            w = replace(
                w,
                pinned=False,
                envelope=replace(w.envelope, min_size=new_min),
                window=replace(
                    w.window, min_size=(max(win_min[0], new_min[0]), max(win_min[1], new_min[1]))
                ),
            )
        windows.append(w)
    return replace(request, windows=tuple(windows), obstacles=tuple(obstacles))


def _pick_candidate(plan: ArrangePlan, previous: LayoutCandidate) -> LayoutCandidate | None:
    """重解后优先选结构签名与上一轮相同的候选（保持用户预览过的样子），否则取最优。"""
    for cand in plan.candidates:
        if cand.structure_signature == previous.structure_signature:
            return cand
    return plan.candidates[0] if plan.candidates else None


def _default_solver(request: ArrangeRequest) -> ArrangePlan:
    """默认重解回调：惰性导入求解器。"""
    from wm.arrange.search import solve

    return solve(request)


def _show_cmd(backend: WindowBackend, hwnd: int) -> int:
    read = getattr(backend, "get_show_cmd", None)
    if read is not None:
        return int(read(hwnd))
    return 3 if getattr(backend, "is_maximized", lambda _: False)(hwnd) else 1


def _log_apply_summary(
    request: ArrangeRequest | None,
    candidate: LayoutCandidate,
    *,
    status: Mapping[int, str],
    denied: set[int],
    unplaced: set[int],
    re_solved: bool,
    released_pins: bool,
    rounds: int,
) -> None:
    """一行汇总每个窗口的落位结果，真机日志里直接能看出走了哪条路径。"""
    names = {w.hwnd: w.window.process_name for w in request.windows} if request else {}
    parts = []
    for p in candidate.placements:
        if p.hwnd in denied:
            result = "denied"
        elif p.hwnd in unplaced:
            result = "unplaced"
        else:
            result = status.get(p.hwnd, "unplaced" if p.unplaced else "unknown")
        parts.append(f"{p.hwnd:#x}({names.get(p.hwnd, '?')})={result}")
    logger.info(
        "排布应用结果: %s; 轮次=%d 重新求解=%s 放开钉住=%s",
        ", ".join(parts),
        rounds,
        re_solved,
        released_pins,
    )


def apply_plan(
    candidate: LayoutCandidate,
    request: ArrangeRequest | None = None,
    *,
    backend: WindowBackend | None = None,
    re_solver: Callable[[ArrangeRequest], ArrangePlan] | None = None,
    max_rounds: int = 2,
    edited: frozenset[int] = frozenset(),
) -> ApplyResult:
    """将选中的候选布局方案批量应用到真实窗口，并回读校验。

    Args:
        candidate: 用户确认的候选布局。
        request: 可选的原始排布请求，用于回读发现最小尺寸冲突或障碍物时重解；
            为 ``None`` 时不重解，只做一轮应用与校验。
        backend: 底层窗口操作后端；缺省为 ``Win32Backend``。
        re_solver: 重解回调；缺省使用 ``wm.arrange.search.solve``。
        max_rounds: 最大“应用 + 回读”轮次，默认 ``2``（即最多重解 1 次后到位）。
        edited: 用户在预览中修改过矩形的窗口句柄。

    Returns:
        ``ApplyResult``。出现不可恢复异常时整组还原，``undo_group_id`` 为 ``None``，
        异常信息写入 ``errors``，不向外抛出。
    """
    first_targets = {p.hwnd: p.rect for p in candidate.placements if not p.unplaced}
    skipped_unplaced = tuple(p.hwnd for p in candidate.placements if p.unplaced)
    if not first_targets:
        return ApplyResult(skipped_hwnds=skipped_unplaced)

    be: WindowBackend = backend if backend is not None else Win32Backend()
    solver = re_solver if re_solver is not None else _default_solver
    originals: dict[int, Rect] = {}
    has_undo = False
    current = candidate
    cur_request = request
    failed: dict[int, str] = {}  # 拒绝访问的错误说明
    notes: dict[int, str] = {}  # 最近一轮回读偏差说明
    status: dict[int, str] = {}  # hwnd -> "moved" / "unchanged"，以最近一轮结果为准
    settled_rects: dict[int, Rect] = {}  # 最近一轮回读后的最终生效矩形
    denied_all: set[int] = set()
    untracked: set[int] = set()  # 旧后端无法追加撤销快照、整次排布都不碰的窗口
    rounds = 0
    re_solved = False
    culprit = 0
    original_modes: dict[int, int] = {}
    rollback_errors: list[str] = []
    failure: Exception | None = None
    remaining_edits = edited
    released_pins = False

    try:
        # 1. 先整组压撤销栈、记录原始矩形，之后任何失败都能整体还原。
        for hwnd in first_targets:
            originals[hwnd] = be.get_window_rect(hwnd)
            original_modes[hwnd] = _show_cmd(be, hwnd)
        push = getattr(be, "push_undo", None)
        if push is not None:
            push(list(first_targets))
            has_undo = True

        for round_no in range(1, max(1, max_rounds) + 1):
            rounds = round_no
            targets = {
                p.hwnd: p.rect
                for p in current.placements
                if not p.unplaced and p.hwnd not in untracked
            }
            new_hwnds = [h for h in targets if h not in originals]
            extend = getattr(be, "extend_undo", None)
            if has_undo and new_hwnds and extend is None:
                # 旧后端无法把新窗口追加进已压栈的组：本次排布全程不碰它们（后续轮次、
                # 叠放抬起都跳过），否则撤销会漏掉这些窗口。
                for hwnd in new_hwnds:
                    targets.pop(hwnd)
                    untracked.add(hwnd)
                    denied_all.add(hwnd)
                    failed[hwnd] = "后端不支持追加撤销快照，跳过窗口"
                new_hwnds = []
            for hwnd in new_hwnds:
                originals[hwnd] = be.get_window_rect(hwnd)
                original_modes[hwnd] = _show_cmd(be, hwnd)
            if has_undo and new_hwnds:
                assert extend is not None
                extend(new_hwnds)
            out = _apply_round(be, targets, originals)
            for h in out.moved:
                status[h] = "moved"
            for h in out.unchanged:
                # 前一轮已经动过的窗口，后一轮“无需再动”仍算已应用。
                status.setdefault(h, "unchanged")
            for h in out.denied:
                status.pop(h, None)
            denied_all.update(out.denied)
            failed.update(out.errors)
            notes = {}
            _raise_stacks(be, current, set(out.denied) | untracked)

            # 2. 回读校验：尺寸与目标差 >4 px 说明窗口有自己的最小尺寸。
            too_big: dict[int, Rect] = {}
            round_settled: dict[int, Rect] = {}
            for hwnd in out.moved + out.unchanged:
                culprit = hwnd
                actual = _read_settled(be, hwnd)
                round_settled[hwnd] = actual
                target = targets[hwnd]
                if _within(actual, target):
                    continue
                size_off = (
                    abs(actual.width - target.width) > _VERIFY_TOLERANCE_PX
                    or abs(actual.height - target.height) > _VERIFY_TOLERANCE_PX
                )
                if size_off and (actual.width > target.width or actual.height > target.height):
                    too_big[hwnd] = actual
                failed_note = f"回读偏差: 目标 {target} 实际 {actual}"
                notes[hwnd] = failed_note
            settled_rects = round_settled
            denied = set(out.denied)
            if not (too_big or denied) or cur_request is None or round_no >= max(1, max_rounds):
                break

            # 3. 重解：写入实测最小尺寸 / 把拒绝访问的窗口当障碍物。
            preserved = {
                h: targets[h]
                for h, actual in round_settled.items()
                if h in remaining_edits and _within(actual, targets[h])
            }
            cur_request = _re_solve_request(cur_request, be, too_big, denied)
            re_solved = True
            pinned_request = replace(
                cur_request,
                windows=tuple(
                    replace(w, pinned=True, current_rect=preserved[w.hwnd])
                    if w.hwnd in preserved
                    else w
                    for w in cur_request.windows
                ),
            )
            plan = solver(pinned_request)
            nxt = _pick_candidate(plan, current)
            if preserved and nxt is not None and any(p.unplaced for p in nxt.placements):
                alternatives = solver(cur_request)
                best_count = min(
                    (sum(p.unplaced for p in c.placements) for c in alternatives.candidates),
                    default=0,
                )
                best = replace(
                    alternatives,
                    candidates=tuple(
                        c
                        for c in alternatives.candidates
                        if sum(p.unplaced for p in c.placements) == best_count
                    ),
                )
                alternate = _pick_candidate(best, current)
                if alternate is not None:
                    pinned_unplaced = {p.hwnd for p in nxt.placements if p.unplaced}
                    free_unplaced = {p.hwnd for p in alternate.placements if p.unplaced}
                    if pinned_unplaced - free_unplaced:
                        logger.info("固定编辑位置导致窗口无法放置，放开编辑位置后重新求解")
                        nxt = alternate
                        remaining_edits = frozenset()
                        released_pins = True
            if nxt is None:
                break
            current = nxt
        final_targets = [p.hwnd for p in current.placements if not p.unplaced]
        final_unplaced = tuple(p.hwnd for p in current.placements if p.unplaced)
        restore_unplaced = {
            h
            for h in final_unplaced
            if h in originals
            and (be.get_window_rect(h) != originals[h] or _show_cmd(be, h) != original_modes[h])
        }
        if restore_unplaced:
            restore_windows = getattr(be, "restore_undo_windows", None)
            if has_undo and restore_windows is not None:
                restore_windows(restore_unplaced)
            elif has_undo:
                # 旧后端只能整组撤销；先完整恢复，再为保留的窗口重新压栈并应用。
                retained = {
                    h: be.get_window_rect(h)
                    for h in final_targets
                    if h in originals and h not in denied_all
                }
                pop = getattr(be, "pop_undo", None)
                if pop is None or not pop():
                    raise RuntimeError("旧后端无法恢复未放置窗口")
                has_undo = False
                assert push is not None
                if retained:
                    push(list(retained))
                    has_undo = True
                    outcome = _apply_round(be, retained, originals)
                    if outcome.denied:
                        raise RuntimeError("旧后端无法重新应用保留的窗口")
            else:
                for hwnd in restore_unplaced:
                    if not be.set_window_rect(hwnd, originals[hwnd]):
                        raise RuntimeError(f"窗口 {hwnd} 无法恢复原位")
        _log_apply_summary(
            request,
            current,
            status=status,
            denied=denied_all,
            unplaced=set(final_unplaced) | set(skipped_unplaced),
            re_solved=re_solved,
            released_pins=released_pins,
            rounds=rounds,
        )
        applied = tuple(h for h in final_targets if status.get(h) == "moved")
        skipped = tuple(
            dict.fromkeys(
                [
                    *skipped_unplaced,
                    *final_unplaced,
                    *(h for h in final_targets if status.get(h) == "unchanged"),
                ]
            )
        )
        failed_hwnds = tuple(sorted(denied_all))
        final_rects = {
            p.hwnd: settled_rects.get(p.hwnd, p.rect)
            for p in current.placements
            if not p.unplaced and p.hwnd not in denied_all
        }
        original_rects = {p.hwnd: p.rect for p in candidate.placements if not p.unplaced}
        groups = tuple(
            filtered
            for group in current.stack_groups
            if len(filtered := tuple(h for h in group if h in final_rects)) >= 2
        )
        original_groups = tuple(
            filtered
            for group in candidate.stack_groups
            if len(
                filtered := tuple(
                    h
                    for h in group
                    if h in final_rects
                    and h in original_rects
                    and _within(final_rects[h], original_rects[h])
                )
            )
            >= 2
        )
        groups = tuple(dict.fromkeys((*groups, *original_groups)))
        if groups:
            placements = tuple(p for p in current.placements if p.hwnd in final_rects)
            _SHARED_STACK_CYCLER.register_candidate(
                replace(current, placements=placements, stack_groups=groups)
            )
        else:
            _SHARED_STACK_CYCLER.clear()
        undo_group_id: str | None = uuid.uuid4().hex if has_undo else None
        changed = {
            h
            for h, rect in originals.items()
            if be.get_window_rect(h) != rect or _show_cmd(be, h) != original_modes[h]
        }
        if has_undo and changed:
            retain = getattr(be, "retain_undo", None)
            if retain is not None:
                retain(changed)
        if has_undo and not changed:
            # 什么都没动（已是最优位置）：撤销记录没有意义，丢掉以免“撤销”变成空操作。
            discard = getattr(be, "discard_undo", None)
            if discard is not None:
                discard()
            else:
                pop = getattr(be, "pop_undo", None)
                if pop is None or not pop():
                    raise RuntimeError("后端无法移除空撤销组")
            undo_group_id = None
        return ApplyResult(
            applied_hwnds=applied,
            failed_hwnds=failed_hwnds,
            skipped_hwnds=skipped,
            rounds=rounds,
            re_solved=re_solved,
            undo_group_id=undo_group_id,
            errors={**notes, **failed},
            final_rects=final_rects,
        )
    except Exception as exc:  # noqa: BLE001 - 任何异常都整组还原，不留半成品
        failure = exc
    finally:
        if failure is not None:
            rollback_errors = _rollback(be, originals, has_undo)

    assert failure is not None
    detail = f"{type(failure).__name__}: {failure}"
    if rollback_errors:
        detail += "; " + "; ".join(rollback_errors)
    return ApplyResult(
        failed_hwnds=tuple(first_targets),
        skipped_hwnds=skipped_unplaced,
        rounds=rounds,
        re_solved=re_solved,
        undo_group_id=None,
        errors={culprit: detail},
    )
