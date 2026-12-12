"""在共用夹具上验收。只允许对本轮已验证的成员和自有界面派发输入。"""

import ctypes as c
import json
import os
import subprocess
import sys
from contextlib import contextmanager
from ctypes import wintypes as w
from pathlib import Path
from time import perf_counter as clock
from time import sleep

HERE = Path(__file__).resolve().parent
FIX = HERE.parents[4] / "spike-fixtures/v1"
LOCK = Path(r"G:\Temp\awm-spike-measure.lock")
DEBUG = Path(os.environ["LOCALAPPDATA"]) / "AdaptiveWM/debug/winui-stage"
u = c.windll.user32
u.SetProcessDpiAwarenessContext(-4)
sys.path.insert(0, str(FIX))


def cursor() -> tuple[int, int]:
    pt = w.POINT()
    assert u.GetCursorPos(c.byref(pt))
    return pt.x, pt.y


def pid(hwnd: int) -> int:
    n = w.DWORD()
    u.GetWindowThreadProcessId(hwnd, c.byref(n))
    return n.value


def rect(hwnd: int) -> tuple[int, int, int, int]:
    r = w.RECT()
    assert u.GetWindowRect(hwnd, c.byref(r))
    return r.left, r.top, r.right, r.bottom


def until(predicate, timeout: float = 3) -> float:
    start = clock()
    while not predicate():
        if clock() - start > timeout:
            raise TimeoutError(predicate.__name__)
        sleep(0.001)
    return (clock() - start) * 1000


@contextmanager
def locked():
    start = clock()
    wait = LOCK.with_suffix(".wait")
    identity = "task72 winui-spike 4b8c98fc"
    token = f"{identity} {os.getpid()}".encode()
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
                if clock() - start > 30:
                    raise TimeoutError("lock") from None
                sleep(0.3)
        lock.write(token)
        lock.flush()
        yield
    finally:
        if lock is not None:
            lock.close()
            if LOCK.exists() and LOCK.read_bytes() == token:
                LOCK.unlink()
        if queued and wait.exists() and wait.read_bytes() == token:
            wait.unlink()


