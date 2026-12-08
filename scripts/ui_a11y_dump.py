"""UIA 无障碍夹具：打印本程序设置窗口的 UI Automation 树（任务 50a）。

用法::

    uv run python scripts/ui_a11y_dump.py                  # 打印正在运行的设置窗口
    uv run python scripts/ui_a11y_dump.py --launch         # 隔离启动示例设置窗口，打印后自动关闭
    uv run python scripts/ui_a11y_dump.py --launch --page general
    uv run python scripts/ui_a11y_dump.py --launch --json  # 机器可读输出（tests/test_a11y.py 用）

隔离启动模式 = 子进程 + 图库假后端：不读、不写 ``%LOCALAPPDATA%`` 里的真实配置，
临时日志放系统临时目录；打印结束（含出错）在 ``finally`` 里终止子进程，不残留窗口和进程。
子进程另有 120 秒自毁计时器，父进程异常退出时也不会长期残留。

实测属性映射（Windows 11 + PySide6 6.12，2026-12，见 docs/current/design-system.md 8.3）：

- ``QWidget.objectName`` → UIA ``AutomationId``，但它是**祖先链拼接**：没有 objectName 的
  控件用类名占位，所以 10 个“更改”按钮共享 ``...SettingCard.Button``；给实例设唯一
  objectName（如 ``apply``）后末尾变成 ``.apply``。定位控件请用 ``Name``，不要假设 Aid 唯一。
- ``setAccessibleName`` / 按钮文字 → UIA ``Name``。
- ``setAccessibleDescription`` → UIA ``FullDescription``（不是 ``HelpText``）。
- 可勾选按钮（``QAbstractButton`` + checkable）→ ``CheckBoxControl`` + TogglePattern。
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from contextlib import suppress
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(_ROOT / "src"))

if sys.platform == "win32":
    import uiautomation as auto
else:  # 非 Windows 只允许 --serve 启动界面本身，UIA 打印会给出明确提示
    auto = None  # type: ignore[assignment]

SETTINGS_TITLE = "自适应窗口管理器 · 设置"
PAGE_KEYS = ("overview", "profiles", "rules", "learning", "general")

_LAUNCH_TIMEOUT_S = 20.0
_UIA_READY_TIMEOUT_S = 10.0
_CHILD_LIFETIME_MS = 120_000
_MAX_NODES = 2000
_UIA_FULL_DESCRIPTION = 30159

_TOGGLE_STATES = {0: "off", 1: "on", 2: "indeterminate"}
_INVOKABLE_ROLES = frozenset(
    {
        "ButtonControl",
        "CheckBoxControl",
        "RadioButtonControl",
        "HyperlinkControl",
        "ListItemControl",
        "MenuItemControl",
        "TabItemControl",
    }
)


@dataclass
class A11yNode:
    role: str
    name: str
    automation_id: str = ""
    class_name: str = ""
    description: str = ""
    enabled: bool = True
    offscreen: bool = False
    focusable: bool = False
    states: list[str] = field(default_factory=list)
    children: list[A11yNode] = field(default_factory=list)


# --------------------------------------------------------------------------- 采集


def _pattern(control: Any, name: str) -> Any:
    """取 UIA 模式，不支持时返回 ``None``（uiautomation 的 GetPattern 会吞掉 COM 错误）。"""
    try:
        return control.GetPattern(getattr(auto.PatternId, name))
    except Exception:
        return None


def _describe_states(control: Any, role: str) -> list[str]:
    """把读屏器关心、且 UIA 能稳定给出的状态整理成短字符串。"""
    states: list[str] = []
    toggle = _pattern(control, "TogglePattern")
    if toggle is not None:
        with suppress(Exception):
            value = int(toggle.ToggleState)
            states.append(f"toggle={_TOGGLE_STATES.get(value, value)}")
    selection = _pattern(control, "SelectionItemPattern")
    if selection is not None:
        with suppress(Exception):
            states.append("selected" if selection.IsSelected else "not-selected")
    expand = _pattern(control, "ExpandCollapsePattern")
    if expand is not None:
        with suppress(Exception):
            states.append(f"expand={int(expand.ExpandCollapseState)}")
    value_pattern = _pattern(control, "ValuePattern")
    if value_pattern is not None:
        with suppress(Exception):
            if value_pattern.Value:
                states.append(f"value={value_pattern.Value!r}")
    if role in _INVOKABLE_ROLES and _pattern(control, "InvokePattern") is not None:
        states.append("invoke")
    return states


def _full_description(control: Any) -> str:
    try:
        return str(control.GetPropertyValue(_UIA_FULL_DESCRIPTION) or "")
    except Exception:
        return ""


def _describe(control: Any) -> A11yNode:
    """读取单个 UIA 元素；元素在采集途中消失时不抛异常。"""
    try:
        role = control.ControlTypeName or ""
        name = control.Name or ""
        node = A11yNode(
            role=role,
            name=name,
            automation_id=control.AutomationId or "",
            class_name=control.ClassName or "",
            description=_full_description(control),
            enabled=bool(control.IsEnabled),
            offscreen=bool(control.IsOffscreen),
            focusable=bool(control.IsKeyboardFocusable),
        )
        node.states = _describe_states(control, role)
        return node
    except Exception:
        return A11yNode(role="Unknown", name="")


def capture_tree(root: Any) -> A11yNode:
    """从窗口根节点开始采集整棵树（节点数有上限，防止表格类控件失控）。"""
    budget = [_MAX_NODES]

    def walk(control: Any) -> A11yNode:
        budget[0] -= 1
        node = _describe(control)
        if budget[0] > 0:
            try:
                children = control.GetChildren()
            except Exception:
                children = []
            node.children = [walk(child) for child in children]
        return node

    return walk(root)


def _format_tree(node: A11yNode, lines: list[str], indent: int = 0) -> None:
    parts = [f"{'  ' * indent}{node.role}", f"name={node.name!r}"]
    if node.automation_id:
        parts.append(f"id={node.automation_id}")
    if node.class_name:
        parts.append(f"class={node.class_name}")
    if node.description:
        parts.append(f"desc={node.description!r}")
    markers = [
        label
        for label, on in (
            ("disabled", not node.enabled),
            ("offscreen", node.offscreen),
            ("focusable", node.focusable),
        )
        if on
    ]
    markers += node.states
    if markers:
        parts.append("[" + " ".join(markers) + "]")
    lines.append(" ".join(parts))
    for child in node.children:
        _format_tree(child, lines, indent + 1)


# --------------------------------------------------------------------------- 隔离启动


def _serve(page: str, ready_file: Path) -> int:
    """子进程模式：用图库假后端显示设置窗口，把窗口句柄写给父进程后进入事件循环。"""
    from PySide6.QtCore import QTimer
    from PySide6.QtWidgets import QApplication

    from wm.ui.settings_window import SettingsWindow, _DemoBackend
    from wm.ui.theme_manager import ensure_installed

    app = QApplication([])
    ensure_installed(app)
    window = SettingsWindow(_DemoBackend(), backdrop=False)
    window.show_and_raise()
    window.navigate(page, animate=False)
    ready_file.write_text(f"{int(window.winId())}\n{os.getpid()}", encoding="utf-8")
    QTimer.singleShot(_CHILD_LIFETIME_MS, app.quit)
    return int(app.exec())


def _wait_for_hwnd(ready_file: Path, process: subprocess.Popen[Any], timeout: float) -> int:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"隔离设置窗口提前退出（退出码 {process.returncode}）")
        try:
            lines = ready_file.read_text(encoding="utf-8").splitlines()
            if lines:
                return int(lines[0])
        except (FileNotFoundError, ValueError):
            pass
        time.sleep(0.05)
    raise TimeoutError("等待隔离设置窗口启动超时")


def _wait_for_control(hwnd: int, timeout: float) -> Any:
    """轮询直到 UIA 能读到窗口且已有子节点（刚 show 的窗口可能还没建好可访问树）。"""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        control = auto.ControlFromHandle(hwnd)  # type: ignore[union-attr]
        if control is not None:
            try:
                if control.GetChildren():
                    return control
            except Exception:
                pass
        time.sleep(0.1)
    raise RuntimeError("UI Automation 没有暴露隔离设置窗口")


def _terminate(process: subprocess.Popen[Any]) -> None:
    if process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=10)


def _launch_and_capture(page: str) -> tuple[int, A11yNode]:
    """隔离启动一个设置窗口，采集完在 ``finally`` 里关闭子进程并清理临时目录。"""
    workdir = Path(tempfile.mkdtemp(prefix="awm-a11y-"))
    ready_file = workdir / "window.txt"
    log_path = workdir / "child.log"
    env = os.environ.copy()
    env.pop("QT_QPA_PLATFORM", None)  # UIA 需要真实窗口，禁止被外部环境改成 offscreen
    env["LOCALAPPDATA"] = str(workdir / "local")  # 隔离 Qt / 程序的本地数据目录
    env["APPDATA"] = str(workdir / "roaming")
    env["AWM_NO_MICA"] = "1"
    creationflags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    failed: Exception | None = None
    log = log_path.open("w", encoding="utf-8")
    try:
        process = subprocess.Popen(
            [
                sys.executable,
                str(Path(__file__).resolve()),
                "--serve",
                "--page",
                page,
                "--ready-file",
                str(ready_file),
            ],
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
            creationflags=creationflags,
        )
        try:
            hwnd = _wait_for_hwnd(ready_file, process, _LAUNCH_TIMEOUT_S)
            with auto.UIAutomationInitializerInThread():  # type: ignore[union-attr]
                control = _wait_for_control(hwnd, _UIA_READY_TIMEOUT_S)
                return hwnd, capture_tree(control)
        except Exception as exc:
            failed = exc
            raise
        finally:
            _terminate(process)
    finally:
        log.close()
        if failed is not None:
            tail = log_path.read_text(encoding="utf-8", errors="replace")[-2000:]
            if tail.strip():
                print(f"--- 隔离窗口子进程日志 ---\n{tail}", file=sys.stderr)
        shutil.rmtree(workdir, ignore_errors=True)


# --------------------------------------------------------------------------- 查找已运行窗口


def _find_running() -> tuple[int, A11yNode] | None:
    """查找已运行的设置窗口并在同一 COM 会话里采集（跨上下文复用 COM 指针不安全）。"""
    with auto.UIAutomationInitializerInThread():  # type: ignore[union-attr]
        for props in ({"Name": SETTINGS_TITLE}, {"ClassName": "SettingsWindow"}):
            control = auto.WindowControl(searchDepth=2, **props)  # type: ignore[union-attr]
            if control.Exists(1.0, 0.2):
                return int(control.NativeWindowHandle), capture_tree(control)
    return None


# --------------------------------------------------------------------------- 入口


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="打印本程序设置窗口的 UIA 树")
    parser.add_argument("--launch", action="store_true", help="隔离启动示例设置窗口后再打印")
    parser.add_argument(
        "--page", choices=PAGE_KEYS, default="overview", help="隔离启动时打开的页面"
    )
    parser.add_argument("--json", action="store_true", help="输出 JSON（供测试解析）")
    parser.add_argument("--serve", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--ready-file", help=argparse.SUPPRESS)
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    if args.serve:
        if not args.ready_file:
            print("--serve 需要 --ready-file", file=sys.stderr)
            return 2
        return _serve(args.page, Path(args.ready_file))
    # 中文输出走 UTF-8，测试进程按 utf-8 解析管道（被特殊包装的 stdout 没有 reconfigure）
    reconfigure = getattr(sys.stdout, "reconfigure", None)
    if reconfigure is not None:
        reconfigure(encoding="utf-8", errors="replace")
    if sys.platform != "win32":
        print(
            "UIA 夹具只能在 Windows 上运行：uiautomation 依赖 Windows UI Automation。",
            file=sys.stderr,
        )
        return 2
    if args.launch:
        hwnd, root = _launch_and_capture(args.page)
        source = f"launch:{args.page}"
    else:
        found = _find_running()
        if found is None:
            print(
                "没有找到正在运行的设置窗口。先打开“设置”，或用 --launch 隔离启动一个。",
                file=sys.stderr,
            )
            return 1
        hwnd, root = found
        source = "running"
    if args.json:
        payload = {"hwnd": hwnd, "title": SETTINGS_TITLE, "source": source, "nodes": asdict(root)}
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 0
    print(f"# 窗口: {SETTINGS_TITLE}  hwnd={hwnd}  来源={source}")
    print("# 定位控件用 Name；AutomationId 是 objectName 祖先链，同类型控件会重复。")
    lines: list[str] = []
    _format_tree(root, lines)
    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    sys.exit(main())
