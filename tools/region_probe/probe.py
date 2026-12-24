"""#342 仅隔离 Windows 虚拟机。只观察当前线程新建、内容为空的原生窗口。"""

import ctypes as c
import json
import os
import sys
from contextlib import contextmanager
from ctypes import wintypes as w
from pathlib import Path


def require(condition, code):
    if not condition:
        raise RuntimeError(code)


def unique_panel(panels):
    # 只提供容器候选。没有证据表明其中哪一段是最新回复。
    return panels[0] if len(panels) == 1 else None


def caption_strip(left, top, right, bottom, is_caption):
    # 扫过标准标题栏中段，验证整块中每个像素。命中一个点不能代表相邻区域。
    y = (top + bottom) // 2
    if y - 3 < top or y + 4 > bottom:
        return None
    for x in range(left + 8, right - 63, 16):
        if all(is_caption(i, j) for j in range(y - 3, y + 4) for i in range(x, x + 64)):
            return x, y - 3, 64, 7
    return None


def api(dll, name, result, *args):
    fn = getattr(dll, name)
    fn.restype, fn.argtypes = result, args
    return fn


def bind():
    u, k, dwm = c.windll.user32, c.windll.kernel32, c.windll.dwmapi
    h, d, i, s, p, b = w.HANDLE, w.DWORD, c.c_int, w.LPCWSTR, c.c_void_p, w.BOOL
    global user, thread, module, create, destroy, owner, rect, client, screen, bounds
    global show, visible, hit, style, get_window, class_name, ancestor
    user = u
    thread = api(k, "GetCurrentThreadId", d)()
    module = api(k, "GetModuleHandleW", h, s)(None)
    create = api(u, "CreateWindowExW", h, d, s, s, d, i, i, i, i, h, h, h, p)
    destroy = api(u, "DestroyWindow", b, h)
    owner = api(u, "GetWindowThreadProcessId", d, h, p)
    rect = api(u, "GetWindowRect", b, h, p)
    client = api(u, "GetClientRect", b, h, p)
    screen = api(u, "ClientToScreen", b, h, p)
    bounds = api(dwm, "DwmGetWindowAttribute", i, h, d, p, d)
    show = api(u, "ShowWindow", b, h, i)
    visible = api(u, "IsWindowVisible", b, h)
    hit = api(u, "SendMessageW", c.c_ssize_t, h, d, c.c_size_t, c.c_ssize_t)
    style = api(u, "GetWindowLongPtrW", c.c_ssize_t, h, i)
    get_window = api(u, "GetWindow", h, h, d)
    class_name = api(u, "GetClassNameW", i, h, w.LPWSTR, i)
    ancestor = api(u, "GetAncestor", h, h, d)
    require(module and api(u, "SetThreadDpiAwarenessContext", h, h)(-4), "dpi")
    check_desktop()


def check_desktop():
    h, d, p = w.HANDLE, w.DWORD, c.c_void_p

    def object_name(handle):
        buf, n = c.create_unicode_buffer(128), d()
        fn = api(user, "GetUserObjectInformationW", w.BOOL, h, c.c_int, p, d, p)
        require(handle and fn(handle, 2, buf, c.sizeof(buf), c.byref(n)), "desktop")
        return buf.value

    desktop = api(user, "OpenInputDesktop", h, d, w.BOOL, d)(0, False, 1)
    require(desktop, "no_input_desktop")
    try:
        require(
            object_name(api(user, "GetProcessWindowStation", h)()) == "WinSta0"
            and object_name(api(user, "GetThreadDesktop", h, d)(thread)) == "Default"
            and object_name(desktop) == "Default",
            "desktop",
        )
    finally:
        require(api(user, "CloseDesktop", w.BOOL, h)(desktop), "close_desktop")


def owned(hwnd, root):
    pid = w.DWORD()
    require(
        hwnd
        and owner(hwnd, c.byref(pid)) == thread
        and pid.value == os.getpid()
        and ancestor(hwnd, 2) == root,
        "ownership",
    )


@contextmanager
def fixture(panels, framed=True):
    # 自行注册的标准窗口只使用系统默认过程，避免触发第三方代码。
    root = create(
        0x08000000,
        "AwmBlank342",
        None,
        0x00CF0000 if framed else 0x80000000,
        50,
        50,
        600,
        400,
        None,
        None,
        module,
        None,
    )
    owned(root, root)
    try:
        children = set()
        for box in panels:
            # WS_VISIBLE | WS_CHILD | ES_MULTILINE | ES_READONLY
            child = create(0, "EDIT", None, 0x50000804, *box, root, None, module, None)
            owned(child, root)
            children.add(child)
        show(root, 4)  # SW_SHOWNOACTIVATE
        require(visible(root), "not_visible")
        yield root, children
    finally:
        owned(root, root)
        require(destroy(root), "cleanup")