class Run:
    def __init__(self, build: str):
        self.exe = HERE / "out" / build / "WinUIStage.exe"
        self.original = u.GetForegroundWindow()
        self.original_pid = pid(self.original)
        self.saved = self.expected = cursor()
        self.members = {}
        self.proc = None
        self.dock = 0

    def valid(self, name: str) -> bool:
        m = self.members[name]
        h = m["hwnd"]
        cls = c.create_unicode_buffer(128)
        u.GetClassNameW(h, cls, 128)
        return (
            pid(h) == m["pid"]
            and cls.value == m["class"]
            and u.GetPropW(h, "AWM_FIXTURE_ID") == ord(name) - 64
        )

    def handle(self, name: str) -> int:
        assert self.valid(name), name
        return self.members[name]["hwnd"]

    def front(self) -> str:
        h = u.GetForegroundWindow()
        for name, m in self.members.items():
            if h == m["hwnd"] and self.valid(name):
                return name
        if self.proc and pid(h) == self.proc.pid:
            return "own"
        return "-"

    def guard(self):
        if self.front() == "-" or self.expected != cursor():
            raise RuntimeError("takeover")

    def move(self, point):
        self.guard()
        assert u.SetCursorPos(*point)
        self.expected = point

    def hit(self, hwnd):
        self.guard()
        assert u.WindowFromPoint(w.POINT(*self.expected)) == hwnd

    def start(self):
        import targets

        targets._setup_protos()
        assert not any(targets.pid_alive(m["pid"]) for m in targets.load_members())
        assert targets.cmd_start() == 0
        self.members = {m["id"]: m for m in targets.load_members()}
        for name in "ABCD":
            self.handle(name)
        self.right, self.mid = targets.work_area()[2], sum(targets.work_area()[1::2]) // 2
        self.scale = u.GetDpiForWindow(self.handle("A")) / 96
        sleep(0.25)
        print("initial", self.front(), self.scale, flush=True)
        assert self.saved == cursor()
        if self.front() != "A":
            assert self.front() != "-" or u.GetForegroundWindow() == self.original
            import driver

            driver.do_click_member("A")
            self.expected = cursor()
        assert self.front() == "A"

    def launch(self):
        self.guard()
        self.move(tuple(a + 80 for a in rect(self.handle("A"))[:2]))
        start = clock()
        self.proc = subprocess.Popen([self.exe, "--dock", FIX])

        def ready():
            assert self.proc.poll() is None
            self.dock = u.FindWindowW("Static", "StackDock")
            return self.dock and pid(self.dock) == self.proc.pid and u.IsWindowVisible(self.dock)

        until(ready)
        self.small = rect(self.dock)
        import driver

        assert self.small == driver._rects()["capsule"]
        self.center = driver._center(self.small)
        self.away = tuple(a + 80 for a in rect(self.handle("A"))[:2])
        print(
            "ready", self.proc.pid, self.small, self.front(), (clock() - start) * 1000, flush=True
        )
        return start

    def expand(self):
        self.move(self.center)
        self.hit(self.dock)
        until(
            lambda: (
                self.guard() is None
                and rect(self.dock)[0] == self.right - int(208 * self.scale + 0.5)
            )
        )
        sleep(0.04)

    def leave(self):
        self.move(self.away)
        until(lambda: rect(self.dock) == self.small)

    def stop(self):
        if self.proc and self.proc.poll() is None:
            if pid(self.dock) == self.proc.pid:
                u.PostMessageW(self.dock, 16, 0, 0)
            try:
                self.proc.wait(3)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
            print("app exit", self.proc.returncode)

    def restore_foreground(self):
        if self.original_pid and pid(self.original) == self.original_pid:
            u.SetForegroundWindow(self.original)

    def cleanup(self):
        restore = self.front() != "-" and self.expected == cursor()
        self.stop()
        if restore and self.expected == cursor() and self.front() != "-":
            self.restore_foreground()
        if self.members:
            # 已移除成员的旧句柄不能再发 WM_CLOSE。
            live = [m for name, m in self.members.items() if self.valid(name)]
            (FIX / "run/members.json").write_text(json.dumps(live), encoding="utf8")
            subprocess.run([sys.executable, FIX / "targets.py", "stop"], check=True)
        if restore and self.expected == cursor():
            u.SetCursorPos(*self.saved)
            if self.front() != "-":
                self.restore_foreground()
        until(lambda: all(not self.valid(n) for n in self.members))
        sleep(0.15)
        if self.members:
            import shutil

            folder = DEBUG / f"fixture-{os.getpid()}"
            folder.mkdir(exist_ok=True, parents=True)
            for path in (FIX / "run").glob("events-*.jsonl"):
                shutil.copyfile(path, folder / path.name)
            import targets

            until(lambda: not any(targets.pid_alive(m["pid"]) for m in self.members.values()))

        print("removed", len(self.members), "restored", u.GetForegroundWindow() == self.original)

    @contextmanager
    def positioned(self, name: str, x: int, y: int, width: int, height: int):
        h = self.handle(name)
        placement = Placement()
        placement.length = c.sizeof(placement)
        before = rect(h)
        assert u.GetWindowPlacement(h, c.byref(placement))
        try:
            self.guard()
            assert u.SetWindowPos(self.handle(name), 0, x, y, width, height, 0x14)
            sleep(0.22)
            print(name, "position", before, placement.showCmd, (x, y, width, height), rect(h))
            yield
        finally:
            if self.valid(name):
                ok = u.SetWindowPlacement(h, c.byref(placement))
                print(name, "restore", ok, rect(h), rect(h) == before)

    def wheel(self, delta: int, name: str):
        import driver

        self.hit(self.dock)
        start = clock()
        driver.do_wheel(delta)
        until(lambda: self.front() == name, 0.8)
        return (clock() - start) * 1000

    def corner(self):
        import driver

        x, y, *_ = rect(self.dock)
        self.move((x + 1, y + 1))
        self.hit(self.handle("A"))
        offsets = driver._event_offsets()
        driver.do_click_xy(*self.expected)
        sleep(0.05)
        assert any(row["event"] == "lbuttondown" for row in driver._read_delta(offsets)["A"])
        print("through", x + 1, y + 1)

    def case(self, name: str):
        from unittest.mock import patch

        import driver

        original = driver._exec_step

        def checked(step, keys):
            self.guard()
            action = step["action"]
            if action == "key":
                assert self.front() == step["expected_member"]
            if action == "wheel":
                self.hit(self.dock)
            if action == "click_row":
                self.move(driver._row_center(step["row"]))
                self.hit(self.dock)
            if action in ("close_member", "click_member"):
                self.handle(step["id"])
            ok = original(step, keys)
            if action.startswith(("hover", "click", "leave")):
                self.expected = cursor()
            self.guard()
            return ok

        with patch.object(driver, "_exec_step", checked):
            assert driver.run_case(name) == 0, name
        self.leave()

    def settings(self):
        import driver

        self.move(self.center)
        self.hit(self.dock)
        driver._send_inputs([driver._mouse_input(8), driver._mouse_input(16)])

        def ready():
            h = u.FindWindowW(None, "外观设置")
            return h and pid(h) == self.proc.pid and u.IsWindowVisible(h)

        until(ready)
        sleep(0.35)
        h = u.FindWindowW(None, "外观设置")
        assert pid(h) == self.proc.pid
        print("settings", rect(h), self.front())
        return h

    def setting_click(self, h, x, y):
        import driver

        left, top, _, _ = rect(h)
        self.move((left + round(x * self.scale), top + round(y * self.scale)))
        self.guard()
        target = u.WindowFromPoint(w.POINT(*self.expected))
        assert pid(target) == self.proc.pid and u.GetAncestor(target, 2) == h
        driver._send_inputs([driver._mouse_input(2)])
        sleep(0.09)
        driver._send_inputs([driver._mouse_input(4)])
        sleep(0.3)

    def close_panel(self, h):
        assert pid(h) == self.proc.pid
        u.PostMessageW(h, 16, 0, 0)
        until(lambda: not u.IsWindow(h))
        sleep(0.2)
        print("after", self.front())

    def flow(self):
        import driver

        self.basic()
        proc = subprocess.Popen([self.exe, "--inspect", FIX])
        proc.wait(6)
        print("inspect", proc.pid, proc.returncode)
        self.case("initial-order")
        self.case("wheel-accumulate")
        self.case("rapid-leave-reenter")
        self.expand()
        self.move(driver._row_center(1))
        sleep(0.65)
        assert self.front() == "A"
        h = self.handle("B")
        assert not u.GetPropW(h, "AWM_PROTECTED")
        assert u.SetPropW(h, "AWM_PROTECTED", 1)
        try:
            sleep(0.45)
            assert not u.FindWindowW("Static", "Preview")
            assert pid(u.FindWindowW("Static", "Badge")) == self.proc.pid
        finally:
            if self.valid("B"):
                u.RemovePropW(h, "AWM_PROTECTED")
        self.leave()
        self.case("click-d-protected")
        self.expand()
        self.wheel(-120, "A")
        self.leave()
        h = self.settings()
        pick = subprocess.Popen([self.exe, "--pick"])
        sleep(0.35)
        self.setting_click(h, 120, 72)
        try:
            pick.wait(4)
        finally:
            if pick.poll() is None:
                pick.kill()
                pick.wait()
        print("pick", pick.pid, pick.returncode)
        self.setting_click(h, 565, 334)
        self.close_panel(h)
        self.case("wheel-disabled")
        h = self.settings()
        self.setting_click(h, 565, 334)
        self.setting_click(h, 511, 160)
        self.setting_click(h, 571, 160)
        self.setting_click(h, 565, 429)
        self.close_panel(h)
        self.case("close-before-activate")
        self.guard()
        for name in ["D", "A"]:
            self.handle(name)
            driver.do_close_member(name)
        until(lambda: not u.IsWindowVisible(self.dock))
        print("one left hidden", self.front())

    def basic(self):
        import driver

        with self.positioned("A", self.right - 610, self.mid - 240, 640, 480):
            self.leave()
            assert rect(self.dock) == self.small
            self.corner()
            offsets = driver._event_offsets()
            self.hit(self.handle("A"))
            driver.do_wheel(-120)
            sleep(0.1)
            assert any(row["event"] == "mousewheel" for row in driver._read_delta(offsets)["A"])
            self.expand()
            assert self.front() == "A"
            self.corner()
            self.move(self.center)
            self.wheel(-60, "A")
            sleep(0.15)
            assert self.front() == "A"
            self.wheel(-60, "B")
            sleep(0.1)
            self.guard()
            assert self.front() == "B"
            offsets = driver._event_offsets()
            driver.do_key(9)
            sleep(0.1)
            assert any(row["event"] == "keydown" for row in driver._read_delta(offsets)["B"])
            self.wheel(120, "A")
            self.leave()
            print("basic pass", self.front(), rect(self.dock))


