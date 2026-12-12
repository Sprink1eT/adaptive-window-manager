"""第二轮真机计时：自己的 SendInput 记录“发出输入”的时刻，再与原型日志里的事件时刻相减。
只做三件事：把光标移进/移出坞、在坞矩形内发滚轮、读日志。光标只落在坞矩形或夹具窗口内；不发键盘。
前提：调用方（dock-measure.ps1）已持测量锁、夹具与原型已启动。时间用墙钟（time.time），与原型日志同源。
用法：python dock_measure.py expand 30 | switch 30 | steps slow|burst 100
"""

from __future__ import annotations

import ctypes
import json
import os
import random
import re
import statistics
import subprocess
import sys
import time
from ctypes import wintypes
from pathlib import Path

FIXTURES = Path(r"D:\02_工作与项目\窗口管理器-data\spike-fixtures\v1")
LOG = Path(os.environ["LOCALAPPDATA"]) / "AdaptiveWM" / "debug" / "tauri-spike.log"
OUT = Path(os.environ["LOCALAPPDATA"]) / "AdaptiveWM" / "debug" / "ab"
user32 = ctypes.windll.user32
user32.SetProcessDPIAware()

INPUT_MOUSE, WHEEL = 0, 0x0800


class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", wintypes.LONG),
        ("dy", wintypes.LONG),
        ("mouseData", wintypes.DWORD),
        ("dwFlags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class INPUT(ctypes.Structure):
    class _U(ctypes.Union):
        _fields_ = [("mi", MOUSEINPUT)]

    _anonymous_ = ("u",)
    _fields_ = [("type", wintypes.DWORD), ("u", _U)]


def geometry() -> dict[str, tuple[int, ...]]:
    """复用夹具 driver 打印的几何（同一口径），只解析 capsule/panel 两行。"""
    out = subprocess.run(
        [sys.executable, "-X", "utf8", str(FIXTURES / "driver.py"), "geometry"],
        capture_output=True,
        text=True,
        encoding="utf-8",
    ).stdout

    def nums(key: str) -> tuple[int, ...]:
        m = re.search(rf"^{key} rect=\(([^)]*)\)", out, re.M)
        assert m, f"driver geometry 缺少 {key} 行"
        return tuple(int(n) for n in re.findall(r"-?\d+", m.group(1)))

    return {"capsule": nums("capsule"), "panel": nums("panel")}


def now_ms() -> float:
    return time.time() * 1000.0


def log_lines() -> list[tuple[float, str]]:
    rows = []
    for line in LOG.read_text(encoding="utf-8", errors="replace").splitlines():
        m = re.match(r"^(\d+\.\d+) (.*)$", line)
        if m:
            rows.append((float(m.group(1)), m.group(2)))
    return rows


def first_after(
    rows: list[tuple[float, str]], t: float, pattern: str, within: float = 1500.0
) -> float | None:
    for ts, text in rows:
        if t <= ts <= t + within and re.search(pattern, text):
            return ts - t
    return None


def stats(values: list[float]) -> dict[str, float | int]:
    if not values:
        return {"n": 0}
    s = sorted(values)
    p95 = s[min(len(s) - 1, int(round(0.95 * (len(s) - 1))))]
    return {
        "n": len(s),
        "median_ms": round(statistics.median(s), 1),
        "p95_ms": round(p95, 1),
        "max_ms": round(s[-1], 1),
    }


class Dock:
    def __init__(self) -> None:
        g = geometry()
        left, t, r, b = g["capsule"]
        self.capsule_center = ((left + r) // 2, (t + b) // 2)
        self.panel = g["panel"]

    def in_dock(self, x: int, y: int) -> bool:
        left, t, r, b = self.panel
        cl, ct, cr, cb = (
            self.capsule_center[0] - 20,
            self.capsule_center[1] - 32,
            self.capsule_center[0] + 20,
            self.capsule_center[1] + 32,
        )
        return (left <= x < r and t <= y < b) or (cl <= x < cr and ct <= y < cb)

    def wheel(self, delta: int) -> float:
        pt = wintypes.POINT()
        user32.GetCursorPos(ctypes.byref(pt))
        if not self.in_dock(pt.x, pt.y):  # 守卫：光标不在坞内就拒绝发滚轮
            raise SystemExit(f"拒绝发送滚轮：光标({pt.x},{pt.y})不在坞矩形内")
        inp = INPUT(
            type=INPUT_MOUSE,
            mi=MOUSEINPUT(0, 0, ctypes.c_ulong(delta & 0xFFFFFFFF).value, WHEEL, 0, 0),
        )
        t = now_ms()
        user32.SendInput(1, ctypes.byref(inp), ctypes.sizeof(INPUT))
        return t

    def move_in(self) -> float:
        t = now_ms()
        user32.SetCursorPos(*self.capsule_center)
        return t

    def move_out(self) -> None:
        # 夹具 A 窗内一个安全点（只移动不点击）；A 未必存活时退而求其次取工作区左上区域
        user32.SetCursorPos(120, 120)


def cmd_expand(n: int) -> dict:
    d = Dock()
    placed, visible = [], []
    for _ in range(n):
        d.move_out()
        time.sleep(0.8)
        t = d.move_in()
        time.sleep(0.6)
        rows = log_lines()
        a = first_after(rows, t, r"坞 摆位 状态=展开")
        b = first_after(rows, t, r"坞 页面可见 事件=expanded")
        if a is not None:
            placed.append(a)
        if b is not None:
            visible.append(b)
    d.move_out()
    return {
        "scenario": "expand",
        "total": n,
        "input_to_window_placed": stats(placed),
        "input_to_page_visible_internal": stats(visible),
        "failures": n - len(visible),
    }


def cmd_switch(n: int) -> dict:
    d = Dock()
    d.move_out()
    time.sleep(0.6)
    d.move_in()
    time.sleep(0.7)
    fg, vis = [], []
    for _ in range(n):
        t = d.wheel(-120)
        time.sleep(0.45)
        rows = log_lines()
        a = first_after(rows, t, r"激活 成员#\d+ .*结果=成功")
        b = first_after(rows, t, r"坞 页面可见 事件=(expanded|state)")
        if a is not None:
            fg.append(a)
        if b is not None:
            vis.append(b)
    d.move_out()
    return {
        "scenario": "switch",
        "total": n,
        "input_to_foreground_confirmed": stats(fg),
        "input_to_page_state_internal": stats(vis),
        "failures": n - len(fg),
    }


def cmd_steps(mode: str, n: int) -> dict:
    """连续滚动 n 步（含正反向），核对激活次数、最终项与丢步。

    slow=每步等激活日志；burst=8 ms 一步不等。
    """
    d = Dock()
    d.move_out()
    time.sleep(0.6)
    d.move_in()
    time.sleep(0.7)
    rows0 = log_lines()
    boot = max(
        (i for i, (_, t) in enumerate(rows0) if t.startswith("坞 启动")), default=0
    )  # 日志跨多次启动，只看本次进程
    earlier = [
        re.search(r"成员#(\d+)", t).group(1)
        for _, t in rows0[boot:]
        if t.startswith("激活 成员#") and "结果=成功" in t
    ]
    start_member = int(earlier[-1]) if earlier else 1
    random.seed(7)
    deltas = [random.choice((-120, -120, 120)) for _ in range(n)]  # 约 2/3 向下
    base = len(log_lines())
    for dlt in deltas:
        d.wheel(dlt)
        if mode == "slow":
            deadline = time.time() + 0.8
            want = len([1 for _, t in log_lines() if "激活 成员#" in t])
            while (
                time.time() < deadline
                and len([1 for _, t in log_lines() if "激活 成员#" in t]) == want
            ):
                time.sleep(0.01)
            time.sleep(0.05)
        else:
            time.sleep(0.008)
    time.sleep(1.0)
    rows = log_lines()[base:]
    acts = [t for _, t in rows if t.startswith("激活 成员#")]
    ok = [t for t in acts if "结果=成功" in t]
    final = re.search(r"成员#(\d+)", ok[-1]).group(1) if ok else None
    d.move_out()
    return {
        "scenario": f"steps-{mode}",
        "steps": n,
        "net_steps": -sum(deltas) // 120,
        "activations_logged": len(acts),
        "successes": len(ok),
        "merged_requests": sum(
            int(m.group(1)) for _, t in rows for m in [re.search(r"跳过中间目标=(\d+)", t)] if m
        ),
        "last_success_member": final,
        "start_member": start_member,
        "expected_last_member": ((start_member - 1 + (-sum(deltas) // 120)) % 4) + 1,
    }


def cmd_firstop() -> dict:
    """启动后的首次操作：移入胶囊→一格滚轮→等激活成功。返回完成时刻（墙钟 ms）。"""
    d = Dock()
    d.move_out()
    time.sleep(0.2)
    d.move_in()
    time.sleep(0.25)
    t = d.wheel(-120)
    deadline = time.time() + 2
    while time.time() < deadline:
        hit = first_after(log_lines(), t, r"激活 成员#\d+ .*结果=成功", 2000)
        if hit is not None:
            d.move_out()
            return {"scenario": "firstop", "done_epoch_ms": t + hit, "op_ms": round(hit, 1)}
        time.sleep(0.02)
    d.move_out()
    return {"scenario": "firstop", "done_epoch_ms": None}


if __name__ == "__main__":
    cmd = sys.argv[1]
    res = {
        "expand": lambda: cmd_expand(int(sys.argv[2])),
        "switch": lambda: cmd_switch(int(sys.argv[2])),
        "steps": lambda: cmd_steps(sys.argv[2], int(sys.argv[3])),
        "firstop": cmd_firstop,
    }[cmd]()
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"measure-{res['scenario']}-{int(time.time())}.json").write_text(
        json.dumps(res, ensure_ascii=False, indent=1), encoding="utf-8"
    )
    print(json.dumps(res, ensure_ascii=False))
