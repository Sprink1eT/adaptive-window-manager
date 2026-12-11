"""帧间隔统计与 GPU 采样（measure.py / measure_stage.py 共用）。"""

from __future__ import annotations

import math
import statistics
import subprocess
import threading
from typing import Any

IDLE_GAP_MS = 250.0


class GpuSampler:
    """用 typeperf 采样本进程的 GPU 引擎利用率（每秒一次），失败就返回 None。"""

    def __init__(self, pid: int, seconds: int) -> None:
        self.values: list[float] = []
        self._cmd = [
            "typeperf",
            rf"\GPU Engine(pid_{pid}*)\Utilization Percentage",
            "-si",
            "1",
            "-sc",
            str(seconds),
        ]
        self._thread = threading.Thread(target=self._run, daemon=True)

    def start(self) -> None:
        self._thread.start()

    def _run(self) -> None:
        try:
            out = (
                subprocess.run(
                    self._cmd, capture_output=True, encoding="mbcs", errors="replace", timeout=60
                ).stdout
                or ""
            )
        except (OSError, subprocess.SubprocessError):
            return
        for line in out.splitlines():
            cells = [c.strip('"') for c in line.split('","')]
            if len(cells) < 2 or not cells[0][:1].isdigit():
                continue
            nums = [float(c) for c in cells[1:] if c.replace(".", "", 1).isdigit()]
            self.values.append(sum(nums))

    def mean(self) -> float | None:
        self._thread.join(timeout=5)
        return round(statistics.fmean(self.values), 1) if self.values else None


def _percentile(sorted_vals: list[float], q: float) -> float:
    if not sorted_vals:
        return 0.0
    k = min(len(sorted_vals) - 1, max(0, math.ceil(q * len(sorted_vals)) - 1))
    return sorted_vals[k]


def summarize(stamps_ns: list[int], refresh_hz: float) -> dict[str, Any]:
    """纯函数：时间戳 → 统计量（便于单独测试）。"""
    gaps = [(b - a) / 1e6 for a, b in zip(stamps_ns, stamps_ns[1:], strict=False)]
    active = sorted(g for g in gaps if g <= IDLE_GAP_MS)
    refresh_ms = 1000.0 / refresh_hz if refresh_hz else 16.7
    return {
        "frames": len(stamps_ns),
        "p50_ms": round(_percentile(active, 0.50), 2),
        "p95_ms": round(_percentile(active, 0.95), 2),
        "p99_ms": round(_percentile(active, 0.99), 2),
        "dropped": sum(1 for g in active if g > 1.5 * refresh_ms),
        "over_60fps_budget": sum(1 for g in active if g > 25.0),
        "idle_gaps": sum(1 for g in gaps if g > IDLE_GAP_MS),
    }
