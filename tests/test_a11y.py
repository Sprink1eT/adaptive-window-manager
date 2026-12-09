"""Windows 真机 UIA 冒烟测试（任务 50a）。

用 ``scripts/ui_a11y_dump.py`` 的隔离启动模式：子进程用图库假后端显示设置窗口，
本进程通过 ``uiautomation`` 读取真实 UIA 树；窗口和临时配置在脚本的 ``finally`` 里清理。
非 Windows 平台跳过：``uiautomation`` 只支持 Windows UI Automation，云端 Linux 上跑不了，
这部分由任务 50a 的真机验收清单覆盖。
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path
from typing import Any

import pytest

pytestmark = pytest.mark.skipif(
    sys.platform != "win32",
    reason="UI Automation 仅在 Windows 可用；Linux 上跳过（任务 50a 由真机验收覆盖）",
)

_ROOT = Path(__file__).resolve().parent.parent
_SCRIPT = _ROOT / "scripts" / "ui_a11y_dump.py"
_PAGES = ("overview", "profiles", "rules", "learning", "general")
_BUTTON_ROLES = frozenset({"ButtonControl", "CheckBoxControl", "RadioButtonControl"})
_TIMEOUT_S = 180


@pytest.fixture(scope="module")
def dumps() -> dict[str, dict[str, Any]]:
    """每个页面只隔离启动一次；失败信息带上子进程日志便于排查。"""
    result: dict[str, dict[str, Any]] = {}
    for page in _PAGES:
        process = subprocess.run(
            [sys.executable, str(_SCRIPT), "--launch", "--json", "--page", page],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=_TIMEOUT_S,
            cwd=_ROOT,
        )
        assert process.returncode == 0, f"{page} 页 UIA 导出失败：\n{process.stderr}"
        parsed = json.loads(process.stdout)
        assert "nodes" in parsed, f"{page} 页 UIA 导出缺少 nodes：stdout={process.stdout[:300]!r}"
        result[page] = parsed
    return result


def _nodes(root: dict[str, Any]) -> list[dict[str, Any]]:
    nodes: list[dict[str, Any]] = []

    def walk(node: dict[str, Any]) -> None:
        nodes.append(node)
        for child in node.get("children", []):
            walk(child)

    walk(root)
    return nodes


def _by_name(nodes: list[dict[str, Any]]) -> dict[str, list[dict[str, Any]]]:
    grouped: dict[str, list[dict[str, Any]]] = {}
    for node in nodes:
        grouped.setdefault(node["name"], []).append(node)
    return grouped


def test_window_root_and_navigation(dumps: dict[str, dict[str, Any]]) -> None:
    from wm.ui.settings_window import NAV_ITEMS, WINDOW_TITLE

    dump = dumps["overview"]
    assert dump["source"] == "launch:overview"
    assert dump["hwnd"] > 0
    root = dump["nodes"]
    assert root["role"] == "WindowControl"
    assert root["name"] == WINDOW_TITLE
    names = {node["name"] for node in _nodes(root)}
    for _key, _icon, label in NAV_ITEMS:
        assert label in names, f"导航项缺少无障碍名称：{label}"
    assert "概览" in names


@pytest.mark.parametrize("page", _PAGES)
def test_interactive_buttons_have_names(dumps: dict[str, dict[str, Any]], page: str) -> None:
    nodes = _nodes(dumps[page]["nodes"])
    buttons = [node for node in nodes if node["role"] in _BUTTON_ROLES]
    assert buttons, f"{page} 页没有找到可交互按钮"
    missing = [node for node in buttons if not node["name"].strip()]
    assert not missing, f"{page} 页有无名按钮：{missing}"


@pytest.mark.parametrize("page", _PAGES)
def test_custom_controls_map_to_expected_roles(dumps: dict[str, dict[str, Any]], page: str) -> None:
    expected = {
        "Button": "ButtonControl",
        "IconButton": "ButtonControl",
        "NavButton": "CheckBoxControl",
        "ToggleSwitch": "CheckBoxControl",
        "SegmentOption": "RadioButtonControl",
        "StyleOptionCard": "RadioButtonControl",
    }
    nodes = _nodes(dumps[page]["nodes"])
    for node in nodes:
        role = expected.get(node["class_name"])
        if role is None:
            continue
        assert node["role"] == role, node
        assert node["name"].strip(), node


def test_overview_key_controls(dumps: dict[str, dict[str, Any]]) -> None:
    names = _by_name(_nodes(dumps["overview"]["nodes"]))
    # 图库假后端未暂停，Hero 卡上的按钮是“暂停”
    assert names["暂停"][0]["role"] == "ButtonControl"
    # 快捷键用 KeyCaps 展示，名称就是组合键
    assert "Ctrl+Alt+F" in names


def test_general_page_key_controls(dumps: dict[str, dict[str, Any]]) -> None:
    from wm import settings as settings_mod

    nodes = _nodes(dumps["general"]["nodes"])
    names = _by_name(nodes)
    assert any("不可撤销" in node["description"] for node in names["危险区"])
    for label in ("30 天", "90 天", "永久"):
        assert any(node["role"] == "RadioButtonControl" for node in names[label])
    autostart = names["开机自动启动"]
    assert any(
        node["role"] == "CheckBoxControl" and "toggle=on" in node["states"] for node in autostart
    ), autostart
    for label in settings_mod.HOTKEY_LABELS.values():
        assert label in names, f"快捷键行缺少标题：{label}"
    # 每行快捷键都有带名字的“更改 / 恢复默认快捷键”按钮（宽档布局）
    for label in settings_mod.HOTKEY_LABELS.values():
        assert names[f"更改{label}快捷键"][0]["role"] == "ButtonControl"
        assert names[f"还原{label}默认快捷键"][0]["role"] == "ButtonControl"
    assert names["重置全部快捷键"][0]["role"] == "ButtonControl"
    assert names["打开数据目录"][0]["role"] == "ButtonControl"
    assert names["打开日志"][0]["role"] == "ButtonControl"
    for name in ("恢复默认设置", "清除已学习的偏好与尺寸缓存", "清除全部本地数据", "查看清单"):
        assert any(node["role"] == "ButtonControl" for node in names[name])


def test_hotkey_recorder_has_named_edit_control(tmp_path: Path) -> None:
    # 在独立进程初始化 COM，避免其他测试模块收集时留下的 UIA 客户端跨线程复用。
    helper = tmp_path / "uia_recorder.py"
    helper.write_text(
        """import os, subprocess, sys
