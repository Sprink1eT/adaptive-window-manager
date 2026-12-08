"""图库用：在虚拟屏幕右缘摆出边缘条某一阶段的静止外观（不跑动画，截图可复现）。"""

from __future__ import annotations

from wm.ui.edge_capsule import EdgeCapsule
from wm.ui.edge_capsule_logic import CapsulePhase, DockState
from wm.ui.geometry import ScreenGeom


def preview_capsule(phase: CapsulePhase) -> EdgeCapsule:
    """虚拟 1920×1080 屏幕上的边缘条，直接落在 ``phase`` 阶段。"""
    screen = ScreenGeom(0, 0, 1920, 1080, 1.0)
    cap = EdgeCapsule()
    cap.configure([screen], screen, DockState("right", 0.5), 0)
    cap._phase = phase  # noqa: SLF001 - 同模块：跳过动画直接落在目标阶段
    cap._snap_all(phase)  # noqa: SLF001
    cap._retarget_geometry()  # noqa: SLF001
    cap._stop_animation()  # noqa: SLF001
    cap._apply()  # noqa: SLF001
    return cap
