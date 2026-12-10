"""前台追踪、场景记忆与偏好权重学习（任务 34，可选插槽）。

本模块实现 ``wm.arrange.pipeline.LearnerSlot``。设计原则：

* 全部可解释：只存 ``app_id``、归一化矩形、计数与权重，**不存窗口标题和截图**。
* 可关闭（``Learner.enabled``）、可一键清除（``clear_all``）。
* 纯逻辑部分（``FocusTracker`` / ``SceneMemory`` / ``WeightLearner``）的时间一律由参数传入，
  不读系统时钟，因此能在 Linux 上直接做单元测试；Win32 钩子只放在 ``WinEventFocusSource`` 里，
  ctypes 在方法内部才导入。
"""

from __future__ import annotations

import copy
import hashlib
import json
import math
import os
import sqlite3
import threading
import time
from collections.abc import Callable, Iterator, Mapping, Sequence
from contextlib import contextmanager
from dataclasses import dataclass, field
from enum import IntEnum
from pathlib import Path
from typing import Any

from wm.observe.store import Observation, ObservationStore
from wm.types import ArrangeWeights, LayoutCandidate, Rect

# 归一化矩形：相对工作区的 (x, y, w, h)，范围大致在 0–1
NormRect = tuple[float, float, float, float]

_FOCUS_WINDOW_S = 30 * 60.0  # 占比统计的时间常数：30 分钟
_SWITCH_WINDOW_S = 60.0  # 60 秒内的来回切换才算“关联”
_ASSOC_HALF_LIFE_S = 7 * 86400.0  # 关联计数每周减半
_ASSOC_SATURATION = 3.0  # association = 1 - exp(-count / 3)，约 3 次来回后接近 0.63
_SIDE_MIN_COUNT = 5.0  # 同一应用某侧边被确认 ≥5 次才生效
_SIDE_HALF_LIFE_S = 86400.0  # 侧边计数每天减半
_VALID_SIDES = ("left", "center", "right")


# ---------------------------------------------------------------------------
# 前台追踪
# ---------------------------------------------------------------------------


class FocusTracker:
    """前台应用停留占比与切换关联度（纯逻辑，时间由参数传入）。

    为什么用指数滑动平均：用户关心的是“最近在用什么”，30 分钟前的停留应当自然淡出，
    且不需要保存完整历史，只需一个按应用的累加器。
    """

    def __init__(self) -> None:
        self._dwell: dict[str, float] = {}  # 指数衰减后的停留秒数
        self._app_t: dict[str, float] = {}  # 各应用最近活跃时间戳
        self._current: str | None = None
        self._last_t: float | None = None  # 当前应用开始/上次结算的时间
        self._switch_t: float | None = None  # 当前应用开始获得焦点的时间
        self._pairs: dict[tuple[str, str], float] = {}  # 排序后的应用对 -> 衰减计数
        self._pair_t: dict[tuple[str, str], float] = {}  # 该计数最后更新的时间

    def _advance(self, now: float) -> None:
        """把时间推进到 ``now``：整体衰减旧停留，并把区间积分计给当前应用。"""
        if self._last_t is None or now <= self._last_t:
            return
        dt = now - self._last_t
        decay = math.exp(-dt / _FOCUS_WINDOW_S)
        for key in self._dwell:
            self._dwell[key] *= decay
        if self._current is not None:
            # ∫0..dt exp(-(dt-s)/τ) ds：区间内停留本身也要按距今远近衰减
            gain = _FOCUS_WINDOW_S * (1.0 - decay)
            self._dwell[self._current] = self._dwell.get(self._current, 0.0) + gain
            self._app_t[self._current] = now
        self._last_t = now

    def record_focus(self, app_id: str, now: float) -> None:
        """记录 ``now`` 时刻前台切换到 ``app_id``。"""
        if not app_id:
            return
        self._advance(now)
        prev = self._current
        # 上一个应用只停留了不到 60 秒就切走 → 两者很可能在“配合使用”
        if (
            prev is not None
            and prev != app_id
            and self._switch_t is not None
            and now - self._switch_t <= _SWITCH_WINDOW_S
        ):
            key = (prev, app_id) if prev < app_id else (app_id, prev)
            self._bump_pair(key, now)
        if prev != app_id:
            self._switch_t = now
        self._current = app_id
        if self._last_t is None or now > self._last_t:
            self._last_t = now
        self._dwell.setdefault(app_id, 0.0)
        self._app_t[app_id] = max(now, self._app_t.get(app_id, now))

    def _bump_pair(self, key: tuple[str, str], now: float) -> None:
        self._pairs[key] = self._decayed_pair(key, now) + 1.0
        self._pair_t[key] = now

    def _decayed_pair(self, key: tuple[str, str], now: float) -> float:
        count = self._pairs.get(key, 0.0)
        if count <= 0.0:
            return 0.0
        dt = max(0.0, now - self._pair_t.get(key, now))
        return count * 0.5 ** (dt / _ASSOC_HALF_LIFE_S)

    def focus_share(self, now: float) -> dict[str, float]:
        """近 30 分钟各应用的停留占比（和为 1；无记录时为空字典）。"""
        self._advance(now)
        total = sum(self._dwell.values())
        if total <= 0.0:
            return {}
        return {k: v / total for k, v in self._dwell.items() if v > 0.0}

    def association(self, a: str, b: str, now: float | None = None) -> float:
        """两应用 60 秒内互相切换的关联度（0–1）；``now`` 缺省时不做时间衰减。"""
        if a == b:
            return 0.0
        key = (a, b) if a < b else (b, a)
        count = self._decayed_pair(key, now) if now is not None else self._pairs.get(key, 0.0)
        return 1.0 - math.exp(-count / _ASSOC_SATURATION)

    def known_apps(self) -> set[str]:
        """出现过的全部应用。"""
        apps = set(self._dwell)
        for a, b in self._pairs:
            apps.add(a)
            apps.add(b)
        return apps

    def is_empty(self) -> bool:
        """是否已没有任何应用停留或切换关联记录。"""
        return not self._dwell and not self._pairs

    def prune_before(self, cutoff: float) -> int:
        """逐条清除最后活跃时间早于 ``cutoff`` 的应用停留与关联对，返回清除条数。"""
        removed = 0
        for pair in list(self._pairs):
            pair_t = self._pair_t.get(pair, self._last_t)
            if pair_t is None or pair_t < cutoff:
                self._pairs.pop(pair, None)
                self._pair_t.pop(pair, None)
                removed += 1
        for pair in list(self._pair_t):
            if pair not in self._pairs:
                self._pair_t.pop(pair, None)

        for app in list(self._dwell):
            app_t = self._app_t.get(app, self._last_t)
            if app_t is None or app_t < cutoff:
                self._dwell.pop(app, None)
                self._app_t.pop(app, None)
                if self._current == app:
                    self._current = None
                    self._switch_t = None
                removed += 1
        for app in list(self._app_t):
            if app not in self._dwell:
                self._app_t.pop(app, None)

        if (
            self._last_t is not None
            and self._last_t < cutoff
            and not self._dwell
            and not self._pairs
        ):
            self._last_t = None
            self._current = None
            self._switch_t = None
        return removed

    def export_state(self) -> dict[str, Any]:
        """导出可序列化状态（只含 app_id 与数值）。"""
        return {
            "dwell": dict(self._dwell),
            "app_t": dict(self._app_t),
            "last_t": self._last_t,
            "pairs": [
                [a, b, c, self._pair_t.get((a, b), 0.0)] for (a, b), c in self._pairs.items()
            ],
        }

    def load_state(self, state: Mapping[str, Any]) -> None:
        """从 ``export_state`` 的结果恢复；当前前台与切换时间不恢复。"""
        self._dwell = {str(k): float(v) for k, v in dict(state.get("dwell", {})).items()}
        last_t = state.get("last_t")
        self._last_t = float(last_t) if last_t is not None else None
        raw_app_t = state.get("app_t")
        if isinstance(raw_app_t, Mapping):
            self._app_t = {str(k): float(v) for k, v in raw_app_t.items()}
        elif self._last_t is not None:
            self._app_t = {k: self._last_t for k in self._dwell}
        else:
            self._app_t = {}
        self._current = None
        self._switch_t = None
        self._pairs = {}
        self._pair_t = {}
        for a, b, c, t in state.get("pairs", []):
            key = (str(a), str(b))
            self._pairs[key] = float(c)
            self._pair_t[key] = float(t)


