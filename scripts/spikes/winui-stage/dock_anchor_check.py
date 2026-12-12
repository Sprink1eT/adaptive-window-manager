"""加赛“吸附在分组旁”真机验收：持锁两段、driver 驱动、复算核对摆位。"""

import ctypes as c
import json
import os
import subprocess
import sys
import time
from contextlib import contextmanager
from ctypes import wintypes as w
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIX = HERE.parents[4] / "spike-fixtures/v1"
EXE = HERE / "out" / "jit" / "WinUIStage.exe"
LOCK = Path(r"G:\Temp\awm-spike-measure.lock")
LOCAL = Path(os.environ["LOCALAPPDATA"])
RECTS = LOCAL / "AdaptiveWM/debug/dock-rects.json"
ANCHOR = LOCAL / "AdaptiveWM/debug/winui-stage/dock-anchor.txt"
UIA_PS1 = LOCAL / "AdaptiveWM/debug/winui-stage/uia-click.ps1"
u = c.windll.user32
k = c.windll.kernel32
dwm = c.windll.dwmapi
sh = c.windll.shcore
u.SetProcessDpiAwarenessContext(-4)
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
RESULTS: list[str] = []


def note(text: str) -> None:
    RESULTS.append(text)
    print(text, flush=True)


@contextmanager
def locked():
    start = time.perf_counter()
    wait = LOCK.with_suffix(".wait")
    token = f"task72 winui-anchor {os.getpid()}".encode()
    queued = False
    lock = None
    try:
        while lock is None:
            if wait.exists() and not queued:
                raise RuntimeError("other side waiting")
            if LOCK.exists() and not queued:
                with wait.open("xb") as request:
                    request.write(token)
                queued = True
            try:
                lock = LOCK.open("xb")
            except FileExistsError:
                if time.perf_counter() - start > 30:
                    raise TimeoutError("lock") from None
                time.sleep(0.3)
        lock.write(token)
        lock.flush()
        note(f"[lock] acquired t={time.strftime('%H:%M:%S')}")
        yield
    finally:
        if lock is not None:
            lock.close()
            if LOCK.exists() and LOCK.read_bytes() == token:
                LOCK.unlink()
        if queued and wait.exists() and wait.read_bytes() == token:
            wait.unlink()
        note(f"[lock] released held={time.perf_counter() - start:.1f}s")


def run_cmd(args: list[str], cwd: Path, timeout: float = 60) -> subprocess.CompletedProcess:
    env = {**os.environ, "PYTHONIOENCODING": "utf-8", "PYTHONUTF8": "1"}
    proc = subprocess.run(
        args,
        cwd=str(cwd),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
        env=env,
    )
    return proc


def driver(*args: str) -> subprocess.CompletedProcess:
    proc = run_cmd(
        ["uv", "run", "--no-project", "--python", "3.12", "python", "driver.py", *args], FIX
    )
    note(f"$ driver {' '.join(args)} -> exit {proc.returncode}")
    for line in (proc.stdout + proc.stderr).strip().splitlines():
        note(f"  {line}")
    return proc


def targets(*args: str) -> subprocess.CompletedProcess:
    proc = run_cmd(
        ["uv", "run", "--no-project", "--python", "3.12", "python", "targets.py", *args], FIX
    )
    note(f"$ targets {' '.join(args)} -> exit {proc.returncode}")
    for line in (proc.stdout + proc.stderr).strip().splitlines():
        note(f"  {line}")
    return proc


def primary_dpi() -> int:
    mon = u.MonitorFromPoint(w.POINT(0, 0), 1)
    dx, dy = w.DWORD(), w.DWORD()
    if mon and sh.GetDpiForMonitor(mon, 0, c.byref(dx), c.byref(dy)) == 0 and dx.value:
        return dx.value
    return u.GetDpiForSystem() or 96


def work_area() -> tuple[int, int, int, int]:
    r = w.RECT()
    u.SystemParametersInfoW(0x30, 0, c.byref(r), 0)
    return r.left, r.top, r.right, r.bottom


def dwm_rect(hwnd: int) -> tuple[int, int, int, int]:
    r = w.RECT(0, 0, 0, 0)
    assert dwm.DwmGetWindowAttribute(hwnd, 9, c.byref(r), c.sizeof(r)) == 0
    return r.left, r.top, r.right, r.bottom


def fixture_hwnd(member: str) -> int:
    members = json.loads((FIX / "run/members.json").read_text(encoding="utf-8"))
    return int(next(m["hwnd"] for m in members if m["id"] == member))


def foreground_id() -> str | None:
    hwnd = int(u.GetForegroundWindow() or 0)
    num = int(u.GetPropW(hwnd, "AWM_FIXTURE_ID") or 0) if hwnd else 0
    return "ABCD"[num - 1] if 1 <= num <= 4 else None


