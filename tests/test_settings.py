"""设置文件读写与纠错。"""

from __future__ import annotations

import json
from pathlib import Path

from wm.settings import DEFAULT_HOTKEYS, Settings, load_settings, save_settings


def test_missing_file_gives_defaults(tmp_path: Path) -> None:
    assert load_settings(tmp_path / "nope.json") == Settings()


def test_roundtrip(tmp_path: Path) -> None:
    path = tmp_path / "sub" / "s.json"
    st = Settings(height_style="ratio", custom_ratio=1.25, toast_timeout_s=12)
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
    assert st.hotkeys["fit"] == DEFAULT_HOTKEYS["fit"]
    assert st.hotkeys["undo"] == "Ctrl+Alt+U"
    assert "unknown" not in st.hotkeys


def test_default_hotkeys_match_hotkey_module() -> None:
    from wm.hotkey import DEFAULT_HOTKEYS as HK

    assert dict(HK) == DEFAULT_HOTKEYS