class WinEventFocusSource:
    """Win32 前台窗口变化来源（薄封装）。

    优先 ``SetWinEventHook(EVENT_SYSTEM_FOREGROUND)``；钩子安装失败或不在 Windows 上
    运行时，退回 500 ms 轮询 ``GetForegroundWindow``。回调参数是窗口句柄 ``hwnd``，
    由调用方映射成 ``app_id`` 再交给 ``FocusTracker``。ctypes 一律在方法内部才导入，
    保证 Linux 上 ``import wm.learn`` 不报错。
    """

    _POLL_INTERVAL_S = 0.5

    def __init__(self) -> None:
        self._on_focus: Callable[[int], None] | None = None
        self._thread: threading.Thread | None = None
        self._stop_event = threading.Event()
        self._hook_handle: int = 0
        self._using_hook = False

    @property
    def using_hook(self) -> bool:
        """当前是否用事件钩子（否则为轮询）。"""
        return self._using_hook

    def start(self, on_focus: Callable[[int], None]) -> None:
        """开始监听；重复调用会先停止旧的监听。"""
        self.stop()
        self._on_focus = on_focus
        self._stop_event.clear()
        ready = threading.Event()
        self._thread = threading.Thread(
            target=self._run, args=(ready,), name="wm-learn-focus", daemon=True
        )
        self._thread.start()
        ready.wait(timeout=2.0)

    def stop(self) -> None:
        """停止监听并等待线程退出。"""
        self._stop_event.set()
        thread = self._thread
        if thread is not None and thread.is_alive():
            thread.join(timeout=2.0)
        self._thread = None
        self._using_hook = False

    def _run(self, ready: threading.Event) -> None:
        """线程入口：先试钩子，失败则轮询。"""
        try:
            if self._run_hook(ready):
                return
        except Exception:  # noqa: BLE001 - 任何钩子失败都应当退回轮询
            pass
        self._using_hook = False
        ready.set()
        self._run_poll()

    def _run_hook(self, ready: threading.Event) -> bool:
        """安装 WinEvent 钩子并泵消息；失败返回 False。"""
        import ctypes  # 延迟导入：非 Windows 平台没有 ctypes.windll
        from ctypes import wintypes

        windll = getattr(ctypes, "windll", None)
        if windll is None:
            return False
        user32 = windll.user32
        event_system_foreground = 0x0003
        winevent_outofcontext = 0x0000
        winevent_skipownprocess = 0x0002
        callback_type = getattr(ctypes, "WINFUNCTYPE")(  # noqa: B009 - 仅 Windows 存在
            None,
            wintypes.HANDLE,
            wintypes.DWORD,
            wintypes.HWND,
            wintypes.LONG,
            wintypes.LONG,
            wintypes.DWORD,
            wintypes.DWORD,
        )

        def _callback(
            _hook: int, _event: int, hwnd: int, _obj: int, _child: int, _tid: int, _time: int
        ) -> None:
            handler = self._on_focus
            if handler is not None and hwnd:
                handler(int(hwnd))

        # 回调对象必须在钩子存活期间保持引用，否则会被 GC 导致崩溃
        c_callback = callback_type(_callback)
        handle = user32.SetWinEventHook(
            event_system_foreground,
            event_system_foreground,
            0,
            c_callback,
            0,
            0,
            winevent_outofcontext | winevent_skipownprocess,
        )
        if not handle:
            return False
        self._hook_handle = int(handle)
        self._using_hook = True
        ready.set()
        msg = wintypes.MSG()
        try:
            while not self._stop_event.is_set():
                # PeekMessage + 短睡眠：既能让 WinEvent 回调被派发，也能及时响应 stop()
                while user32.PeekMessageW(ctypes.byref(msg), 0, 0, 0, 1):
                    user32.TranslateMessage(ctypes.byref(msg))
                    user32.DispatchMessageW(ctypes.byref(msg))
                self._stop_event.wait(0.05)
        finally:
            user32.UnhookWinEvent(handle)
            self._hook_handle = 0
        return True

    def _run_poll(self) -> None:
        """退路：每 500 ms 读一次前台窗口，变化时回调。"""
        import ctypes

        windll = getattr(ctypes, "windll", None)
        if windll is None:
            return
        last = 0
        while not self._stop_event.wait(self._POLL_INTERVAL_S):
            hwnd = int(windll.user32.GetForegroundWindow())
            if hwnd and hwnd != last:
                last = hwnd
                handler = self._on_focus
                if handler is not None:
                    handler(hwnd)


