"""从旧版 ``wm.autostart`` 导出共有行为样例，供 Python 与 Rust 对拍（任务 81）。

共有部分只有两件：冻结打包形态的命令拼法（``"<exe>" --autostart``）与
从命令行抽 exe 的规则。期望一律由旧实现现场算出，不手抄字符串；带
``-m wm.app`` 的模块形态新版不产出，只对拍“能抽出同一 exe 且认出
``--autostart`` 独立参数”。样例被截断时，计数断言与全量比较双双失败。
"""

import json
import sys
from pathlib import Path

import pytest

from wm import autostart

FIXTURE = (
    Path(__file__).resolve().parents[1]
    / "app/src-tauri/crates/wm-core/tests/fixtures/autostart.json"
)

# 冻结形态的 exe 路径：含空格、中文与普通目录各一，覆盖引号拼接的真实场景。
FROZEN_EXES: tuple[str, ...] = (
    r"C:\Program Files\AdaptiveWM\AdaptiveWM.exe",
    r"C:\Users\Some One\App\AdaptiveWM.exe",
    r"C:\Users\某用户\AdaptiveWM 测试\AdaptiveWM.exe",
)

# 模块形态的解释器路径：旧版 ``build_command(exe)`` 恒拼 ``-m wm.app``。
MODULE_EXES: tuple[str, ...] = (
    r"C:\Program Files\py\pythonw.exe",
    r"C:\venv\pythonw.exe",
    r"C:\Users\某用户\py\pythonw.exe",
)

# 不经构造函数的抽取输入：不带引号、缺参数、参数形似（--autostart-extra）与空引号。
EXTRA_EXTRACT_COMMANDS: tuple[str, ...] = (
    r"C:\py\pythonw.exe -m wm.app --autostart",
    r"C:\py\pythonw.exe -m wm.app",
    r'"C:\App\AdaptiveWM.exe"',
    r'"C:\App\AdaptiveWM.exe" --autostart-extra',
    r'"" --autostart',
)

# 导出样例时写死的条目数；改动清单必须同步改这里（Rust 侧同值双查）。
EXPECTED_COUNTS = {"build_frozen": 3, "build_module": 3, "extract": 11}


def _frozen_build(exe: str) -> str:
    """模拟打包冻结态调用旧版无参构造，借其分支算出共有拼法。"""
    old_executable = sys.executable
    had_frozen = hasattr(sys, "frozen")
    old_frozen = getattr(sys, "frozen", None)
    try:
        sys.executable = exe
        sys.frozen = True  # type: ignore[attr-defined]
        return autostart.build_command()
    finally:
        sys.executable = old_executable
        if had_frozen:
            sys.frozen = old_frozen  # type: ignore[attr-defined]
        elif hasattr(sys, "frozen"):
            delattr(sys, "frozen")


def collect_original_cases() -> dict:
    """调用旧实现采集对拍样例：冻结拼法、模块拼法与抽取规则。"""
    build_frozen = [{"exe": exe, "command": _frozen_build(exe)} for exe in FROZEN_EXES]
    build_module = [{"exe": exe, "command": autostart.build_command(exe)} for exe in MODULE_EXES]
    commands = (
        [case["command"] for case in build_frozen]
        + [case["command"] for case in build_module]
        + list(EXTRA_EXTRACT_COMMANDS)
    )
    extract = [
        {
            "command": command,
            "executable": autostart._extract_exe(command),
            "has_autostart": autostart.AUTOSTART_ARGUMENT in command.split(),
        }
        for command in commands
    ]
    return {
        "build_frozen": build_frozen,
        "build_module": build_module,
        "extract": extract,
    }


def export() -> None:
    FIXTURE.parent.mkdir(parents=True, exist_ok=True)
    FIXTURE.write_text(json.dumps(collect_original_cases(), indent=2) + "\n", encoding="utf-8")


def assert_original_cases(cases: dict) -> None:
    for section, expected in EXPECTED_COUNTS.items():
        assert len(cases[section]) == expected, section
    assert cases == collect_original_cases()


def test_old_against_fixture() -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    assert_original_cases(cases)
    for case in cases["build_module"]:
        assert autostart._extract_exe(case["command"]) == case["exe"]
    for case in cases["extract"]:
        assert autostart._extract_exe(case["command"]) == case["executable"]
        assert (autostart.AUTOSTART_ARGUMENT in case["command"].split()) is case["has_autostart"]


def test_truncated_fixture_is_rejected(tmp_path: Path) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    cases["extract"] = cases["extract"][:1]
    fixture = tmp_path / "truncated.json"
    fixture.write_text(json.dumps(cases), encoding="utf-8")
    with pytest.raises(AssertionError):
        assert_original_cases(json.loads(fixture.read_text(encoding="utf-8")))


def test_deleted_entry_fixture_is_rejected(tmp_path: Path) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    del cases["build_frozen"][-1]
    fixture = tmp_path / "deleted.json"
    fixture.write_text(json.dumps(cases), encoding="utf-8")
    with pytest.raises(AssertionError):
        assert_original_cases(json.loads(fixture.read_text(encoding="utf-8")))


if __name__ == "__main__" and sys.argv[1:] == ["--export"]:
    export()