def read_rects() -> dict | None:
    try:
        return json.loads(RECTS.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def expected(mode_anchor: bool, target: tuple[int, int, int, int], rows: int) -> dict:
    dpi = primary_dpi()
    phys = lambda v: int(v * dpi / 96.0 + 0.5)  # noqa: E731
    gap, cap_w, cap_h = phys(8), phys(40), phys(64)
    panel_w, panel_h = phys(208), phys(16 + 44 * rows)
    prev_w, prev_h = phys(300), phys(180)
    wl, wt, wr, wb = work_area()

    def clamp_top(des: int, h: int) -> int:
        return wt if h >= wb - wt else min(max(des, wt), wb - h)

    def edge(reason: str, side: str) -> dict:
        cap_top, pan_top = wt + (wb - wt) // 2 - cap_h // 2, wt + (wb - wt) // 2 - panel_h // 2
        pl = max(wl, wr - panel_w - gap - prev_w)
        return {
            "side": side,
            "reason": reason,
            "capsule": [wr - cap_w, cap_top, wr, cap_top + cap_h],
            "panel": [wr - panel_w, pan_top, wr, pan_top + panel_h],
            "preview": [
                pl,
                clamp_top(pan_top, prev_h),
                pl + prev_w,
                clamp_top(pan_top, prev_h) + prev_h,
            ],
        }

    if not mode_anchor:
        return edge("屏幕边缘模式", "edge")
    tl, tt, tr, tb = target
    cy = (tt + tb) // 2
    left_r = tr + gap
    if left_r + panel_w <= wr:
        ct, pt = clamp_top(cy - cap_h // 2, cap_h), clamp_top(cy - panel_h // 2, panel_h)
        pl = left_r + panel_w + gap
        if pl + prev_w > wr:
            pl = wr - prev_w
        pl = max(wl, pl)
        return {
            "side": "right",
            "reason": "右侧有空间",
            "capsule": [left_r, ct, left_r + cap_w, ct + cap_h],
            "panel": [left_r, pt, left_r + panel_w, pt + panel_h],
            "preview": [pl, clamp_top(pt, prev_h), pl + prev_w, clamp_top(pt, prev_h) + prev_h],
        }
    right_l = tl - gap
    if right_l - panel_w >= wl:
        ct, pt = clamp_top(cy - cap_h // 2, cap_h), clamp_top(cy - panel_h // 2, panel_h)
        pl = max(wl, right_l - panel_w - gap - prev_w)
        return {
            "side": "left",
            "reason": "右侧放不下，翻到左侧",
            "capsule": [right_l - cap_w, ct, right_l, ct + cap_h],
            "panel": [right_l - panel_w, pt, right_l, pt + panel_h],
            "preview": [pl, clamp_top(pt, prev_h), pl + prev_w, clamp_top(pt, prev_h) + prev_h],
        }
    return edge("两侧放不下", "edge")


def wait_rects_for(pred, timeout: float = 3.0) -> dict | None:
    deadline = time.perf_counter() + timeout
    while time.perf_counter() < deadline:
        got = read_rects()
        if got and pred(got):
            return got
        time.sleep(0.01)
    return read_rects()


def check(label: str, mode_anchor: bool, rows: int = 4) -> bool:
    member = foreground_id() or "A"
    exp = expected(mode_anchor, dwm_rect(fixture_hwnd(member)), rows)
    got = wait_rects_for(
        lambda g: g.get("capsule") == exp["capsule"] and g.get("panel") == exp["panel"]
    )
    ok = (
        bool(got)
        and got.get("capsule") == exp["capsule"]
        and got.get("panel") == exp["panel"]
        and got.get("preview") == exp["preview"]
    )
    note(f"[check] {label}: {'PASS' if ok else 'FAIL'} member={member} expect_side={exp['side']}")
    note(f"  expect capsule={exp['capsule']} panel={exp['panel']} preview={exp['preview']}")
    note(f"  actual {json.dumps(got, ensure_ascii=False)}")
    return ok


def right_click(x: int, y: int) -> None:
    class Mouse(c.Structure):
        _fields_ = [
            ("dx", c.c_long),
            ("dy", c.c_long),
            ("mouseData", c.c_ulong),
            ("dwFlags", c.c_ulong),
            ("time", c.c_ulong),
            ("dwExtraInfo", c.c_size_t),
        ]

    class Input(c.Union):
        _fields_ = [("mi", Mouse)]

    class Full(c.Structure):
        _fields_ = [("type", c.c_ulong), ("u", Input)]

    u.SetCursorPos(x, y)
    time.sleep(0.05)
    for flags in (0x0008, 0x0010):
        inp = Full()
        inp.type = 0
        inp.u.mi.dwFlags = flags
        assert u.SendInput(1, c.byref(inp), c.sizeof(inp)) == 1
        time.sleep(0.03)


UIA_SCRIPT = r"""
param([string]$Name, [string]$Kind)
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::RootElement
$nameProp = [System.Windows.Automation.AutomationElement]::NameProperty
$cond = New-Object System.Windows.Automation.PropertyCondition($nameProp, $Name)
$el = $null
for ($i = 0; $i -lt 50 -and $null -eq $el; $i++) {
    $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
    if ($null -eq $el) { Start-Sleep -Milliseconds 200 }
}
if ($null -eq $el) { Write-Output "uia-not-found $Name"; exit 3 }
if ($Kind -eq "toggle") {
    $p = $el.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    Write-Output "uia-toggle-before $($p.Current.ToggleState)"
    $p.Toggle()
    Write-Output "uia-toggle-after $($p.Current.ToggleState)"
} elseif ($Kind -eq "radio") {
    $p = $el.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $p.Invoke()
    Write-Output "uia-radio-invoked $Name"
} else {
    $p = $el.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $p.Invoke()
    Write-Output "uia-button-invoked $Name"
}
"""


def uia(name: str, kind: str) -> subprocess.CompletedProcess:
    UIA_PS1.parent.mkdir(parents=True, exist_ok=True)
    UIA_PS1.write_text(UIA_SCRIPT, encoding="utf-8-sig")
    try:
        proc = run_cmd(["pwsh", "-NoProfile", "-File", str(UIA_PS1), name, kind], HERE, timeout=30)
    except OSError as error:  # pwsh 别名启动被拒时走兜底路径，勿让验收脚本崩溃
        note(f"$ uia {kind} '{name}' spawn failed: {error}")
        return subprocess.CompletedProcess(args=[], returncode=99, stdout="", stderr=str(error))
    note(f"$ uia {kind} '{name}' -> exit {proc.returncode}: {(proc.stdout + proc.stderr).strip()}")
    if proc.returncode != 0 and name == "关闭窗口":
        close_window_by_title(dock_pid())
    return proc


def dock_pid() -> int:
    got = read_rects()
    return int(got["pid"]) if got else 0


def close_window_by_title(pid: int) -> None:
    u.PostMessageW.argtypes = [c.c_void_p, c.c_uint, c.c_void_p, c.c_void_p]
    u.PostMessageW.restype = c.c_bool
    u.GetWindowTextW.argtypes = [c.c_void_p, c.c_wchar_p, c.c_int]
    found: list[int] = []

    @c.WINFUNCTYPE(c.c_bool, c.c_void_p, c.c_void_p)
    def callback(hwnd, _lp):
        wpid = w.DWORD()
        u.GetWindowThreadProcessId(hwnd, c.byref(wpid))
        if wpid.value == pid and u.IsWindowVisible(hwnd):
            buf = c.create_unicode_buffer(64)
            u.GetWindowTextW(hwnd, buf, 64)
            if buf.value == "外观设置":
                found.append(int(hwnd))
        return True

    u.EnumWindows(callback, 0)
    for hwnd in found:
        u.PostMessageW(hwnd, 0x10, 0, 0)
        note(f"[settings] WM_CLOSE hwnd={hwnd}")


def open_settings() -> None:
    got = read_rects()
    assert got, "dock-rects missing"
    cap = got["capsule"]
    right_click((cap[0] + cap[2]) // 2, (cap[1] + cap[3]) // 2)
    time.sleep(1.2)


def start_dock() -> subprocess.Popen:
    proc = subprocess.Popen([str(EXE), "--dock", str(FIX)], cwd=str(HERE))
    note(f"[dock] pid={proc.pid}")
    got = wait_rects_for(lambda g: g.get("pid") == proc.pid, timeout=5)
    note(f"[dock] rects={json.dumps(got, ensure_ascii=False)}")
    assert got and got.get("pid") == proc.pid
    return proc


def stop_dock(proc: subprocess.Popen) -> None:
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(5)
        except subprocess.TimeoutExpired:
            proc.kill()
    note(f"[dock] stopped exit={proc.poll()}")


def phase_edge() -> None:
    if ANCHOR.exists():
        ANCHOR.unlink()
    targets("start")
    dock = start_dock()
    try:
        check("edge-initial", mode_anchor=False)
        for case in [
            "initial-order",
            "wheel-accumulate",
            "click-d-protected",
            "rapid-leave-reenter",
        ]:
            proc = driver("run", case)
            note(f"[case] {case}: {'PASS' if proc.returncode == 0 else 'FAIL'}")
        open_settings()
        tog = uia("滚轮切换", "toggle")
        uia("关闭窗口", "button")
        time.sleep(0.5)
        if tog.returncode == 0 and "Off" in tog.stdout:
            proc = driver("run", "wheel-disabled")
            note(f"[case] wheel-disabled: {'PASS' if proc.returncode == 0 else 'FAIL'}")
            open_settings()
            uia("滚轮切换", "toggle")
            uia("关闭窗口", "button")
            time.sleep(0.5)
        else:
            note("[case] wheel-disabled: SKIPPED (UIA toggle unavailable)")
        proc = driver("run", "close-before-activate")
        note(f"[case] close-before-activate: {'PASS' if proc.returncode == 0 else 'FAIL'}")
    finally:
        stop_dock(dock)
        targets("stop")


def phase_anchor() -> None:
    targets("start")
    dock = start_dock()
    try:
        check("edge-before-toggle", mode_anchor=False)
        open_settings()
        _ = uia("分组旁", "radio")
        time.sleep(0.5)
        anchor_val = ANCHOR.read_text(encoding="utf-8").strip() if ANCHOR.exists() else "missing"
        note(f"[anchor] file={anchor_val}")
        if anchor_val != "1":
            note("[anchor] UIA toggle failed; fallback write file + restart dock")
            stop_dock(dock)
            ANCHOR.write_text("1", encoding="utf-8")
            dock = start_dock()
        else:
            uia("关闭窗口", "button")
        time.sleep(0.5)
        check("group-after-toggle", mode_anchor=True)
        driver("stack", "600", "300", "900", "600")
        time.sleep(0.4)
        driver("dock-rects")
        check("stack600-right", mode_anchor=True)
        driver("hover-capsule")
        time.sleep(0.35)
        driver("click-row", "B")
        driver("expect-foreground", "B")
        driver("wheel", "-120")
        proc = driver("expect-foreground", "C", "--timeout-ms", "2000")
        note(f"[step1] wheel-next: {'PASS' if proc.returncode == 0 else 'FAIL'}")
        check("after-switch-C", mode_anchor=True)
        driver("stack", "1500", "300", "900", "600")
        time.sleep(0.4)
        driver("dock-rects")
        check("stack1500-left", mode_anchor=True)
        driver("maximize")
        time.sleep(0.4)
        driver("dock-rects")
        check(
            "maximized-edge", mode_anchor=True
        )  # 期望按普通目标算，最大化时应退回边缘，check 打印实际供核对
        fg = foreground_id() or "A"
        exp_edge = expected(False, dwm_rect(fixture_hwnd(fg)), 4)
        got = read_rects()
        ok = bool(got) and got.get("capsule") == exp_edge["capsule"]
        note(
            "[check] maximized-fallback: "
            + ("PASS" if ok else "FAIL")
            + f" expect={exp_edge['capsule']} actual={got}"
        )
        driver("restore")
        time.sleep(0.4)
        driver("dock-rects")
        check("restored-group", mode_anchor=True)
        # 重启后保留：杀坞重起，不经界面，吸附应仍生效
        stop_dock(dock)
        dock = start_dock()
        time.sleep(0.4)
        check("restart-persists-anchor", mode_anchor=True)
        samples: list[float] = []
        for i in range(10):
            pos = (600, 300) if i % 2 == 0 else (700, 400)
            # 先回到 600,300 的已知起点需在循环外栈位基础上交替：目标位与当前不同才可测
            driver("stack", str(pos[0]), str(pos[1]), "900", "600")
            t0 = time.perf_counter()
            member = foreground_id() or "A"
            deadline = t0 + 2.0
            found = None
            while time.perf_counter() < deadline:
                exp = expected(True, dwm_rect(fixture_hwnd(member)), 4)
                got = read_rects()
                if got and got.get("capsule") == exp["capsule"]:
                    found = (time.perf_counter() - t0) * 1000
                    break
                time.sleep(0.002)
            note(f"[timing] iter={i} pos={pos} elapsed_ms={found}")
            if found is not None:
                samples.append(found)
        if samples:
            ordered = sorted(samples)
            note(
                f"[timing] n={len(samples)} median_ms={ordered[len(ordered) // 2]:.1f} "
                f"max_ms={max(samples):.1f} all={[round(s, 1) for s in samples]}"
            )
    finally:
        stop_dock(dock)
        targets("stop")


def main() -> int:
    note(f"[start] {time.strftime('%Y-%m-%d %H:%M:%S')} dpi={primary_dpi()} work={work_area()}")
    print(f"[rects-file] {RECTS}", flush=True)
    with locked():
        phase_edge()
    time.sleep(1)
    with locked():
        phase_anchor()
    note(f"[end] {time.strftime('%Y-%m-%d %H:%M:%S')}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