# ---------------------------------------------------------------------------
# 场景记忆
# ---------------------------------------------------------------------------


def scene_key(app_ids: Sequence[str], resolution: tuple[int, int], dpi: int) -> str:
    """生成场景键：应用集合（与顺序无关、去重）+ 分辨率 + DPI 的哈希。

    分辨率或 DPI 不同视为不同场景，因为归一化比例在不同屏幕上不一定合适。
    """
    payload = "|".join(sorted(set(app_ids))) + f"#{resolution[0]}x{resolution[1]}@{dpi}"
    return hashlib.sha1(payload.encode("utf-8")).hexdigest()[:20]


def normalize_rect(rect: Rect, work_area: Rect) -> NormRect:
    """物理像素矩形 → 相对工作区的比例矩形。"""
    w = max(1, work_area.width)
    h = max(1, work_area.height)
    return (
        (rect.x - work_area.x) / w,
        (rect.y - work_area.y) / h,
        rect.width / w,
        rect.height / h,
    )


def denormalize_rect(norm: NormRect, work_area: Rect) -> Rect:
    """比例矩形 → 物理像素矩形（四舍五入）。"""
    return Rect(
        x=work_area.x + round(norm[0] * work_area.width),
        y=work_area.y + round(norm[1] * work_area.height),
        width=round(norm[2] * work_area.width),
        height=round(norm[3] * work_area.height),
    )


def side_of(rect: Rect, work_area: Rect) -> str:
    """按窗口中心落在工作区的左/中/右三分之一判断停靠侧边。"""
    cx = (rect.x + rect.width / 2 - work_area.x) / max(1, work_area.width)
    if cx < 1 / 3:
        return "left"
    if cx > 2 / 3:
        return "right"
    return "center"


_SCHEMA = """
CREATE TABLE IF NOT EXISTS scenes (
    key TEXT PRIMARY KEY, rects TEXT NOT NULL, updated REAL NOT NULL);
CREATE TABLE IF NOT EXISTS weights (name TEXT PRIMARY KEY, value REAL NOT NULL);
CREATE TABLE IF NOT EXISTS sides (
    app_id TEXT NOT NULL, side TEXT NOT NULL, count REAL NOT NULL, updated REAL NOT NULL,
    PRIMARY KEY (app_id, side));
CREATE TABLE IF NOT EXISTS focus_state (id INTEGER PRIMARY KEY CHECK (id = 1), state TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS choices (
    id INTEGER PRIMARY KEY AUTOINCREMENT, ts REAL NOT NULL,
    chosen TEXT NOT NULL, skipped TEXT NOT NULL, gain REAL NOT NULL);
CREATE TABLE IF NOT EXISTS observations (
    id INTEGER PRIMARY KEY AUTOINCREMENT, ts REAL NOT NULL, app_hash TEXT NOT NULL,
    kind TEXT NOT NULL, gain REAL NOT NULL, chosen TEXT NOT NULL, skipped TEXT NOT NULL,
    rects TEXT NOT NULL);
"""

