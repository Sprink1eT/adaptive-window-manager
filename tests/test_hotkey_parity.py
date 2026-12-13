"""从旧版热键解析断言导出样例，供 Python 与 Rust 对拍（任务 78）。

输入清单抄自 ``tests/test_hotkey.py`` 的参数化用例（合法解析、非法解析、
无修饰放宽）与默认组合；期望一律由旧 ``wm._hotkey_probe`` 现场算出，
不手抄数值。样例被截断时，计数断言与全量比较双双失败。
"""

import json
import sys
from pathlib import Path

import pytest

from wm._hotkey_probe import format_combo, parse_hotkey, parse_persistent_hotkey
from wm.settings import DEFAULT_HOTKEYS

FIXTURE = (
    Path(__file__).resolve().parents[1] / "app/src-tauri/crates/wm-core/tests/fixtures/hotkey.json"
)

# 与 test_hotkey.py 的 test_parse_hotkey_valid_combos 相同的输入（期望不抄）。
VALID_INPUTS: tuple[str, ...] = (
    "Ctrl+F",
    "ctrl+alt+f",
    "  Alt + Ctrl + f  ",
    "Control+Shift+9",
    "Win+0",
    "Meta+Alt+F1",
    "Super+F12",
    "Ctrl+Alt+Shift+Win+F24",
    "Ctrl+Space",
    "Alt+Enter",
    "Ctrl+Shift+Esc",
    "Ctrl+Left",
    "Ctrl+Right",
    "Ctrl+Up",
    "Ctrl+Down",
    "Ctrl+Plus",
    "Ctrl+Minus",
)

# 与 test_parse_hotkey_allow_no_modifier_accepts_bare_keys 相同的单键输入。
BARE_INPUTS: tuple[str, ...] = ("Esc", "Enter", "Left", "Right", "Up", "Down")

# 与 test_parse_hotkey_invalid_combos_raise_value_error 相同的输入。
INVALID_INPUTS: tuple[str, ...] = (
    "",
    "   ",
    "F",
    "F1",
    "Space",
    "Ctrl",
    "Ctrl+Alt",
    "Ctrl+",
    "+F",
    "Ctrl++F",
    "Ctrl+Ctrl+F",
    "Ctrl+Control+F",
    "Alt+Alt+S",
    "Ctrl+A+B",
    "Ctrl+F0",
    "Ctrl+F25",
    "Ctrl+UnknownKey",
    "Ctrl+中",
)

# 与 test_parse_hotkey_allow_no_modifier_keeps_other_validation 相同的放宽后非法输入。
INVALID_ALLOW_INPUTS: tuple[str, ...] = ("", "Shift", "UnknownKey", "Esc+Enter")

# 持久化判定输入：含默认合法、仅 Shift、裸键与格式错误各一类。
PERSISTENT_INPUTS: tuple[str, ...] = (
    "Ctrl+Alt+F",
    "Ctrl+Alt+Shift+F",
    "Win+L",
    "Shift+F",
    "Shift+Space",
    "F",
    "Esc",
    "Ctrl+UnknownKey",
)

# 导出样例时写死的条目数；改动清单必须同步改这里（Rust 侧同值双查）。
EXPECTED_COUNTS = {"valid": 33, "invalid": 22, "persistent": 8, "format": 31, "defaults": 10}


def _error_category(message: str) -> str:
    """把旧版异常消息归类为跨语言稳定的错误类别名。"""
    rules = (
        ("必须至少包含一个修饰键", "missing_modifier"),
        ("只能包含一个主键", "multiple_primary_keys"),
        ("缺少主键", "missing_primary_key"),
        ("重复修饰键", "duplicate_modifier"),
        ("不支持的按键", "unsupported_key"),
        ("空项", "empty_token"),
        ("不能为空", "empty"),
    )
    for keyword, category in rules:
        if keyword in message:
            return category
    raise AssertionError(f"未知错误消息: {message!r}")


def collect_original_cases() -> dict:
    """调用旧实现采集完整对拍样例（合法、非法、持久化、格式化与默认表）。"""
    valid: list[dict] = []
    seen_pairs: list[tuple[int, int]] = []
    for combo in (*VALID_INPUTS, *DEFAULT_HOTKEYS.values()):
        mods, vk = parse_hotkey(combo)
        valid.append({"input": combo, "allow_no_modifier": False, "modifiers": mods, "vk": vk})
        seen_pairs.append((mods, vk))
    for combo in BARE_INPUTS:
        mods, vk = parse_hotkey(combo, allow_no_modifier=True)
        valid.append({"input": combo, "allow_no_modifier": True, "modifiers": mods, "vk": vk})
        seen_pairs.append((mods, vk))

    invalid: list[dict] = []
    for combo in INVALID_INPUTS:
        with pytest.raises(ValueError) as excinfo:
            parse_hotkey(combo)
        invalid.append(
            {
                "input": combo,
                "allow_no_modifier": False,
                "error": _error_category(str(excinfo.value)),
            }
        )
    for combo in INVALID_ALLOW_INPUTS:
        with pytest.raises(ValueError) as excinfo:
            parse_hotkey(combo, allow_no_modifier=True)
        invalid.append(
            {
                "input": combo,
                "allow_no_modifier": True,
                "error": _error_category(str(excinfo.value)),
            }
        )

    persistent = [
        {"input": combo, "persistent": parse_persistent_hotkey(combo) is not None}
        for combo in PERSISTENT_INPUTS
    ]

    format_cases: list[dict] = []
    for mods, vk in seen_pairs:
        if (mods, vk) in {(c["modifiers"], c["vk"]) for c in format_cases}:
            continue
        format_cases.append({"modifiers": mods, "vk": vk, "text": format_combo(mods, vk)})

    return {
        "valid": valid,
        "invalid": invalid,
        "persistent": persistent,
        "format": format_cases,
        "defaults": dict(DEFAULT_HOTKEYS),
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
    for case in cases["valid"]:
        assert parse_hotkey(case["input"], allow_no_modifier=case["allow_no_modifier"]) == (
            case["modifiers"],
            case["vk"],
        )
    for case in cases["invalid"]:
        with pytest.raises(ValueError) as excinfo:
            parse_hotkey(case["input"], allow_no_modifier=case["allow_no_modifier"])
        assert _error_category(str(excinfo.value)) == case["error"]
    for case in cases["persistent"]:
        assert (parse_persistent_hotkey(case["input"]) is not None) is case["persistent"]
    for case in cases["format"]:
        assert format_combo(case["modifiers"], case["vk"]) == case["text"]
    assert cases["defaults"] == DEFAULT_HOTKEYS


def test_truncated_fixture_is_rejected(tmp_path: Path) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    cases["valid"] = cases["valid"][:1]
    fixture = tmp_path / "truncated.json"
    fixture.write_text(json.dumps(cases), encoding="utf-8")
    with pytest.raises(AssertionError):
        assert_original_cases(json.loads(fixture.read_text(encoding="utf-8")))


def test_deleted_entry_fixture_is_rejected(tmp_path: Path) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    del cases["format"][-1]
    fixture = tmp_path / "deleted.json"
    fixture.write_text(json.dumps(cases), encoding="utf-8")
    with pytest.raises(AssertionError):
        assert_original_cases(json.loads(fixture.read_text(encoding="utf-8")))


if __name__ == "__main__" and sys.argv[1:] == ["--export"]:
    export()
