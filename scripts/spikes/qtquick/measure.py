"""任务 70 帧时间测量：每个场景输出一行 JSON。

用法::

    uv run python scripts/spikes/qtquick/measure.py --seconds 10 --scenario idle
    uv run python scripts/spikes/qtquick/measure.py --seconds 10 --scenario all --material acrylic

场景：idle / slider（分段控件每 0.5 s 切一次）/ drag / spring（界面层）；
stage-qquick / stage-qpainter（全屏舞台层制图动画，两种实现同一时间轴，
``--particles`` 控制字符数）。渲染后端用环境变量 ``QSG_RHI_BACKEND=d3d11|opengl`` 切换。

字段说明：``frames`` 为预热 1 s 之后的帧数；``p50/p95/p99_ms`` 为相邻帧间隔分位数
（>250 ms 的间隔视为动画间的空闲间隙，单独计入 ``idle_gaps`` 不进分位数）；
``first_s/last_s`` 为首/末帧距测量起点的秒数（idle 场景 last_s 应 ≈ 0 或无帧）；
拖动场景另输出 ``move_p50/p95/p99_ms``（SetWindowPos + DwmFlush 循环的间隔）；
``dropped`` 为间隔 > 1.5 × 显示器刷新周期的次数，``over_60fps_budget`` 为间隔 > 25 ms
（连 60 Hz 预算都超 1.5 倍）的次数；``cpu_pct`` 为本进程 CPU 时间 / 墙钟（单核 = 100）；
``gpu_pct`` 为本进程各 GPU 引擎利用率之和（typeperf，粗略）。
"""

from __future__ import annotations

import argparse
import ctypes
import json
import logging
import math
import sys
import time
from ctypes import wintypes
from typing import Any

import main as spike_main
from measure_stage import run_stage
from PySide6.QtCore import Qt, QTimer
from PySide6.QtQuick import QQuickWindow
from PySide6.QtWidgets import QApplication
from stats import GpuSampler, summarize

logger = logging.getLogger("spike.measure")
WARMUP_S = 1.0
SLIDER_PERIOD_MS = 500
DRAG_AMPLITUDE_PX = 300
SCENARIOS = ("idle", "slider", "drag", "spring", "stage-qquick", "stage-qpainter")
_SWP_NOSIZE_NOZORDER_NOACTIVATE = 0x0001 | 0x0004 | 0x0010


def _drive_slider(spike: spike_main.SpikeApp) -> QTimer:
    state = {"i": 0}

    def tick() -> None:
        state["i"] = (state["i"] + 1) % 3
        spike.bridge.setSegment(state["i"])

    timer = QTimer()
    timer.timeout.connect(tick)
    timer.start(SLIDER_PERIOD_MS)
    return timer


def _drive_drag(spike: spike_main.SpikeApp, fails: list[str], move_stamps: list[int]) -> QTimer:
    hwnd = wintypes.HWND(int(spike.window.winId()))
    base_x, base_y = spike.window.x(), spike.window.y()
    t0 = time.perf_counter()

    def tick() -> None:
        phase = (time.perf_counter() - t0) * 2 * math.pi / 2.0  # 每 2 s 一圈
        x = base_x + round(DRAG_AMPLITUDE_PX * math.sin(phase))
        y = base_y + round(DRAG_AMPLITUDE_PX / 2 * math.sin(2 * phase))
        ok = ctypes.windll.user32.SetWindowPos(
            hwnd, None, x, y, 0, 0, _SWP_NOSIZE_NOZORDER_NOACTIVATE
        )
        if not ok:
            fails.append(f"SetWindowPos 失败 target=({x},{y}) err={ctypes.GetLastError()}")
        # 等 DWM 合成一帧再继续：相邻返回的间隔 = 移动期间的合成帧间隔
        ctypes.windll.dwmapi.DwmFlush()
        move_stamps.append(time.perf_counter_ns())

    timer = QTimer()
    timer.timeout.connect(tick)
    timer.start(0)
    return timer