_TABLES = ("scenes", "weights", "sides", "focus_state", "choices", "observations")


def _connect(path: str | os.PathLike[str]) -> sqlite3.Connection:
    """打开（必要时创建）sqlite 文件；跨线程使用，调用方自行加锁。"""
    if str(path) != ":memory:":
        Path(path).parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(str(path), check_same_thread=False)
    conn.executescript(_SCHEMA)
    return conn


class SceneMemory:
    """场景记忆：按场景键保存归一化矩形（工作区比例）。"""

    def __init__(self, conn: sqlite3.Connection | None = None, *, now: float = 0.0) -> None:
        self._conn = conn if conn is not None else _connect(":memory:")
        self._now = now

    def put(self, key: str, rects: dict[str, NormRect], now: float | None = None) -> None:
        """写入（覆盖）一个场景。"""
        payload = json.dumps({k: list(v) for k, v in rects.items()}, ensure_ascii=False)
        with self._conn:
            self._conn.execute(
                "INSERT OR REPLACE INTO scenes(key, rects, updated) VALUES (?, ?, ?)",
                (key, payload, self._now if now is None else now),
            )

    def get(self, key: str) -> dict[str, NormRect] | None:
        """读取场景；未命中返回 ``None``。"""
        row = self._conn.execute("SELECT rects FROM scenes WHERE key = ?", (key,)).fetchone()
        if row is None:
            return None
        raw: dict[str, list[float]] = json.loads(row[0])
        return {k: (float(v[0]), float(v[1]), float(v[2]), float(v[3])) for k, v in raw.items()}


# ---------------------------------------------------------------------------
# 权重学习
# ---------------------------------------------------------------------------

# 全部可学习代价维度（含任务 42 新增的 overlap 遮挡惩罚项），与 ArrangeWeights 字段严格同步
_WEIGHT_NAMES = tuple(ArrangeWeights().to_dict())
RECENT_KEEP = 20  # 内存里保留最近多少条观察用于展示
# 主线程写回（record_choice/record_scene/record_side）等 Learner 锁的上限，与连接的
# busy_timeout（sqlite3 默认 5 s）同量级。主线程总等待预算 ≤ 本锁超时 + 一次 busy 超时：
# runner 遇到任一超时（LearnerBusyError 或 SQLITE_BUSY/LOCKED）就跳过剩余写回阶段。
WRITEBACK_LOCK_TIMEOUT_S = 5.0
HISTORY_CAP = 500  # 最多保留最近 500 次选择
_EPOCHS = 60  # 重放轮数：历史很短（几十次）时也要能收敛
_LAMBDA = 0.02  # 每步向默认值回拉的 L2 强度
_SHARPNESS = 6.0  # logistic 的陡度：代价差 d 以相对单位计，乘它再过 sigmoid
_GRAD_SCALE = 24.0  # 梯度整体放大倍数（经验值，使默认 eta 下 30 次选择即可收敛）
COLD_START_SAMPLES = 10  # 样本少于它时，拟合权重只按 n/10 的比例掺进默认权重
_RECENCY_HALF_LIFE = 250.0  # 以“第几次选择”计的温和半衰期，最旧的权重仍有 ~0.25 以上


class Signal(IntEnum):
    """反馈信号强度，数值越大优先级越高。

    显式操作（设为主角 / 锁定 / 排除）> 预览中选候选 > 应用后手动微调 > 默认接受。
    默认接受不计为正信号：用户可能只是懒得改，不代表满意。
    """

    DEFAULT_ACCEPT = 0
    MANUAL_ADJUST = 1
    PREVIEW_PICK = 2
    EXPLICIT = 3


_SIGNAL_GAIN: dict[Signal, float] = {
    Signal.DEFAULT_ACCEPT: 0.0,
    Signal.MANUAL_ADJUST: 0.5,
    Signal.PREVIEW_PICK: 1.0,
    Signal.EXPLICIT: 2.0,
}


@dataclass(frozen=True)
class Choice:
    """一次选择的纯数值记录：被选者与落选者的 ``cost_breakdown``（未加权分项代价）。

    只含数字，不含标题与截图；``gain`` 为信号强度倍率，``timestamp`` 仅作记录。
    """

    chosen: dict[str, float]
    skipped: list[dict[str, float]] = field(default_factory=list)
    timestamp: float = 0.0
    gain: float = 1.0


