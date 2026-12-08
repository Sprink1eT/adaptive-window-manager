"""动效工具：统一时长 / 缓动曲线，并尊重 Windows 的“动画效果”开关。

规则（写在设计文档里，这里是实现）：

- 时长只用 ``tokens.MOTION`` 里的四档，缓动只用 ``tokens.EASING`` 里的三条。
- 用户在“设置 → 辅助功能 → 视觉效果 → 动画效果”里关闭动画后，``animations_enabled()`` 返回
  ``False``，所有动画直接跳到终点（``make_animation`` 把时长设成 0）。
"""

from __future__ import annotations

import sys
import time
from collections.abc import Callable
from typing import Final

from PySide6.QtCore import QEasingCurve, QObject, QPointF, Qt, QTimer, QVariantAnimation

from wm.ui.tokens import (
    EASING,
    MOTION,
    SPRING,
    SPRING_BOUNCY,
    SPRING_EFFECTS,
    SPRING_REST,
    SPRING_SPATIAL,
)

_SPI_GETCLIENTAREAANIMATION = 0x1042

# M3 弹簧令牌分三类；档位名见 tokens.py（spatial/effects：fast/default/slow，bouncy：soft/strong）
_SPRING_TABLES: Final[dict[str, dict[str, tuple[float, float, float]]]] = {
    "spatial": SPRING_SPATIAL,
    "effects": SPRING_EFFECTS,
    "bouncy": SPRING_BOUNCY,
}

# 用户动画速度档（``Settings.motion_style_speed``）→ 时长 / 弹簧响应倍率。
# 只缩放我们自己的动画；真实窗口落位始终一次完成，不受此倍率影响。
SPEED_SCALES: Final[dict[str, float]] = {
    "fast": 0.6,  # 快速
    "normal": 1.0,  # 适中（默认）
    "lavish": 1.6,  # 华丽
}

# 效果弹簧跑的是 0–1 的归一化透明度 / 颜色，像素级的 SPRING_REST 会粗到一帧就“到位”，
# 淡入淡出会在约 0.7 处直接跳到终点；按比例缩小静止阈值，保证部分透明度的过渡真的播完。
_EFFECT_REST: Final[tuple[float, float]] = (0.005, 0.05)


def animations_enabled() -> bool:
    """系统是否允许界面动画（非 Windows 或查询失败时默认允许）。"""
    if sys.platform != "win32":
        return True
    try:
        import ctypes

        flag = ctypes.c_int(1)
        ok = ctypes.windll.user32.SystemParametersInfoW(
            _SPI_GETCLIENTAREAANIMATION, 0, ctypes.byref(flag), 0
        )
        return bool(flag.value) if ok else True
    except Exception:  # 查询失败不能影响界面
        return True


def easing(kind: str = "decelerate") -> QEasingCurve:
    """按令牌名返回 Fluent 缓动曲线（三次贝塞尔）。"""
    x1, y1, x2, y2 = EASING[kind]
    curve = QEasingCurve(QEasingCurve.Type.BezierSpline)
    curve.addCubicBezierSegment(QPointF(x1, y1), QPointF(x2, y2), QPointF(1.0, 1.0))
    return curve


def duration(name: str = "fast") -> int:
    """按令牌名取时长（毫秒）；系统关闭动画时返回 0。"""
    return MOTION[name] if animations_enabled() else 0


def make_animation(
    parent: QObject,
    start: float,
    end: float,
    *,
    speed: str = "fast",
    curve: str = "decelerate",
) -> QVariantAnimation:
    """创建一个 ``start → end`` 的数值动画（调用方连接 ``valueChanged`` 并 ``start()``）。"""
    anim = QVariantAnimation(parent)
    anim.setStartValue(float(start))
    anim.setEndValue(float(end))
    anim.setDuration(duration(speed))
    anim.setEasingCurve(easing(curve))
    return anim


# ---------------------------------------------------------------------------
# 弹簧 + 统一帧时钟
# ---------------------------------------------------------------------------

FRAME_MS = 16  # 约 60 Hz；全局只有一个计时器
_MAX_DT = 0.05  # 卡顿时一帧最多推进 50 ms，避免弹簧爆炸


class Spring:
    """一维阻尼弹簧：中途换目标时保留当前速度，所以连按快捷键不会“急刹再起步”。

    用半隐式欧拉并按 ≤ 4 ms 的子步积分，``snappy/smooth/gentle`` 三组参数在 60 Hz 下都稳定。
    """

    def __init__(
        self,
        value: float = 0.0,
        preset: str = "smooth",
        *,
        rest: tuple[float, float] | None = None,
    ) -> None:
        self.stiffness, self.damping, self.mass = SPRING[preset]
        self.rest = rest or SPRING_REST
        self.value = float(value)
        self.velocity = 0.0
        self.target = float(value)

    def retarget(self, target: float) -> None:
        """换目标，速度保持不变。"""
        self.target = float(target)

    def snap(self, value: float | None = None) -> None:
        """直接跳到 ``value``（缺省为当前目标）并清零速度。"""
        self.value = self.target if value is None else float(value)
        if value is not None:
            self.target = self.value
        self.velocity = 0.0

    @property
    def at_rest(self) -> bool:
        pos_eps, vel_eps = self.rest
        return abs(self.target - self.value) < pos_eps and abs(self.velocity) < vel_eps

    def step(self, dt: float) -> float:
        """推进 ``dt`` 秒，返回新值；静止后自动贴住目标。"""
        dt = min(max(dt, 0.0), _MAX_DT)
        n = max(1, int(dt / 0.004) + 1)
        h = dt / n
        for _ in range(n):
            accel = (
                -self.stiffness * (self.value - self.target) - self.damping * self.velocity
            ) / self.mass
            self.velocity += accel * h
            self.value += self.velocity * h
        if self.at_rest:
            self.snap()
        return self.value


