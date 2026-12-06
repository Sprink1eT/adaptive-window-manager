"""设置页换页卡顿诊断（Windows 真机）：上 → 下、下 → 上各走一遍，打印每次切换的最大帧间隔，
超过阈值的那次用 cProfile 列出最耗时的函数。

用法：``uv run python scripts/ui_nav_perf.py [--effect slide|none] [--backdrop]``
``--effect none`` 关掉新页上浮效果，用来对比是不是效果本身造成的卡顿。
"""

from __future__ import annotations

import argparse
import cProfile
import io
import pstats
import sys
import time
from pathlib import Path

from PySide6.QtWidgets import QApplication

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests"))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--effect", choices=["slide", "none"], default="slide")
    ap.add_argument("--backdrop", action="store_true", help="启用 Mica（和真实使用一致）")
    ap.add_argument("--threshold-ms", type=float, default=60.0)
    args = ap.parse_args()
    app = QApplication(sys.argv)
    from test_settings_window import FakeBackend

    from wm.ui import motion, settings_window
    from wm.ui.settings_window import SettingsWindow

    if args.effect == "none":
        orig = motion.duration
        motion.duration = lambda name="fast": 0 if name == "normal" else orig(name)  # type: ignore[assignment]
        settings_window.motion.duration = motion.duration  # type: ignore[attr-defined]
    win = SettingsWindow(FakeBackend(), backdrop=args.backdrop)
    win.resize(1100, 760)
    win.show()
    app.processEvents()
    keys = list(win._pages)
    order = [("down", k) for k in keys] + [("up", k) for k in reversed(keys)]
    for direction, key in order:
        prof = cProfile.Profile()
        prof.enable()
        t0 = time.perf_counter()
        win.navigate(key)
        last = time.perf_counter()
        worst = 0.0
        end = last + 0.7
        while last < end:
            app.processEvents()
            now = time.perf_counter()
            worst = max(worst, now - last)
            last = now
            time.sleep(0.004)
        prof.disable()
        navigate_ms = 1000 * (time.perf_counter() - t0)
        flag = "  <== 卡顿" if worst * 1000 > args.threshold_ms else ""
        print(f"{direction:4s} {key:9s} 最大帧间隔 {worst * 1000:7.1f} ms{flag}")
        if flag:
            buf = io.StringIO()
            pstats.Stats(prof, stream=buf).sort_stats("cumulative").print_stats(12)
            print(buf.getvalue()[:2500])
        del navigate_ms
    win.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