def fit_weights(
    choices: Sequence[Choice],
    defaults: ArrangeWeights | None = None,
    *,
    eta: float = 0.25,
) -> ArrangeWeights:
    """对整段选择历史做确定性重放，拟合代价权重（可离线复用，如问卷分析）。

    为什么重放整段历史：在线单遍更新每条样本只看一眼，30 次选择学不动；
    重放则把同一批样本反复使用，直到权重在“尽量复现这些选择”与“别离默认值太远”之间平衡。

    做法（全部确定，无随机数）：
    1. 参数化为相对默认值的倍率 ``u_k = w_k / base_k``，使各项步长量级一致；
    2. 每次选择对每个落选者构成一个成对样本：期望 ``cost(落选) - cost(被选) > 0``，
       用 logistic 损失，梯度只在“还没排对”的样本上显著（已排对时 sigmoid 趋近 0）；
    3. 多轮按时间顺序重放，步长逐轮递减；近期样本权重略高（温和的指数）；
    4. 每步向默认值做 L2 回拉，并把每项裁剪到默认值的 0.5–2 倍。
    """
    base = (defaults if defaults is not None else ArrangeWeights()).to_dict()
    names = tuple(base)
    u = {n: 1.0 for n in names}
    pairs: list[tuple[float, list[tuple[float, ...]]]] = []
    total = len(choices)
    for i, ch in enumerate(choices):
        if ch.gain <= 0.0 or not ch.skipped:
            continue
        recency = 0.5 ** ((total - 1 - i) / _RECENCY_HALF_LIFE)
        c_vec = [base[n] * ch.chosen.get(n, 0.0) for n in names]
        # 每个落选者只保存“落选 - 被选”的加权特征差
        diffs = [
            tuple(base[n] * s.get(n, 0.0) - c_vec[j] for j, n in enumerate(names))
            for s in ch.skipped
        ]
        pairs.append((ch.gain * recency / len(diffs), diffs))
    if not pairs:
        return ArrangeWeights.from_dict(base)
    for epoch in range(_EPOCHS):
        step = eta / (1.0 + epoch / 10.0)
        for scale, diffs in pairs:
            grad = [0.0] * len(names)
            for diff in diffs:
                d = sum(u[n] * f for n, f in zip(names, diff, strict=True))
                # 期望 d>0；p = 1 - sigmoid(k·d)，越是排错越大
                z = max(-30.0, min(30.0, _SHARPNESS * d))
                p = 1.0 / (1.0 + math.exp(z))
                for j, f in enumerate(diff):
                    grad[j] += p * f
            for j, n in enumerate(names):
                value = u[n] + step * scale * _GRAD_SCALE * grad[j]
                value += _LAMBDA * (1.0 - value)
                u[n] = min(2.0, max(0.5, value))
    return ArrangeWeights.from_dict({n: base[n] * u[n] for n in names})


