"""动效工具：统一时长 / 缓动曲线，并尊重 Windows 的“动画效果”开关。

规则（写在设计文档里，这里是实现）：

- 时长只用 ``tokens.MOTION`` 里的四档，缓动只用 ``tokens.EASING`` 里的三条。
- 用户在“设置 → 辅助功能 → 视觉效果 → 动画效果”里关闭动画后，``animations_enabled()`` 返回
  ``False``，所有动画直接跳到终点（``make_animation`` 把时长设成 0）。
"""

from __future__ import annotations

import sys

from PySide6.QtCore import QEasingCurve, QObject, QPointF, QVariantAnimation

from wm.ui.tokens import EASING, MOTION

_SPI_GETCLIENTAREAANIMATION = 0x1042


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
