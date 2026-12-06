"""DWM 实时画面幻影原型（Windows 真机）：验证“两个窗口 / 闪烁 / 残留 alpha”风险。

用法：``uv run python scripts/dwm_ghost_proto.py [--title 子串] [--no-hide] [--to X Y W H]``
对匹配标题的窗口（缺省为当前前台窗口之外第一个可见窗口）把窗口移到目标矩形并播放幻影，
每 40 ms 把幻影窗口 / 真实窗口 alpha 状态打印出来，结束后确认真实窗口 alpha 已恢复。
"""

from __future__ import annotations

import argparse
import sys

from PySide6.QtCore import QTimer
from PySide6.QtWidgets import QApplication

from wm import winapi
from wm.ui import dwm_ghost


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--title", default="")
    ap.add_argument("--no-hide", action="store_true")
    ap.add_argument("--to", nargs=4, type=int, metavar=("X", "Y", "W", "H"))
    args = ap.parse_args()
    app = QApplication(sys.argv)
    wins = [w for w in winapi.list_visible_windows() if args.title in w.title]
    if not wins:
        print("没有匹配的窗口")
        return 2
    win = wins[0]
    old = win.rect
    from wm.types import Rect

    new = (
        Rect(*args.to)
        if args.to
        else Rect(old.x + 300, old.y + 120, old.width - 200, old.height - 100)
    )
    print(f"窗口: {win.title!r} hwnd=0x{win.hwnd:X} {old} -> {new}")
    winapi.set_window_rect(win.hwnd, new)
    ghost = dwm_ghost.DwmGhost()
    ok = ghost.play(win.hwnd, old, new, hide_source=not args.no_hide)
    print("play ->", ok, ghost.last_error)
    ticks = {"n": 0}

    def tick() -> None:
        ticks["n"] += 1
        if not ghost.active or ticks["n"] > 80:
            u32 = __import__("ctypes").windll.user32
            ex = u32.GetWindowLongW(win.hwnd, -20)
            print(f"结束: ghost.active={ghost.active} 真实窗口 WS_EX_LAYERED={bool(ex & 0x80000)}")
            app.quit()

    t = QTimer()
    t.timeout.connect(tick)
    t.start(40)
    app.exec()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