def observe(root, known_children):
    owned(root, root)
    frame, size, pt = w.RECT(), w.RECT(), w.POINT()
    require(
        bounds(root, 9, c.byref(frame), c.sizeof(frame)) == 0
        and client(root, c.byref(size))
        and screen(root, c.byref(pt)),
        "bounds",
    )
    require(
        -32768 <= frame.left < frame.right <= 32767 and -32768 <= frame.top < frame.bottom <= 32767,
        "overflow",
    )

    # WM_NCHITTEST 仅发往本线程自建的根窗口；不发送键鼠事件。
    def caption(x, y):
        return hit(root, 0x84, 0, (x & 65535) | ((y & 65535) << 16)) == 2

    strip = caption_strip(frame.left, frame.top, frame.right, pt.y, caption)
    boxes, seen = [], set()
    child = get_window(root, 5)  # GW_CHILD
    while child:
        require(child in known_children and child not in seen, "unexpected_child")
        owned(child, root)
        seen.add(child)
        klass = c.create_unicode_buffer(64)
        require(class_name(child, klass, len(klass)), "class")
        if visible(child) and klass.value.upper() == "EDIT" and style(child, -16) & 0x804 == 0x804:
            r = w.RECT()
            require(rect(child, c.byref(r)), "panel_bounds")
            require(
                pt.x <= r.left < r.right <= pt.x + size.right
                and pt.y <= r.top < r.bottom <= pt.y + size.bottom,
                "outside",
            )
            boxes.append((r.left - pt.x, r.top - pt.y, r.right - r.left, r.bottom - r.top))
        child = get_window(child, 2)  # GW_HWNDNEXT
    require(seen == known_children, "incomplete")
    return strip, unique_panel(boxes)


def run():
    bind()

    class WindowClass(c.Structure):
        _fields_ = [
            ("style", w.UINT),
            ("proc", c.c_void_p),
            ("extra", c.c_int),
            ("window", c.c_int),
            ("instance", w.HINSTANCE),
            ("icon", w.HANDLE),
            ("cursor", w.HANDLE),
            ("brush", w.HANDLE),
            ("menu", w.LPCWSTR),
            ("name", w.LPCWSTR),
        ]

    wc = WindowClass()
    wc.proc = c.cast(user.DefWindowProcW, c.c_void_p)
    wc.instance, wc.name = module, "AwmBlank342"
    require(api(user, "RegisterClassW", w.WORD, c.c_void_p)(c.byref(wc)), "register")
    left, right = (16, 25, 212, 210), (310, 25, 212, 210)
    correct = unknown = titles = 0
    for panels, framed in [
        ([left], True),
        ([right], True),
        ([left, right], True),
        ([], True),
        ([left], False),
    ]:
        with fixture(panels, framed) as (window, children):
            title, found = observe(window, children)
            require((title is not None) == framed, "caption_mismatch")
            require(found == (panels[0] if len(panels) == 1 else None), "panel_mismatch")
            titles += int(title is not None)
            correct += int(found is not None)
            unknown += int(found is None)
    return dict(
        cases=5,
        title_candidate=titles,
        panel_candidate=correct,
        panel_unknown=unknown,
        semantic_target_verified=0,
    )


if __name__ == "__main__":
    allowed = (
        sys.platform == "win32"
        and c.sizeof(c.c_void_p) == 8
        and os.getenv("RUNNER_ENVIRONMENT") == "github-hosted"
        and os.getenv("GITHUB_REPOSITORY") == "Sprink1eT/adaptive-window-manager"
        and os.getenv("GITHUB_HEAD_REF") == "codex/342-window-signals"
        and os.getenv("GITHUB_EVENT_NAME") == "pull_request"
        and os.getenv("RUNNER_TEMP")
    )
    if not allowed:
        sys.exit("not_hosted")
    lock = Path(os.environ["RUNNER_TEMP"]) / "awm-spike-measure.lock"
    try:
        with lock.open("x") as owned_lock:
            try:
                report = run()
            finally:
                owned_lock.close()
                lock.unlink()
    except RuntimeError as error:
        sys.exit(str(error) if type(error) is RuntimeError else "probe_error")
    except Exception:
        sys.exit("probe_error")
    print(json.dumps(report))
