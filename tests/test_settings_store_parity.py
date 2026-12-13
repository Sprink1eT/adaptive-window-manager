"""从旧版设置与尺寸库导出样例，供 Python 与 Rust 对拍（任务 80）。

`settings_cases` 的期望导入结果按任务书的降级规则由旧版解析器现场计算：
先镜像旧 `Settings.from_dict` 的反引号迁移与默认值填充，再逐动作做
持久化/保留键/重复降级；`profiles`/`envelopes` 行来自旧 `ProfileStore`
真实写库后读出的行。不提交任何 `.db` 文件，只提交这份 JSON 样例。
"""

import json
import sqlite3
import sys
import tempfile
from pathlib import Path

import pytest

from wm._hotkey_probe import format_combo, parse_hotkey, parse_persistent_hotkey
from wm.settings import DEFAULT_HOTKEYS, Settings, load_settings
from wm.store import ProfileStore
from wm.types import (
    Anchor,
    EnvelopeSource,
    HeightRule,
    Profile,
    ProfileKey,
    ProfileSource,
    SizeEnvelope,
    SizeTier,
)

FIXTURE = (
    Path(__file__).resolve().parents[1]
    / "app/src-tauri/crates/wm-store/tests/fixtures/legacy_import.json"
)

# DEFAULT_HOTKEYS 的定义顺序与 Rust HotkeyAction::ALL 一致（逐动作降级的先后）。
ALL_ACTIONS: tuple[str, ...] = tuple(DEFAULT_HOTKEYS)

# 导出时写死的条目数；改动清单必须同步改这里（Rust 侧读同一份样例并核对计数）。
EXPECTED_COUNTS = {"settings_cases": 5, "profiles": 2, "envelopes": 1}

# format_combo 只覆盖 75% 安全键，Rust to_config_string 给全部主键标签；
# 本样例的非安全键只有反引号（保旧场景），故在此补这一类。
_EXTENDED_LABELS: dict[int, str] = {0xC0: "`"}


def _normalize(mods: int, vk: int) -> str:
    """把 (modifiers, vk) 格式化为 Rust to_config_string 式的规范字符串。"""
    text = format_combo(mods, vk)
    if text is not None:
        return text
    label = _EXTENDED_LABELS.get(vk)
    if label is None and (0x41 <= vk <= 0x5A or 0x30 <= vk <= 0x39):
        label = chr(vk)
    assert label is not None, f"样例出现未预期主键 vk={vk:#x}"
    parts: list[str] = []
    if mods & 0x02:
        parts.append("Ctrl")
    if mods & 0x01:
        parts.append("Alt")
    if mods & 0x04:
        parts.append("Shift")
    if mods & 0x08:
        parts.append("Win")
    parts.append(label)
    return "+".join(parts)


def _legacy_from_text(text: str) -> Settings:
    """镜像旧 load_settings：解析失败或顶层非对象时回退默认设置。"""
    try:
        data = json.loads(text)
    except (json.JSONDecodeError, TypeError, ValueError):
        return Settings()
    return Settings.from_dict(data)


def _legacy_dict(settings: Settings) -> dict:
    return {
        "motion_style": settings.motion_style,
        "hotkeys": dict(settings.hotkeys),
        "local_only_apps": list(settings.local_only_apps),
        "hotkey_migration_notice": settings.hotkey_migration_notice,
    }


def _default_bindings() -> dict[str, str]:
    return {action: _normalize(*parse_hotkey(DEFAULT_HOTKEYS[action])) for action in ALL_ACTIONS}


def _expected_import(data: dict | None, legacy: Settings) -> dict:
    """按任务书规则计算 Rust 导入结果（data=None 表示损坏 JSON）。"""
    if data is None:
        return {
            "status": "corrupted_fallback",
            "window_background": "mica",
            "motion_level": "full",
            "hotkey_bindings": _default_bindings(),
            "local_only_apps": list(legacy.local_only_apps),
            "warnings": [{"action": None, "code": "corrupted_json"}],
        }
    reserved = parse_hotkey("Win+L")
    taken: dict[tuple[int, int], str] = {}
    bindings: dict[str, str | None] = {}
    warnings: list[dict] = []
    for action in ALL_ACTIONS:
        raw = legacy.hotkeys[action]
        chosen: str | None = None
        code: str | None = None
        try:
            combo = parse_hotkey(raw)
        except ValueError:
            code = "invalid_hotkey"
        else:
            if parse_persistent_hotkey(raw) is None:
                code = "not_persistent_hotkey"
            elif combo == reserved:
                code = "reserved_hotkey"
            elif combo in taken:
                code = "duplicate_hotkey"
            else:
                chosen = _normalize(*combo)
                taken[combo] = action
        if code is not None:
            warnings.append({"action": action, "code": code})
            default_combo = parse_hotkey(DEFAULT_HOTKEYS[action])
            if default_combo not in taken:
                chosen = _normalize(*default_combo)
                taken[default_combo] = action
        bindings[action] = chosen
    return {
        "status": "imported",
        "window_background": "mica",
        "motion_level": "off" if data.get("motion_style") == "off" else "full",
        "hotkey_bindings": bindings,
        # 旧 validate 已把内置应用置前并去重清洗，与 Rust 合并进空库的结果相同。
        "local_only_apps": list(legacy.local_only_apps),
        "warnings": warnings,
    }