def run_scenario(spike: spike_main.SpikeApp, scenario: str, seconds: float) -> dict[str, Any]:
    """在事件循环里跑一个场景，返回 JSON 行内容。"""
    fails: list[str] = []
    move_stamps: list[int] = []
    result: dict[str, Any] = {}
    keep: list[Any] = []
    start_rect = (spike.window.x(), spike.window.y(), spike.window.width(), spike.window.height())
    gpu = GpuSampler(__import__("os").getpid(), int(seconds))

    def begin() -> None:
        spike.probe.reset()
        result["cpu0"], result["t0"] = time.process_time(), time.perf_counter()
        gpu.start()
        if scenario == "slider":
            keep.append(_drive_slider(spike))
        elif scenario == "drag":
            # 拖动 + 持续内容动画 = 最坏情况；单纯移动窗口不会让 Qt Quick 重绘（frames=0）
            spike.bridge.set_spring_demo(True)
            keep.append(_drive_drag(spike, fails, move_stamps))
        elif scenario == "spring":
            spike.bridge.set_spring_demo(True)
        QTimer.singleShot(int(seconds * 1000), finish)

    def finish() -> None:
        wall = time.perf_counter() - result["t0"]
        cpu = time.process_time() - result["cpu0"]
        for t in keep:
            t.stop()
        spike.bridge.set_spring_demo(False)
        result.update(summarize(list(spike.probe.stamps_ns), spike.window.screen().refreshRate()))
        stamps = spike.probe.stamps_ns
        result["first_s"] = round((stamps[0] / 1e9 - result["t0"]), 2) if stamps else None
        result["last_s"] = round((stamps[-1] / 1e9 - result["t0"]), 2) if stamps else None
        if move_stamps:
            move = summarize(move_stamps, 0)
            result.update({f"move_{k}": move[k] for k in ("p50_ms", "p95_ms", "p99_ms")})
        result["cpu_pct"] = round(100 * cpu / wall, 1)
        spike.app.quit()

    QTimer.singleShot(int(WARMUP_S * 1000), begin)
    spike.app.exec()
    end_rect = (spike.window.x(), spike.window.y(), spike.window.width(), spike.window.height())
    gpu_pct = gpu.mean()
    logger.info(
        "[spike] scenario=%s rect %s -> %s fails=%d %s",
        scenario,
        start_rect,
        end_rect,
        len(fails),
        fails[:3],
    )
    row = {"scenario": scenario, **{k: result[k] for k in result if k not in ("cpu0", "t0")}}
    row["gpu_pct"] = gpu_pct
    row["refresh_hz"] = spike.window.screen().refreshRate()
    row["backend"] = spike.window.rendererInterface().graphicsApi().name
    return row


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--seconds", type=float, default=10)
    p.add_argument("--scenario", choices=[*SCENARIOS, "ui", "all"], default="all")
    p.add_argument("--material", choices=["acrylic", "mica", "mica_alt", "none"], default="acrylic")
    p.add_argument("--legacy", action="store_true")
    p.add_argument("--shot", action="store_true", help="舞台层动画中段截一张全屏图到 debug 目录")
    p.add_argument("--particles", type=int, default=4000, help="舞台层字符数量（2000–5000）")
    args = p.parse_args()
    logging.basicConfig(
        level=logging.INFO, format="%(asctime)s %(name)s %(message)s", stream=sys.stderr
    )
    QQuickWindow.setDefaultAlphaBuffer(True)
    names = {"all": SCENARIOS, "ui": SCENARIOS[:4]}.get(args.scenario, (args.scenario,))
    # 只有舞台层场景时不创建界面层窗口，保证首帧延迟接近冷启动
    spike = None
    if any(not n.startswith("stage-") for n in names):
        spike = spike_main.SpikeApp(legacy=args.legacy)
        # 让窗口对真实鼠标透明：测量期间光标划过不会触发悬停重绘，污染 idle 数据
        spike.window.setFlag(Qt.WindowType.WindowTransparentForInput, True)
        spike.window.raise_()
        spike.set_material(args.material)
    app = spike.app if spike else QApplication(sys.argv)
    try:
        for name in names:
            if name.startswith("stage-"):
                if spike:
                    spike.window.hide()  # 界面层窗口不参与舞台层测量
                row = run_stage(app, name, args.seconds, args.particles, args.shot)
            else:
                assert spike is not None
                row = run_scenario(spike, name, args.seconds)
            print(json.dumps(row, ensure_ascii=False), flush=True)
    finally:
        if spike:
            spike.shutdown()  # 关闭自己的窗口，退出时不留进程
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