from pathlib import Path
import uiautomation as auto
sys.path.insert(0, str(Path.cwd() / 'scripts'))
import ui_a11y_dump as dump
ready = Path(sys.argv[1])
env = os.environ.copy()
env.pop('QT_QPA_PLATFORM', None)
env['LOCALAPPDATA'] = str(ready.parent / 'local')
env['APPDATA'] = str(ready.parent / 'roaming')
process = subprocess.Popen([sys.executable, str(Path.cwd() / 'scripts/ui_a11y_dump.py'),
                            '--serve', '--page', 'general', '--ready-file', str(ready)], env=env)
try:
    hwnd = dump._wait_for_hwnd(ready, process, 30)
    with auto.UIAutomationInitializerInThread():
        root = dump._wait_for_control(hwnd, 30)
        button = root.ButtonControl(Name='更改一键适配当前窗口快捷键', searchDepth=20)
        assert button.Exists(5)
        edit = root.EditControl(Name='录制一键适配当前窗口快捷键输入', searchDepth=20)
        for attempt in range(3):
            button.GetInvokePattern().Invoke()
            if edit.Exists(2):
                break
        assert edit.Exists(2)
        assert 'hotkey.recorder_input.fit' in edit.AutomationId
finally:
    dump._terminate(process)
""",
        encoding="utf-8",
    )
    result = subprocess.run(
        [sys.executable, str(helper), str(tmp_path / "ready")],
        cwd=_ROOT,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        timeout=_TIMEOUT_S,
    )
    assert result.returncode == 0, result.stderr