class WeightLearner:
    """从“选了谁、没选谁”的历史里学习代价权重：每次选择入库后对全部历史重放。

    历史以数值向量保存（最近 ``HISTORY_CAP`` 条），权重 = ``fit_weights(历史)``，
    因此同一份历史总得到同一组权重（确定性），重开程序后也一致。
    φ 取候选的 ``cost_breakdown``（未加权的分项代价）。
    """

    def __init__(
        self,
        *,
        eta: float = 0.25,
        decay: float = 0.005,
        conn: sqlite3.Connection | None = None,
    ) -> None:
        # decay 参数保留以兼容旧签名；回拉强度现由模块常量 _LAMBDA 决定
        del decay
        self._defaults = ArrangeWeights().to_dict()
        self._eta = eta
        self._conn = conn
        self._history: list[Choice] = []
        self._w = dict(self._defaults)
        self._load()

    def _load(self) -> None:
        if self._conn is None:
            return
        rows = self._conn.execute(
            "SELECT ts, chosen, skipped, gain FROM choices ORDER BY id"
        ).fetchall()
        self._history = [
            Choice(json.loads(c), json.loads(s), float(ts), float(g)) for ts, c, s, g in rows
        ]
        if self._history:
            self._w = self._refit()

    @staticmethod
    def _vec(cand: LayoutCandidate) -> dict[str, float]:
        """提取候选的归一化特征向量（含 overlap 遮挡项），丢弃非数值字段。"""
        return {n: float(cand.cost_breakdown.get(n, 0.0)) for n in _WEIGHT_NAMES}

    @property
    def weights(self) -> ArrangeWeights:
        """当前权重。"""
        return ArrangeWeights.from_dict(self._w)

    @property
    def history_size(self) -> int:
        """当前保留的历史条数。"""
        return len(self._history)

    def update(
        self,
        chosen: LayoutCandidate,
        skipped: Sequence[LayoutCandidate],
        gain: float = 1.0,
        now: float | None = None,
    ) -> ArrangeWeights:
        """记录一次选择，并对全部历史重放得到新权重；``gain`` 为信号强度倍率。"""
        if not skipped or gain <= 0.0:
            return self.weights
        ts = time.time() if now is None else now
        return self.add_choice(Choice(self._vec(chosen), [self._vec(c) for c in skipped], ts, gain))

    def add_choice(self, choice: Choice) -> ArrangeWeights:
        """直接加入一条数值样本（日常观察用），并重放历史。"""
        return self.add_choices([choice])

    def add_choices(self, choices: Sequence[Choice]) -> ArrangeWeights:
        """批量加入数值样本（问卷导入用），只重放一次；无有效落选者或 gain<=0 的会被跳过。"""
        valid = [c for c in choices if c.skipped and c.gain > 0.0]
        if not valid:
            return self.weights
        if self._conn is None:
            staged = self.stage_choices(valid)
        else:
            with self._conn:  # 异常时整体回滚，成功时一并提交
                staged = self.stage_choices(valid)
        self.publish(staged)
        return self.weights

    def stage_choices(self, valid: Sequence[Choice]) -> tuple[list[Choice], dict[str, float]]:
        """算出加入 ``valid`` 后的新历史与权重，并执行 SQL（不提交）。

        为什么拆开：调用方可把它和别的表写入放进同一个事务，提交成功后再 ``publish``；
        任何一步失败，数据库回滚、内存保持原样。
        """
        new_history = [*self._history, *valid][-HISTORY_CAP:]
        new_w = self._refit(new_history)
        if self._conn is not None:
            self._conn.executemany(
                "INSERT INTO choices(ts, chosen, skipped, gain) VALUES (?, ?, ?, ?)",
                [(c.timestamp, json.dumps(c.chosen), json.dumps(c.skipped), c.gain) for c in valid],
            )
            self._conn.execute(
                "DELETE FROM choices WHERE id <= (SELECT MAX(id) FROM choices) - ?",
                (HISTORY_CAP,),
            )
            self._write_weights(new_w)
        return new_history, new_w

    def publish(self, staged: tuple[list[Choice], dict[str, float]]) -> None:
        """事务提交成功后，把暂存的历史与权重换进内存。"""
        self._history, self._w = staged

    @property
    def cold_start_alpha(self) -> float:
        """拟合结果的采信比例 ``n / COLD_START_SAMPLES``（封顶 1）。"""
        return self._alpha(len(self._history))

    @staticmethod
    def _alpha(n: int) -> float:
        return min(1.0, n / COLD_START_SAMPLES)

    def _refit(self, history: Sequence[Choice] | None = None) -> dict[str, float]:
        """重放历史并按冷启动比例与默认权重平滑：``w = (1-α)·默认 + α·拟合``。

        为什么平滑：样本很少时拟合结果噪声大，一两次误操作就会把权重推到极端；
        随样本增多 α 升到 1，平滑自然消失。``fit_weights`` 本身不变。
        """
        hist = self._history if history is None else history
        fitted = fit_weights(hist, eta=self._eta).to_dict()
        a = self._alpha(len(hist))
        return {n: (1.0 - a) * self._defaults[n] + a * fitted[n] for n in self._defaults}

    def _write_weights(self, weights: Mapping[str, float]) -> None:
        """只执行 SQL，不提交；由调用方的事务统一提交或回滚。"""
        assert self._conn is not None
        self._conn.executemany(
            "INSERT OR REPLACE INTO weights(name, value) VALUES (?, ?)", list(weights.items())
        )

    def _save(self) -> None:
        if self._conn is None:
            return
        with self._conn:
            self._write_weights(self._w)

    def reset(self) -> None:
        """恢复默认权重并清空选择历史（M17）。"""
        self._w = dict(self._defaults)
        self._history = []
        if self._conn is not None:
            self._conn.execute("DELETE FROM weights")
            self._conn.execute("DELETE FROM choices")
            self._conn.commit()

    def prune_before(self, cutoff: float) -> int:
        """删除 ``ts < cutoff`` 的选择历史并同步重算权重，返回删除条数。"""
        if self._conn is None:
            before = len(self._history)
            self._history = [c for c in self._history if c.timestamp >= cutoff]
            removed = before - len(self._history)
            if removed > 0:
                self._w = self._refit() if self._history else dict(self._defaults)
            return removed
        with self._conn:
            removed, staged = self.stage_prune(cutoff)
        if staged is not None:
            self.publish(staged)
        return removed

    def stage_prune(
        self, cutoff: float
    ) -> tuple[int, tuple[list[Choice], dict[str, float]] | None]:
        """执行剪裁 SQL（不提交），返回删除条数与待发布的新历史/权重（无删除时为 None）。"""
        assert self._conn is not None
        removed = max(
            0, int(self._conn.execute("DELETE FROM choices WHERE ts < ?", (cutoff,)).rowcount)
        )
        if removed <= 0:
            return 0, None
        rows = self._conn.execute(
            "SELECT ts, chosen, skipped, gain FROM choices ORDER BY id"
        ).fetchall()
        history = [
            Choice(json.loads(c), json.loads(s), float(ts), float(g)) for ts, c, s, g in rows
        ]
        if history:
            new_w = self._refit(history)
            self._write_weights(new_w)
        else:
            new_w = dict(self._defaults)
            self._conn.execute("DELETE FROM weights")
        return removed, (history, new_w)


# ---------------------------------------------------------------------------
# 组合
# ---------------------------------------------------------------------------


def default_db_path() -> Path:
    """``%LOCALAPPDATA%\\AdaptiveWM\\learn.db``；非 Windows 回退到 ``~/.local/share``。"""
    base = os.environ.get("LOCALAPPDATA")
    root = Path(base) if base else Path.home() / ".local" / "share"
    return root / "AdaptiveWM" / "learn.db"


class LearnerBusyError(RuntimeError):
    """主线程写回等 Learner 锁超时（后台线程正占用）；与数据库锁冲突同样处理。"""


