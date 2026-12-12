"""用自有底板隔离待录区域，前台、命中或遮挡不符就放弃本段。"""

import ctypes as c
import os
import subprocess
import threading
from contextlib import ExitStack, contextmanager
from ctypes import wintypes as w
from queue import Queue
from time import sleep

from dock_check import DEBUG, Run, pid, rect, u


@contextmanager
def stage(run: Run):
    # 底板只覆盖录像范围。四窗保持原尺寸，窗口级别在离开时一起还原。
    x, y = run.right - 1600, run.mid - 450
    width, height = 1600, 900
    queue = Queue()

    def pump():
        handle = u.CreateWindowExW(
            0x08000088, "Static", "", 0x80000005, x, y, width, height, 0, 0, 0, 0
        )
        u.ShowWindow(handle, 4)
        queue.put(handle)
        msg = w.MSG()
        while u.IsWindow(handle) and u.GetMessageW(c.byref(msg), 0, 0, 0) > 0:
            u.DispatchMessageW(c.byref(msg))

    thread = threading.Thread(target=pump, daemon=True)
    thread.start()
    surface = queue.get(timeout=2)
    assert surface and pid(surface) == os.getpid()
    try:
        with ExitStack() as stack:
            for i, name in enumerate("DCBA"):
                h = run.handle(name)
                stack.enter_context(
                    run.positioned(name, x + 64 + i * 72, y + 64 + i * 70, 640, 480)
                )
                assert u.SetWindowPos(h, -1, 0, 0, 0, 0, 0x13)
                stack.callback(demote, run, name)
            run.guard()
            assert rect(surface) == (x, y, x + width, y + height)
            yield surface
    finally:
        u.PostMessageW(surface, 16, 0, 0)
        thread.join(1)


def demote(run: Run, name: str):
    if run.valid(name):
        u.SetWindowPos(run.handle(name), -2, 0, 0, 0, 0, 0x13)


def clean(run: Run, surface: int) -> bool:
    a, b, r, d = rect(surface)
    allowed = {m["pid"] for m in run.members.values()} | {os.getpid(), run.proc.pid}
    h = u.GetTopWindow(0)
    while h and h != surface:
        if u.IsWindowVisible(h) and pid(h) not in allowed:
            left, top, right, bottom = rect(h)
            if left < r and top < d and right > a and bottom > b:
                return False
        h = u.GetWindow(h, 2)
    return h == surface


@contextmanager
def recording(run: Run, surface: int):
    x, y, r, b = rect(surface)
    directory = DEBUG.parent / "ab"
    directory.mkdir(exist_ok=True)
    path = directory / f"demo-{os.getpid()}.mp4"
    tool = r"C:\Users\yml52\tools\ffmpeg\bin\ffmpeg.exe"
    args = [
        tool,
        "-loglevel",
        "error",
        "-f",
        "gdigrab",
        "-framerate",
        "60",
        "-offset_x",
        str(x),
        "-offset_y",
        str(y),
        "-video_size",
        f"{r - x}x{b - y}",
        "-i",
        "desktop",
        "-an",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "16",
        "-pix_fmt",
        "yuv420p",
        str(path),
    ]
    assert clean(run, surface)
    done = threading.Event()
    valid = False
    with subprocess.Popen(args, stdin=subprocess.PIPE) as process:

        def observe():
            try:
                while not done.wait(0.04):
                    if not clean(run, surface):
                        break
                else:
                    return
            except Exception:
                pass
            done.set()
            process.terminate()

        watch = threading.Thread(target=observe)
        watch.start()
        try:
            sleep(0.5)
            yield
            valid = not done.is_set()
        finally:
            done.set()
            watch.join()
            if process.poll() is None:
                process.communicate(b"q", timeout=10)
            if process.returncode or not valid:
                path.unlink(missing_ok=True)
                raise RuntimeError("discarded")
            print("clip", path)


def demo(run: Run):
    import driver

    with stage(run) as surface:
        run.launch()
        with recording(run, surface):
            sleep(1.5)
            run.expand()
            run.move(driver._row_center(1))
            sleep(1.3)
            run.wheel(-120, "B")
            sleep(0.4)
            run.guard()
            assert run.front() == "B"
            driver.do_key(0x41)
            sleep(0.6)
            run.move(driver._row_center(3))
            sleep(0.85)
            run.leave()
            sleep(1.6)
            h = run.settings()
            sleep(0.55)
            for x, y in [(510, 160), (571, 160), (459, 201), (525, 242), (564, 381)]:
                run.setting_click(h, x, y)
                sleep(0.45)
            sleep(0.5)
            run.close_panel(h)
            run.leave()
            run.expand()
            run.guard()
            run.handle("C")
            driver.do_close_member("C")
            sleep(0.8)
            run.wheel(-120, "D")
            sleep(0.6)
            run.leave()
            sleep(0.4)
            run.stop()
            sleep(0.45)
