"""DWM 合成节奏探针（独立进程）：循环 ``DwmFlush``，输出相邻返回的间隔分位数。

舞台层浮层开着时，若它拖慢 DWM，其他窗口的合成节奏会变差；用独立进程测，避免与被测进程互相干扰。
用法：``python dwm_probe.py <seconds>``，输出一行 JSON。
"""

from __future__ import annotations

import ctypes
import json
import sys
import time

from stats import summarize


def main() -> int:
    seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 5.0
    stamps: list[int] = []
    end = time.perf_counter() + seconds
    while time.perf_counter() < end:
        ctypes.windll.dwmapi.DwmFlush()
        stamps.append(time.perf_counter_ns())
    row = summarize(stamps, 0)
    print(json.dumps({k: row[k] for k in ("frames", "p50_ms", "p95_ms", "p99_ms")}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