class Learner:
    """组合前台追踪、场景记忆、侧边先验与权重学习，实现 ``LearnerSlot``。"""

    def __init__(
        self,
        path: str | os.PathLike[str] | None = None,
        *,
        clock: Callable[[], float] = time.time,
        enabled: bool = True,
        eta: float = 0.25,
        observe_enabled: bool = True,
    ) -> None:
        self._clock = clock
        self.enabled = enabled
        self.observe_enabled = observe_enabled  # 日常摆放观察的总开关
        self._paused_until = 0.0
        self._recent_apps: list[tuple[float, str, float, tuple[str, ...]]] = []
        self._conn = _connect(path if path is not None else default_db_path())
        self._lock = threading.RLock()
        self.focus = FocusTracker()
        self.scenes = SceneMemory(self._conn)
        self.weights_learner = WeightLearner(eta=eta, conn=self._conn)
        self.observations = ObservationStore(self._conn)
        row = self._conn.execute("SELECT state FROM focus_state WHERE id = 1").fetchone()
        if row is not None:
            self.focus.load_state(json.loads(row[0]))

    @contextmanager
    def _writeback_lock(self) -> Iterator[None]:
        """主线程写回用的带超时加锁；后台路径仍直接 ``with self._lock`` 无限等待。"""
        if not self._lock.acquire(timeout=WRITEBACK_LOCK_TIMEOUT_S):
            raise LearnerBusyError(f"学习器忙，等待 {WRITEBACK_LOCK_TIMEOUT_S:g}s 后放弃写回")
        try:
            yield
        finally:
            self._lock.release()

    # --- 记录接口 ---

    def record_focus(self, app_id: str, now: float | None = None) -> None:
        """记录前台切换并持久化追踪状态。"""
        if not self.enabled:
            return
        with self._lock:
            # 在完整副本（含当前应用与切换起点）上推进，写库提交后才替换，失败则原状态不动
            staged = copy.deepcopy(self.focus)
            staged.record_focus(app_id, self._clock() if now is None else now)
            with self._conn:
                self._conn.execute(
                    "INSERT OR REPLACE INTO focus_state(id, state) VALUES (1, ?)",
                    (json.dumps(staged.export_state(), ensure_ascii=False),),
                )
            self.focus = staged

    def record_choice(
        self,
        chosen: LayoutCandidate,
        skipped: Sequence[LayoutCandidate],
        signal: Signal = Signal.PREVIEW_PICK,
    ) -> ArrangeWeights:
        """记录一次候选选择；信号越强步长越大，默认接受不更新。"""
        with self._writeback_lock():
            if not self.enabled:
                return self.weights_learner.weights
            return self.weights_learner.update(chosen, skipped, _SIGNAL_GAIN[signal])

    def record_side(self, app_id: str, side: str, now: float | None = None) -> None:
        """记录用户确认 ``app_id`` 停靠在某侧（带每日衰减的计数）。"""
        if not self.enabled or side not in _VALID_SIDES:
            return
        t = self._clock() if now is None else now
        with self._writeback_lock():
            current = self._side_count(app_id, side, t)
            with self._conn:
                self._conn.execute(
                    "INSERT OR REPLACE INTO sides(app_id, side, count, updated)"
                    " VALUES (?, ?, ?, ?)",
                    (app_id, side, current + 1.0, t),
                )

    def record_scene(
        self,
        app_ids: Sequence[str],
        work_area: Rect,
        dpi: int,
        rects: Mapping[str, Rect],
        now: float | None = None,
    ) -> None:
        """保存用户确认后的场景布局（以工作区尺寸作为分辨率键）。"""
        if not self.enabled:
            return
        key = scene_key(app_ids, (work_area.width, work_area.height), dpi)
        norm = {a: normalize_rect(r, work_area) for a, r in rects.items()}
        with self._writeback_lock():
            self.scenes.put(key, norm, now=self._clock() if now is None else now)

    def _side_count(self, app_id: str, side: str, now: float) -> float:
        row = self._conn.execute(
            "SELECT count, updated FROM sides WHERE app_id = ? AND side = ?", (app_id, side)
        ).fetchone()
        if row is None:
            return 0.0
        dt = max(0.0, now - float(row[1]))
        return float(row[0]) * 0.5 ** (dt / _SIDE_HALF_LIFE_S)

    def clear_all(self) -> None:
        """一键清除全部学习数据（含内存中的追踪状态与权重）。"""
        with self._lock:
            for table in _TABLES:
                self._conn.execute(f"DELETE FROM {table}")
            self._conn.commit()
            self.focus = FocusTracker()
            self.weights_learner.reset()
            self._recent_apps.clear()

    def prune_expired(self, retention_days: int, now: float | None = None) -> int:
        """清理超过 ``retention_days`` 天的过期学习样本；``retention_days <= 0`` 不清理。"""
        if retention_days <= 0:
            return 0
        current = self._clock() if now is None else float(now)
        cutoff = current - retention_days * 86400.0
        with self._lock:
            focus = copy.deepcopy(self.focus)
            staged_weights = None
            with self._conn:  # 全部清理同一事务；失败整体回滚，内存状态不变
                removed = self.observations.prune_expired(retention_days, now=current, commit=False)
                w_removed, staged_weights = self.weights_learner.stage_prune(cutoff)
                removed += w_removed
                removed += max(
                    0,
                    int(
                        self._conn.execute(
                            "DELETE FROM scenes WHERE updated < ?", (cutoff,)
                        ).rowcount
                    ),
                )
                removed += max(
                    0,
                    int(
                        self._conn.execute(
                            "DELETE FROM sides WHERE updated < ?", (cutoff,)
                        ).rowcount
                    ),
                )
                removed_focus = focus.prune_before(cutoff)
                if removed_focus > 0:
                    removed += removed_focus
                    if focus.is_empty():
                        self._conn.execute("DELETE FROM focus_state")
                    else:
                        self._conn.execute(
                            "INSERT OR REPLACE INTO focus_state(id, state) VALUES (1, ?)",
                            (json.dumps(focus.export_state(), ensure_ascii=False),),
                        )
            self.focus = focus
            if staged_weights is not None:
                self.weights_learner.publish(staged_weights)
            self._recent_apps = [item for item in self._recent_apps if item[0] >= cutoff]
            return removed

    # --- 日常摆放观察（隐式学习） ---

    def pause(self, seconds: float, now: float | None = None) -> None:
        """暂停观察学习 ``seconds`` 秒（0 表示立刻恢复）。"""
        t = self._clock() if now is None else now
        self._paused_until = t + max(0.0, seconds) if seconds > 0 else 0.0

    def observing(self, now: float | None = None) -> bool:
        """当前是否应当采集/学习日常摆放。"""
        t = self._clock() if now is None else now
        return self.enabled and self.observe_enabled and t >= self._paused_until

    def recent_observations(
        self, limit: int = 20, app_hash: str | None = None
    ) -> list[Observation]:
        """最近的观察样本（新的在前），供重复摆法判断。"""
        with self._lock:
            return self.observations.recent(limit, app_hash)

    def record_observation(self, obs: Observation, now: float | None = None) -> bool:
        """把一条日常摆放样本入库并纳入权重学习；暂停/关闭时丢弃，返回是否采纳。"""
        if not self.observing(now):
            return False
        with self._lock:
            choice = Choice(obs.chosen, obs.skipped, obs.ts, obs.gain)
            valid = choice.skipped and choice.gain > 0.0
            with self._conn:  # 观察、选择、权重同一事务；任一步失败整体回滚
                self.observations.add(obs, commit=False)
                staged = self.weights_learner.stage_choices([choice]) if valid else None
            if staged is not None:
                self.weights_learner.publish(staged)
            self._recent_apps.append((obs.ts, obs.kind, obs.gain, obs.app_ids))
            del self._recent_apps[:-RECENT_KEEP]
        return True

    def import_survey_jsonl(self, path: str | os.PathLike[str]) -> int:
        """把问卷结果文件灌进学习器，返回导入的样本数（冷启动用）。"""
        from wm.observe.importer import survey_choices

        choices = survey_choices(Path(path))
        with self._lock:
            self.weights_learner.add_choices(choices)
        return len(choices)

    def recent_summary(self, limit: int = 5) -> dict[str, Any]:
        """“最近学到了什么”：只含数字、gain、时间戳与 app_id，不含标题/截图。

        ``weight_ratio`` 是当前权重相对默认值的倍率；``recent`` 是本次运行里最近采纳的样本。
        """
        with self._lock:
            weights = self.weights_learner.weights.to_dict()
            base = ArrangeWeights().to_dict()
            return {
                "observe_enabled": self.observe_enabled,
                "paused_until": self._paused_until,
                "observations": self.observations.count(),
                "samples": self.weights_learner.history_size,
                "alpha": self.weights_learner.cold_start_alpha,
                "weight_ratio": {n: round(weights[n] / base[n], 3) for n in base if base[n]},
                "recent": [
                    {"ts": ts, "kind": kind, "gain": round(gain, 3), "app_ids": list(apps)}
                    for ts, kind, gain, apps in reversed(self._recent_apps[-limit:])
                ],
            }

    def close(self) -> None:
        """关闭数据库连接。"""
        with self._lock:
            self._conn.close()

    # --- LearnerSlot ---

    def get_weights(self) -> ArrangeWeights:
        """当前学习后的权重（关闭时返回默认值）。"""
        if not self.enabled:
            return ArrangeWeights()
        return self.weights_learner.weights

    def get_associations(self, app_ids: Sequence[str]) -> dict[tuple[str, str], float]:
        """给定应用之间两两的切换关联度（仅返回 >0 的）。"""
        if not self.enabled:
            return {}
        now = self._clock()
        ids = list(dict.fromkeys(app_ids))
        out: dict[tuple[str, str], float] = {}
        with self._lock:
            for i, a in enumerate(ids):
                for b in ids[i + 1 :]:
                    value = self.focus.association(a, b, now)
                    if value > 0.0:
                        out[(a, b)] = value
        return out

    def get_preferred_sides(self, app_ids: Sequence[str]) -> dict[str, str]:
        """衰减后计数 ≥5 的最高频侧边才生效。"""
        if not self.enabled:
            return {}
        now = self._clock()
        out: dict[str, str] = {}
        with self._lock:
            for app_id in dict.fromkeys(app_ids):
                counts = {s: self._side_count(app_id, s, now) for s in _VALID_SIDES}
                best = max(counts, key=lambda s: counts[s])
                if counts[best] >= _SIDE_MIN_COUNT:
                    out[app_id] = best
        return out

    def get_scene_rects(
        self,
        app_ids: Sequence[str],
        work_area: Rect,
        dpi: int,
    ) -> dict[str, Rect]:
        """命中场景记忆时，把归一化矩形还原为当前工作区的像素矩形。"""
        if not self.enabled:
            return {}
        key = scene_key(app_ids, (work_area.width, work_area.height), dpi)
        with self._lock:
            norm = self.scenes.get(key)
        if norm is None:
            return {}
        return {a: denormalize_rect(r, work_area) for a, r in norm.items() if a in set(app_ids)}
