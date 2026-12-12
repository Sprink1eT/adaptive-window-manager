"""外部观察端。计时到前台确认和靶区像素变化，应用日志只用来核对正确性。"""

import ctypes as c
import os
import subprocess
from pathlib import Path
from time import perf_counter as clock
from time import sleep

from dock_check import DEBUG, Run, rect, u, until


def switches(run: Run):
    import driver

    latency = []
    index = 0
    for i in range(100):
        step = 1 if i < 50 else -1
        index = (index + step) % 4
        latency.append(run.wheel(-120 * step, "ABCD"[index]))
        sleep(0.075)
    print("switches", latency, flush=True)
    path = DEBUG / f"run-{run.proc.pid}.tsv"
    first = path.read_text(encoding="utf8").count("\tactivate\t")
    for i in range(100):
        run.hit(run.dock)
        driver.do_wheel(-120 if i < 50 else 120)
        sleep(0.005)
    sleep(0.5)
    steps = [
        s.split("\t")[2:4]
        for s in path.read_text(encoding="utf8").splitlines()
        if "\tactivate\t" in s
    ][first:]
    expected = "BCDA" * 12 + "BC" + "BADC" * 12 + "BA"
    print(
        "burst",
        len(steps),
        sum(
            a == b and status == "success" for (a, status), b in zip(steps, expected, strict=False)
        ),
        run.front(),
        flush=True,
    )
    run.leave()


def expands(run: Run):
    import driver

    elapsed = []
    with run.positioned("A", run.right - 610, run.mid - 240, 640, 480):
        sleep(0.4)
        dc = u.GetDC(None)
        try:

            def pixel():
                return c.windll.gdi32.GetPixel(c.c_void_p(dc), run.small[0] - 2, run.mid)

            for _ in range(30):
                run.guard()
                assert run.front() == "A"
                sleep(0.05)
                initial = pixel()
                start = clock()
                run.move(run.center)
                until(lambda initial=initial: pixel() != initial)
                elapsed.append((clock() - start) * 1000)
                until(lambda: rect(run.dock)[0] == driver._rects()["panel"][0])
                sleep(0.05)
                run.leave()
        finally:
            u.ReleaseDC(None, dc)
    print("expand", elapsed, flush=True)


def measure(run: Run):
    import driver

    times = []
    for _ in range(5):
        sleep(1)
        start = run.launch()
        run.guard()
        driver.do_hover_capsule()
        run.expected = run.center
        until(lambda: rect(run.dock)[0] < run.small[0])
        run.wheel(-120, "B")
        times.append((clock() - start) * 1000)
        sleep(0.075)
        run.wheel(120, "A")
        sleep(0.075)
        run.stop()
        run.move(run.away)
    print("starts", times, flush=True)
    run.launch()
    run.expand()
    run.leave()
    expands(run)
    run.expand()
    switches(run)


def sample(run: Run, label: str):
    ids = [run.proc.pid, os.getpid(), *(m["pid"] for m in run.members.values())]
    report = subprocess.check_output(
        [
            "pwsh",
            "-NoProfile",
            "-File",
            Path(__file__).with_name("SampleDock.ps1"),
            ",".join(map(str, ids)),
        ]
    )
    print(label, report.decode().strip(), flush=True)


def idle(run: Run):
    # 计时期间不启动 CIM，GetProcessTimes 单核占用，采样前后另测进程树。
    handle = c.c_void_p(int(run.proc._handle))

    def seconds():
        from ctypes.wintypes import FILETIME

        data = [FILETIME() for _ in range(4)]
        assert c.windll.kernel32.GetProcessTimes(handle, *(c.byref(x) for x in data))
        return sum((x.dwHighDateTime << 32) + x.dwLowDateTime for x in data[2:]) * 1e-7

    first = seconds()
    start = clock()
    sleep(30)
    print("idle", 100 * (seconds() - first) / (clock() - start), flush=True)


def resources(run: Run):
    import driver

    run.launch()
    sleep(2)
    sample(run, "capsule")
    idle(run)
    run.expand()
    run.move(driver._row_center(1))
    sleep(0.55)
    sample(run, "live")
    run.leave()
    for i in range(10):
        h = run.settings()
        if i == 0:
            sample(run, "open")
        run.close_panel(h)
        run.leave()
        count = c.c_uint()
        assert c.windll.kernel32.GetProcessHandleCount(
            c.c_void_p(int(run.proc._handle)), c.byref(count)
        )
        print("cycle", i + 1, count.value, flush=True)
    sleep(30)
    sample(run, "after30")
