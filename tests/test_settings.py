"""设置文件读写与纠错。"""

from __future__ import annotations

import json
from pathlib import Path

from wm.settings import (
    DEFAULT_HOTKEYS,
    HOTKEY_LABELS,
    KEYBOARD_PRESETS,
    Settings,
    default_hotkeys_for_preset,
    load_settings,
    save_settings,
)


def test_missing_file_gives_defaults(tmp_path: Path) -> None:
    assert load_settings(tmp_path / "nope.json") == Settings()


def test_roundtrip(tmp_path: Path) -> None:
    path = tmp_path / "sub" / "s.json"
    st = Settings(
        height_style="ratio",
        custom_ratio=1.25,
        toast_timeout_s=12,
        keyboard_preset="compact_75",
    )
    st.hotkeys["fit"] = "Ctrl+Alt+G"
    save_settings(st, path)
    assert load_settings(path) == st
    assert not path.with_suffix(".json.tmp").exists()


def test_corrupt_file_falls_back(tmp_path: Path) -> None:
    path = tmp_path / "s.json"
    path.write_text("{ not json", encoding="utf-8")
    assert load_settings(path) == Settings()


def test_invalid_values_are_corrected(tmp_path: Path) -> None:
    path = tmp_path / "s.json"
    path.write_text(
        json.dumps(
            {
                "height_style": "weird",
                "custom_ratio": 99,
                "toast_timeout_s": "x",
                "keyboard_preset": "unknown_preset",
                "hotkeys": {"fit": "", "unknown": "Ctrl+Q", "undo": "Ctrl+Alt+U"},
                "extra": 1,
            }
        ),
        encoding="utf-8",
    )
    st = load_settings(path)
    assert st.height_style == "aspect"
    assert st.custom_ratio == 2.5
    assert st.toast_timeout_s == 8
    assert st.keyboard_preset == "standard"
    assert st.hotkeys["fit"] == DEFAULT_HOTKEYS["fit"]
    assert st.hotkeys["undo"] == "Ctrl+Alt+U"
    assert "unknown" not in st.hotkeys


def test_default_hotkeys_match_hotkey_module() -> None:
    from wm.hotkey import DEFAULT_HOTKEYS as HK

    assert dict(HK) == DEFAULT_HOTKEYS
    assert set(HOTKEY_LABELS) == set(DEFAULT_HOTKEYS)


def test_keyboard_presets_have_no_f_keys_backquote_or_nav() -> None:
    assert KEYBOARD_PRESETS == ("standard", "compact_75")
    for preset in KEYBOARD_PRESETS:
        combos = default_hotkeys_for_preset(preset)
        assert combos == DEFAULT_HOTKEYS
        for combo in combos.values():
            parts = [p.strip().lower() for p in combo.split("+")]
            primary = parts[-1]
            assert primary != "`"
            assert not (primary.startswith("f") and primary[1:].isdigit())
            assert primary not in {"home", "end", "pgup", "pgdn", "pageup", "pagedown", "del"}


def test_legacy_backquote_hotkeys_migrate_once(tmp_path: Path) -> None:
    """老配置仍是旧默认 Ctrl+Alt+` 时自动迁至新默认并设提示标记；用户自定义键保留。"""
    legacy_path = tmp_path / "legacy.json"
    legacy_path.write_text(
        json.dumps(
            {
                "hotkeys": {
                    "fit": "Ctrl+Alt+F",
                    "cycle_stack": "Ctrl+Alt+`",
                    "cycle_stack_back": "Ctrl+Alt+Shift+`",
                }
            }
        ),
        encoding="utf-8",
    )
    migrated = load_settings(legacy_path)
    assert migrated.hotkeys["cycle_stack"] == "Ctrl+Alt+."
    assert migrated.hotkeys["cycle_stack_back"] == "Ctrl+Alt+,"
    assert migrated.hotkeys["toggle_capsule"] == "Ctrl+Alt+E"
    assert migrated.hotkeys["open_settings"] == "Ctrl+Alt+O"
    assert migrated.hotkey_migration_notice is True

    # 提示一次并保存后，再次读取不再重复提示
    migrated.hotkey_migration_notice = False
    save_settings(migrated, legacy_path)
    reloaded = load_settings(legacy_path)
    assert reloaded.hotkey_migration_notice is False

    # 老配置中用户已自定义 cycle_stack，不应被覆盖
    custom_path = tmp_path / "custom.json"
    custom_path.write_text(
        json.dumps(
            {
                "hotkeys": {
                    "cycle_stack": "Ctrl+Alt+N",
                    "cycle_stack_back": "Ctrl+Alt+P",
                }
            }
        ),
        encoding="utf-8",
    )
    custom = load_settings(custom_path)
    assert custom.hotkeys["cycle_stack"] == "Ctrl+Alt+N"
    assert custom.hotkeys["cycle_stack_back"] == "Ctrl+Alt+P"
    assert custom.hotkey_migration_notice is False


def test_legacy_backquote_migration_skips_conflicting_targets(tmp_path: Path) -> None:
    """目标默认组合已被其他动作占用（含大小写/空格/别名）时保留旧绑定，仅实际迁移才置 notice。"""
    # 1. cycle_stack 目标被 fit 占用（带空格/小写/别名）：保留 cycle_stack，迁移 cycle_stack_back
    partial_path = tmp_path / "partial_conflict.json"
    partial_path.write_text(
        json.dumps(
            {
                "hotkeys": {
                    "fit": "  alt + ctrl + period ",
                    "cycle_stack": "Ctrl+Alt+`",
                    "cycle_stack_back": "Ctrl+Alt+Shift+`",
                }
            }
        ),
        encoding="utf-8",
    )
    partial = load_settings(partial_path)
    assert partial.hotkeys["fit"] == "alt + ctrl + period"
    assert partial.hotkeys["cycle_stack"] == "Ctrl+Alt+`"
    assert partial.hotkeys["cycle_stack_back"] == "Ctrl+Alt+,"
    assert partial.hotkey_migration_notice is True

    # 2. 两个目标都被占用时：均保留旧绑定，且不弹出迁移提示
    all_conflict_path = tmp_path / "all_conflict.json"
    all_conflict_path.write_text(
        json.dumps(
            {
                "hotkeys": {
                    "fit": "ctrl+alt+.",
                    "save": "Ctrl+Alt+Comma",
                    "cycle_stack": "Control+Alt+Backquote",
                    "cycle_stack_back": "Ctrl+Alt+Shift+`",
                }
            }
        ),
        encoding="utf-8",
    )
    all_conflict = load_settings(all_conflict_path)
    assert all_conflict.hotkeys["cycle_stack"] == "Control+Alt+Backquote"
    assert all_conflict.hotkeys["cycle_stack_back"] == "Ctrl+Alt+Shift+`"
    assert all_conflict.hotkey_migration_notice is False