def make_spring(kind: str = "spatial", size: str = "default", value: float = 0.0) -> Spring:
    """按 M3 弹簧令牌构造 ``Spring``：``kind`` 是 spatial / effects / bouncy，``size`` 是表内档位。

    位置 / 尺寸用 spatial，透明度 / 颜色用 effects，需要明显弹性时用 bouncy；
    effects 弹簧按 0–1 归一化值配更紧的静止阈值，避免淡入淡出提前跳到终点。
    未知组合直接报错，避免动画悄悄用了错误的刚度。
    """
    table = _SPRING_TABLES.get(kind)
    if table is None or size not in table:
        raise ValueError(f"未知弹簧令牌：{kind!r}/{size!r}（可选 {sorted(_SPRING_TABLES)}）")
    spring = Spring(value, rest=_EFFECT_REST if kind == "effects" else None)
    spring.stiffness, spring.damping, spring.mass = table[size]
    return spring


def speed_scale(speed: str = "normal") -> float:
    """动画速度档 → 时长 / 弹簧响应倍率（快 0.6×、适中 1×、华丽 1.6×）。

    非法值按 1× 处理：设置文件手改坏了也不该让动画停摆（``Settings.validate`` 也会兜底）。
    """
    return SPEED_SCALES.get(speed, SPEED_SCALES["normal"])


class FrameClock(QObject):
    """全局唯一的 16 ms 帧时钟：订阅者拿到 ``dt``（秒）；无人订阅时自动停表，不空转。"""

    _instance: FrameClock | None = None

    def __init__(self) -> None:
        super().__init__()
        self._subs: dict[int, Callable[[float], None]] = {}
        self._next_id = 1
        self._timer = QTimer(self)
        self._timer.setInterval(FRAME_MS)
        self._timer.setTimerType(Qt.TimerType.PreciseTimer)
        self._timer.timeout.connect(self._tick)
        self._last = time.perf_counter()
        self._slow_frames = 0
        self.degraded = False  # 连续掉帧后置位，调用方据此降级为纯淡入淡出

    @classmethod
    def shared(cls) -> FrameClock:
        if cls._instance is None:
            cls._instance = FrameClock()
        return cls._instance

    def subscribe(self, callback: Callable[[float], None]) -> int:
        sid = self._next_id
        self._next_id += 1
        self._subs[sid] = callback
        if not self._timer.isActive():
            self._last = time.perf_counter()
            self._timer.start()
        return sid

    def unsubscribe(self, sid: int) -> None:
        self._subs.pop(sid, None)
        if not self._subs:
            self._timer.stop()

    def _tick(self) -> None:
        now = time.perf_counter()
        dt = now - self._last
        self._last = now
        # 连续 10 帧平均 > 25 ms 视为跟不上，降级（不会自动恢复，直到下次启动）
        self._slow_frames = self._slow_frames + 1 if dt > 0.025 else 0
        if self._slow_frames >= 10:
            self.degraded = True
        for sid, cb in list(self._subs.items()):
            if sid in self._subs:
                cb(dt)


def rich_motion() -> bool:
    """是否播放位移 / 弹簧类动画（系统关动画、远程会话、已掉帧降级时为 False，只留淡入淡出）。"""
    if not animations_enabled():
        return False
    if sys.platform == "win32":
        try:
            import ctypes

            if ctypes.windll.user32.GetSystemMetrics(0x1000):  # SM_REMOTESESSION
                return False
        except Exception:  # noqa: BLE001
            pass
    return not FrameClock.shared().degraded


def stagger_delay(index: int, count: int) -> float:
    """第 ``index`` 个元素的启动延迟（秒）：每个 24 ms，总延迟封顶 120 ms。"""
    if count <= 1:
        return 0.0
    step = min(MOTION["stagger"], MOTION["stagger_cap"] / (count - 1))
    return index * step / 1000.0


class RectSpring:
    """矩形弹簧：左 / 上 / 右 / 下四条边各一个弹簧，可错峰启动（“按角重建”）。"""

    # 四条边的启动顺序：左上角先走，右下角最后（每步 stagger）
    _EDGE_ORDER = (0, 1, 2, 3)  # left, top, right, bottom

    def __init__(self, rect: tuple[float, float, float, float], preset: str = "smooth") -> None:
        self._edges = [Spring(v, preset) for v in rect]
        self._delay = [0.0, 0.0, 0.0, 0.0]

    def retarget(self, rect: tuple[float, float, float, float], *, stagger: bool = True) -> None:
        for i, (spring, v) in enumerate(zip(self._edges, rect, strict=True)):
            spring.retarget(v)
            self._delay[i] = stagger_delay(i, 4) if stagger else 0.0

    def snap(self, rect: tuple[float, float, float, float] | None = None) -> None:
        for i, spring in enumerate(self._edges):
            spring.snap(None if rect is None else rect[i])
            self._delay[i] = 0.0

    @property
    def at_rest(self) -> bool:
        return all(s.at_rest for s in self._edges) and not any(self._delay)

    @property
    def value(self) -> tuple[float, float, float, float]:
        e = self._edges
        return e[0].value, e[1].value, e[2].value, e[3].value

    def step(self, dt: float) -> tuple[float, float, float, float]:
        for i, spring in enumerate(self._edges):
            if self._delay[i] > 0:
                self._delay[i] = max(0.0, self._delay[i] - dt)
                continue
            spring.step(dt)
        return self.value
