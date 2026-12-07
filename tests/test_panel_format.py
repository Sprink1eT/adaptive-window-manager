"""panel_format 纯函数测试（不需要 QApplication）。"""

from __future__ import annotations

import time

from PySide6.QtGui import QKeySequence

from wm.hotkey import parse_hotkey
from wm.ui import panel_format as pf


def test_format_duration() -> None:
    assert pf.format_duration(-5) == "0 秒"
    assert pf.format_duration(45) == "45 秒"
    assert pf.format_duration(185) == "3 分 5 秒"
    assert pf.format_duration(2 * 3600 + 3 * 60 + 9) == "2 小时 3 分"
    assert pf.format_duration(86400 + 4 * 3600 + 5) == "1 天 4 小时"


def test_format_elapsed() -> None:
    assert pf.format_elapsed(2.34) == "2.3 秒"
    assert pf.format_elapsed(75) == "1 分 15 秒"
    assert pf.format_elapsed(-1) == pf.EMPTY_TEXT


def test_format_timestamp_today_and_other_days() -> None:
    now = time.mktime((2026, 7, 21, 15, 0, 0, 0, 0, -1))
    same_day = time.mktime((2026, 7, 21, 14, 3, 21, 0, 0, -1))
    earlier = time.mktime((2026, 7, 1, 9, 5, 0, 0, 0, -1))
    last_year = time.mktime((2025, 12, 31, 23, 59, 0, 0, 0, -1))
    assert pf.format_timestamp(same_day, now) == "14:03:21"
    assert pf.format_timestamp(earlier, now) == "07-01 09:05"
    assert pf.format_timestamp(last_year, now) == "2025-12-31 23:59"
    assert pf.format_timestamp(0, now) == pf.EMPTY_TEXT


def test_size_formatting() -> None:
    assert pf.format_size((1280, 860)) == "1280×860"
    assert pf.format_size(None) == pf.EMPTY_TEXT
    assert pf.format_size_change((1600, 1000), (1280, 860)) == "1600×1000 → 1280×860"
    assert pf.format_size_change((1600, 1000), None) == "1600×1000"
    assert pf.format_size_change(None, None) == pf.EMPTY_TEXT
    assert pf.format_resolution_dpi((2560, 1440), 144) == "2560×1440 @144 DPI"


def test_status_and_source_and_steps() -> None:
    assert pf.format_status("ok") == "已适配"
    assert pf.format_status("no_feasible") == "没有更小尺寸"
    assert pf.format_status("weird") == "weird"
    assert pf.format_source("manual") == "手动"
    assert pf.format_source("auto") == "自动"
    assert pf.format_steps(0) == pf.EMPTY_TEXT
    assert pf.format_steps(7) == "7"


def test_combo_roundtrip_is_parseable() -> None:
    for combo in ("Ctrl+Alt+F", "Ctrl+Alt+Shift+F", "Ctrl+Alt+Z", "Ctrl+Alt+.", "Ctrl+Alt+,"):
        seq = pf.combo_to_sequence(combo)
        assert pf.sequence_to_combo(seq) == combo
        parse_hotkey(pf.sequence_to_combo(seq))


def test_sequence_takes_only_first_chord() -> None:
    seq = QKeySequence("Ctrl+K, Ctrl+C")
    assert pf.sequence_to_combo(seq) == "Ctrl+K"


def test_empty_and_normalize() -> None:
    assert pf.sequence_to_combo(QKeySequence()) == ""
    assert pf.combo_to_sequence("  ").isEmpty()
    assert pf.normalize_combo("ctrl+alt+f") == "Ctrl+Alt+F"