def _profile_objects() -> list[Profile]:
    return [
        Profile(
            key=ProfileKey(
                process_name="code.exe",
                class_name="Chrome_WidgetWin_1",
                title_rule=None,
                resolution=(2560, 1440),
                dpi=120,
            ),
            width=1280,
            height=860,
            anchor=Anchor.KEEP,
            source=ProfileSource.AUTO,
            score=88.5,
            updated_at=1_700_000_000.0,
        ),
        Profile(
            key=ProfileKey(
                process_name="msedge.exe",
                class_name="Chrome_WidgetWin_1",
                title_rule="bilibili-video",
                resolution=(1920, 1080),
                dpi=96,
            ),
            width=1360,
            height=900,
            anchor=Anchor.CENTER,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=1_700_000_123.0,
        ),
    ]


def _envelope_object() -> SizeEnvelope:
    return SizeEnvelope(
        app_id="code.exe",
        tiers=(
            SizeTier(width=800, min_height=600, max_height=900, label="小窗", quality=0.8),
            SizeTier(width=1200, min_height=800, max_height=1000, label="标准", quality=1.0),
        ),
        height_rule=HeightRule.ASPECT,
        source=EnvelopeSource.MEASURED,
        min_size=(400, 300),
        saturation_width=1200,
        aspect_ratio=1.6,
        dpi=120,
        updated_at=1_700_000_000.0,
    )


def _legacy_rows() -> tuple[list[dict], list[dict]]:
    """用旧 ProfileStore 写临时库，再读出两张表的原始行作为样例。"""
    with tempfile.TemporaryDirectory() as td:
        path = Path(td) / "profiles.db"
        with ProfileStore(str(path)) as store:
            for profile in _profile_objects():
                store.put(profile)
            store.save_envelope(_envelope_object())
        conn = sqlite3.connect(str(path))
        conn.row_factory = sqlite3.Row
        try:
            profiles = [
                dict(row)
                for row in conn.execute(
                    "SELECT process_name, class_name, title_rule, res_w, res_h, dpi, "
                    "source, width, height, anchor, score, updated_at FROM profiles "
                    "ORDER BY process_name, class_name, title_rule, res_w, res_h, dpi, source"
                )
            ]
            envelopes = [
                dict(row)
                for row in conn.execute(
                    "SELECT app_id, tiers_json, height_rule, source, min_width, "
                    "min_height, saturation_width, aspect_ratio, dpi, updated_at "
                    "FROM envelopes ORDER BY app_id"
                )
            ]
        finally:
            conn.close()
    return profiles, envelopes


def _settings_scenarios() -> list[tuple[str, dict]]:
    return [
        (
            "normal",
            {
                "motion_style": "grid",
                "hotkey_migration_notice": False,
                "hotkeys": {"fit": "Ctrl+Alt+G"},
                "local_only_apps": ["Code.EXE", "custom.exe"],
            },
        ),
        (
            "backquote_migration",
            {
                "motion_style": "off",
                "hotkeys": {
                    "fit": "Ctrl+Alt+F",
                    "cycle_stack": "Ctrl+Alt+`",
                    "cycle_stack_back": "Ctrl+Alt+Shift+`",
                },
            },
        ),
        (
            "backquote_conflict",
            {
                "hotkeys": {
                    "fit": "ctrl+alt+.",
                    "save": "Ctrl+Alt+Comma",
                    "cycle_stack": "Control+Alt+Backquote",
                    "cycle_stack_back": "Ctrl+Alt+Shift+`",
                },
            },
        ),
        (
            "downgrades_and_privacy_merge",
            {
                "motion_style": "drafting",
                "hotkey_migration_notice": False,
                "hotkeys": {
                    "fit": "Shift+F",
                    "reprobe": "Win+L",
                    "save": "ctrl+alt+f",
                    "undo": "Ctrl+UnknownKey",
                    "cycle_stack": "Ctrl+Alt+.",
                },
                "local_only_apps": ["  Code.EXE ", "wechat.exe", "", 123, "custom.exe"],
            },
        ),
    ]


def collect_original_cases() -> dict:
    """调用旧实现采集完整对拍样例（四正常场景 + 一损坏场景 + 两表样例行）。"""
    cases: list[dict] = []
    for name, data in _settings_scenarios():
        text = json.dumps(data, ensure_ascii=False, indent=2)
        legacy = _legacy_from_text(text)
        cases.append(
            {
                "name": name,
                "settings_json_text": text,
                "legacy": _legacy_dict(legacy),
                "expected_import": _expected_import(data, legacy),
            }
        )
    corrupt_text = "{ not json"
    corrupt_legacy = _legacy_from_text(corrupt_text)
    cases.append(
        {
            "name": "corrupted_json",
            "settings_json_text": corrupt_text,
            "legacy": _legacy_dict(corrupt_legacy),
            "expected_import": _expected_import(None, corrupt_legacy),
        }
    )
    profiles, envelopes = _legacy_rows()
    return {"settings_cases": cases, "profiles": profiles, "envelopes": envelopes}


