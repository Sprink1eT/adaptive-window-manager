"""任务 70 无障碍验证：隔离启动原型，用 UI Automation 打印 QML 控件树。

用法::

    uv run python scripts/spikes/qtquick/uia_check.py

子进程在 finally 里终止，另有 ``--quit-after`` 自毁计时，不会残留窗口。
判据：``Accessible.name`` 是否出现在 UIA 的 Name 属性里，以及按钮是否带 Invoke 模式。
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import time
from pathlib import Path

import uiautomation as auto

HERE = Path(__file__).resolve().parent
WINDOW_TITLE = "QtQuick Spike"
EXPECTED_NAMES = (
    "设置面板",
    "最小化",
    "关闭",
    "动画风格",
    "简洁网格",
    "制图拟物",
    "速度",
    "华丽",
    "跟随系统动画开关",
    "写入 Python",
)
MAX_DEPTH = 10


def walk(ctrl: auto.Control, depth: int, out: list[dict[str, object]]) -> None:
    if depth > MAX_DEPTH:
        return
    out.append(
        {
            "depth": depth,
            "role": ctrl.ControlTypeName,
            "name": ctrl.Name,
            "aid": ctrl.AutomationId,
            "invoke": bool(ctrl.GetInvokePattern())
            if ctrl.ControlTypeName == "ButtonControl"
            else None,
        }
    )
    for child in ctrl.GetChildren():
        walk(child, depth + 1, out)


def find_window(timeout_s: float = 20.0) -> auto.Control | None:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        win = auto.WindowControl(searchDepth=1, Name=WINDOW_TITLE)
        if win.Exists(0, 0):
            return win
        time.sleep(0.3)
    return None


def invoke_write_button(win: auto.Control) -> bool:
    """经 UIA InvokePattern 点“写入 Python”：验证无障碍动作回调到 Python，界面数字随之更新。"""
    button = win.ButtonControl(searchDepth=12, Name="写入 Python")
    if not button.Exists(2, 0.2):
        return False
    pattern = button.GetInvokePattern()
    if pattern is None:
        return False
    pattern.Invoke()
    # 回显：QML 里的“Python 计数 N”文本随 Python 属性更新，UIA 的 Name 随之变化
    return bool(win.TextControl(searchDepth=12, Name="Python 计数 1").Exists(3, 0.2))


def main() -> int:
    proc = subprocess.Popen(
        [sys.executable, str(HERE / "main.py"), "--quit-after", "40"],
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        env={**os.environ, "PYTHONUTF8": "1"},
    )
    try:
        win = find_window()
        if win is None:
            print(json.dumps({"error": "找不到原型窗口"}, ensure_ascii=False))
            return 1
        time.sleep(1.5)  # 等 Qt 按需创建无障碍树
        nodes: list[dict[str, object]] = []
        walk(win, 0, nodes)
        for n in nodes:
            print(json.dumps(n, ensure_ascii=False))
        names = {str(n["name"]) for n in nodes}
        found = {name: any(name in s for s in names) for name in EXPECTED_NAMES}
        print(json.dumps({"summary": found, "total_nodes": len(nodes)}, ensure_ascii=False))
        invoked = invoke_write_button(win)
        print(json.dumps({"invoke_write_button": invoked}, ensure_ascii=False))
        return 0 if all(found.values()) and invoked else 2
    finally:
        proc.terminate()
        _, err = proc.communicate(timeout=10)
        print("子进程日志中的点击记录：", [ln for ln in err.splitlines() if "clicked" in ln])


if __name__ == "__main__":
    raise SystemExit(main())