class Placement(c.Structure):
    _fields_ = [
        ("length", w.DWORD),
        ("flags", w.DWORD),
        ("showCmd", w.DWORD),
        ("low", w.POINT),
        ("high", w.POINT),
        ("normal", w.RECT),
    ]


def main():
    if not __debug__:
        raise RuntimeError("requires assertions")
    import driver

    driver._setup_protos()
    driver._init_geometry(json.loads(driver.TOKENS_FILE.read_text(encoding="utf8")))

    # 用户接管后不抢回前台。等候一段无输入期再开始新的一轮。
    def idle_desktop():
        info = (w.DWORD * 2)(8, 0)
        assert u.GetLastInputInfo(c.byref(info))
        return (c.windll.kernel32.GetTickCount() - info[1]) % 2**32 > 5000

    until(idle_desktop, 25)
    with locked():
        run = Run(sys.argv[1])
        try:
            run.start()
            if len(sys.argv) > 2 and sys.argv[2] == "measure":
                from dock_metrics import measure

                measure(run)
            elif "resources" in sys.argv:
                from dock_metrics import resources

                resources(run)
            elif "clip" in sys.argv:
                from dock_video import demo

                demo(run)
            else:
                run.launch()
                if "panel" in sys.argv:
                    run.close_panel(run.settings())
                elif "flow" in sys.argv:
                    run.flow()
                else:
                    run.basic()
        finally:
            run.cleanup()


if __name__ == "__main__":
    main()