def export() -> None:
    FIXTURE.parent.mkdir(parents=True, exist_ok=True)
    FIXTURE.write_text(
        json.dumps(collect_original_cases(), indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )


def assert_original_cases(cases: dict) -> None:
    for section, expected in EXPECTED_COUNTS.items():
        assert len(cases[section]) == expected, section
    assert cases == collect_original_cases()


def _profile_from_row(row: dict) -> Profile:
    return Profile(
        key=ProfileKey(
            process_name=str(row["process_name"]),
            class_name=str(row["class_name"]),
            title_rule=None if row["title_rule"] == "" else str(row["title_rule"]),
            resolution=(int(row["res_w"]), int(row["res_h"])),
            dpi=int(row["dpi"]),
        ),
        width=int(row["width"]),
        height=int(row["height"]),
        anchor=Anchor(str(row["anchor"])),
        source=ProfileSource(str(row["source"])),
        score=None if row["score"] is None else float(row["score"]),
        updated_at=float(row["updated_at"]),
    )


def _envelope_from_row(row: dict) -> SizeEnvelope:
    tiers = tuple(
        SizeTier(
            width=int(item["width"]),
            min_height=int(item["min_height"]),
            max_height=int(item["max_height"]),
            label=str(item.get("label", "")),
            quality=float(item.get("quality", 1.0)),
        )
        for item in json.loads(str(row["tiers_json"]))
    )
    return SizeEnvelope(
        app_id=str(row["app_id"]),
        tiers=tiers,
        height_rule=HeightRule(str(row["height_rule"])),
        source=EnvelopeSource(str(row["source"])),
        min_size=(int(row["min_width"]), int(row["min_height"])),
        saturation_width=(
            None if row["saturation_width"] is None else int(row["saturation_width"])
        ),
        aspect_ratio=None if row["aspect_ratio"] is None else float(row["aspect_ratio"]),
        dpi=int(row["dpi"]),
        updated_at=float(row["updated_at"]),
    )


def test_old_against_fixture(tmp_path: Path) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    assert_original_cases(cases)
    for case in cases["settings_cases"]:
        path = tmp_path / f"{case['name']}.json"
        path.write_text(case["settings_json_text"], encoding="utf-8")
        loaded = load_settings(path)
        assert loaded.motion_style == case["legacy"]["motion_style"]
        assert loaded.hotkeys == case["legacy"]["hotkeys"]
        assert loaded.local_only_apps == case["legacy"]["local_only_apps"]
        assert loaded.hotkey_migration_notice == case["legacy"]["hotkey_migration_notice"]
    # 样例行经旧 ProfileStore 往返后应与对象等价，且库内原始行与样例完全一致。
    db_path = tmp_path / "verify.db"
    expected_profiles = [_profile_from_row(row) for row in cases["profiles"]]
    with ProfileStore(str(db_path)) as store:
        for profile in expected_profiles:
            store.put(profile)
        store.save_envelope(_envelope_from_row(cases["envelopes"][0]))
        assert store.list_all() == expected_profiles
        assert store.list_envelopes() == [_envelope_from_row(cases["envelopes"][0])]
    conn = sqlite3.connect(str(db_path))
    conn.row_factory = sqlite3.Row
    try:
        raw_profiles = [
            dict(row)
            for row in conn.execute(
                "SELECT process_name, class_name, title_rule, res_w, res_h, dpi, "
                "source, width, height, anchor, score, updated_at FROM profiles "
                "ORDER BY process_name, class_name, title_rule, res_w, res_h, dpi, source"
            )
        ]
        raw_envelopes = [
            dict(row)
            for row in conn.execute(
                "SELECT app_id, tiers_json, height_rule, source, min_width, "
                "min_height, saturation_width, aspect_ratio, dpi, updated_at "
                "FROM envelopes ORDER BY app_id"
            )
        ]
    finally:
        conn.close()
    assert raw_profiles == cases["profiles"]
    assert raw_envelopes == cases["envelopes"]


def test_truncated_fixture_is_rejected(tmp_path: Path) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    cases["settings_cases"] = cases["settings_cases"][:1]
    fixture = tmp_path / "truncated.json"
    fixture.write_text(json.dumps(cases), encoding="utf-8")
    with pytest.raises(AssertionError):
        assert_original_cases(json.loads(fixture.read_text(encoding="utf-8")))


def test_deleted_entry_fixture_is_rejected(tmp_path: Path) -> None:
    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))
    del cases["profiles"][-1]
    fixture = tmp_path / "deleted.json"
    fixture.write_text(json.dumps(cases), encoding="utf-8")
    with pytest.raises(AssertionError):
        assert_original_cases(json.loads(fixture.read_text(encoding="utf-8")))


if __name__ == "__main__" and sys.argv[1:] == ["--export"]:
    export()
