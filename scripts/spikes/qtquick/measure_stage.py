"""舞台层场景测量：Qt Quick 与 QPainter 两种实现跑同一段制图动画，输出同一组指标。

不依赖界面层窗口：单独跑一个 stage 场景时，进程里没有预热过的 QML 引擎 / D3D 设备，
``first_frame_ms`` 就是接近冷启动的“创建浮层到首帧”延迟。
"""

from __future__ import annotations

import ctypes
import json
import os
import subprocess
import sys
import time
from ctypes import wintypes
from pathlib import Path
from typing import Any

import main as spike_main
import stage_common as sc
from PySide6.QtCore import Qt, QTimer
from PySide6.QtGui import QGuiApplication
from PySide6.QtWidgets import QApplication, QLabel, QWidget
from stage_qpainter import PainterStage
from stage_qquick import QuickStage
from stats import GpuSampler, summarize

HERE = Path(__file__).resolve().parent
TAIL_GRACE_S = 0.3
_GWL_EXSTYLE = -20
_EX_BITS = {"transparent": 0x20, "topmost": 0x8, "noactivate": 0x08000000, "layered": 0x80000}
PROBE_RECT = (300, 300, 240, 120)


def _make_click_target() -> QWidget:
    """放在浮层正下方的普通窗口：若浮层真的穿透，屏幕点命中测试应落在它身上。"""
    w = QLabel("click-through target")
    w.setWindowFlags(Qt.WindowType.WindowStaysOnTopHint | Qt.WindowType.FramelessWindowHint)
    w.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)
    w.setGeometry(*PROBE_RECT)
    w.show()
    return w


def _root_hwnd_at(x: int, y: int) -> int:
    user32 = ctypes.windll.user32
    user32.WindowFromPoint.restype = wintypes.HWND
    hwnd = user32.WindowFromPoint(wintypes.POINT(x, y))
    user32.GetAncestor.restype = wintypes.HWND
    return int(user32.GetAncestor(hwnd, 2) or 0)  # GA_ROOT


def _exstyle_report(hwnd: int) -> dict[str, Any]:
    value = ctypes.windll.user32.GetWindowLongW(wintypes.HWND(hwnd), _GWL_EXSTYLE) & 0xFFFFFFFF
    return {"exstyle": hex(value), **{k: bool(value & bit) for k, bit in _EX_BITS.items()}}


def _save_shot(app: QApplication, kind: str) -> None:
    spike_main.DEBUG_DIR.mkdir(parents=True, exist_ok=True)
    pix = QGuiApplication.primaryScreen().grabWindow(0)
    pix.save(str(spike_main.DEBUG_DIR / f"{kind}.png"))


def _make_stage(kind: str, particles: int) -> QuickStage | PainterStage:
    atlas = sc.make_glyph_atlas(spike_main.DEBUG_DIR / "glyph-atlas.png")
    return (
        QuickStage(particles, atlas) if kind == "stage-qquick" else PainterStage(particles, atlas)
    )


def run_stage(
    app: QApplication, kind: str, seconds: float, particles: int, shot: bool = False
) -> dict[str, Any]:
    """一次完整演出：创建 → 动画 → 静止，期间并行测 DWM 合成节奏与点击穿透。"""
    target = _make_click_target()
    app.processEvents()
    fg_before = ctypes.windll.user32.GetForegroundWindow()
    dwm = subprocess.Popen(
        [sys.executable, str(HERE / "dwm_probe.py"), str(seconds)],
        stdout=subprocess.PIPE,
        text=True,
    )
    gpu = GpuSampler(os.getpid(), int(seconds))
    gpu.start()
    cpu0, wall0 = time.process_time(), time.perf_counter()
    stage = _make_stage(kind, particles)
    result: dict[str, Any] = {"scenario": kind, "particles": particles}

    def check_click_through() -> None:
        hit = _root_hwnd_at(PROBE_RECT[0] + 20, PROBE_RECT[1] + 20)
        result["click_through"] = hit == int(target.winId())
        result["focus_kept"] = ctypes.windll.user32.GetForegroundWindow() == fg_before
        result.update(_exstyle_report(stage.hwnd()))

    stage.start()
    QTimer.singleShot(1000, check_click_through)
    if shot:  # 动画中段截一张全屏图（只写 debug 目录）
        QTimer.singleShot(3200, lambda: _save_shot(app, kind))
    QTimer.singleShot(int(seconds * 1000), app.quit)
    app.exec()
    cpu = time.process_time() - cpu0
    wall = time.perf_counter() - wall0
    t0_ns = stage.created_ns
    stamps = list(stage.stamps_ns)
    # 以动画“播完”的时刻为界：之后再给 0.3 s 宽限，宽限之外还有帧说明渲染循环没停
    cut = (stage.finished_ns or t0_ns + int(seconds * 1e9)) + int(TAIL_GRACE_S * 1e9)
    anim = [s for s in stamps if s <= cut]
    tail = [s for s in stamps if s > cut]
    result["finished_after_ms"] = (
        round((stage.finished_ns - t0_ns) / 1e6) if stage.finished_ns else None
    )
    refresh = QGuiApplication.primaryScreen().refreshRate()
    result.update(summarize(anim, refresh))
    result["first_frame_ms"] = (
        round((getattr(stage, "first_done_ns", 0) or stamps[0] - 0) / 1e6 - t0_ns / 1e6, 1)
        if stamps
        else None
    )
    result["tail_frames"] = len(tail)
    result["cpu_pct"] = round(100 * cpu / wall, 1)
    result["gpu_pct"] = gpu.mean()
    dwm_out, _ = dwm.communicate(timeout=30)
    dwm_row = json.loads(dwm_out.strip().splitlines()[-1]) if dwm_out.strip() else {}
    result.update({f"dwm_{k}": v for k, v in dwm_row.items() if k != "frames"})
    result["refresh_hz"] = refresh
    stage.close() if kind == "stage-qquick" else stage.close_stage()
    target.close()
    return result
