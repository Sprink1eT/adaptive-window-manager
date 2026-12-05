"""wm.store 模块的单元测试。"""

from __future__ import annotations

import json
import sqlite3
import time
from pathlib import Path
from typing import Any

import pytest

from wm.store import ProfileStore, default_db_path, make_key
from wm.types import (
    Anchor,
    MonitorInfo,
    Profile,
    ProfileKey,
    ProfileSource,
    Rect,
    WindowInfo,
)


def _make_key(
    *,
    process_name: str = "code.exe",
    class_name: str = "Chrome_WidgetWin_1",
    title_rule: str | None = None,
    resolution: tuple[int, int] = (2560, 1440),
    dpi: int = 120,
) -> ProfileKey:
    """构造测试用 ProfileKey。"""
    return ProfileKey(
        process_name=process_name,
        class_name=class_name,
        title_rule=title_rule,
        resolution=resolution,
        dpi=dpi,
    )


def _make_profile(
    key: ProfileKey | None = None,
    *,
    width: int = 1280,
    height: int = 860,
    anchor: Anchor = Anchor.KEEP,
    source: ProfileSource = ProfileSource.AUTO,
    score: float | None = 90.0,
    updated_at: float = 1_700_000_000.0,
) -> Profile:
    """构造测试用 Profile。"""
    return Profile(
        key=key or _make_key(),
        width=width,
        height=height,
        anchor=anchor,
        source=source,
        score=score,
        updated_at=updated_at,
    )


def _make_window(
    *,
    process_name: str = "Code.EXE",
    class_name: str = "Chrome_WidgetWin_1",
    title: str = "adaptive-window-manager - Visual Studio Code",
    resolution: tuple[int, int] = (2560, 1440),
    dpi: int = 120,
) -> WindowInfo:
    """构造测试用 WindowInfo。"""
    monitor = MonitorInfo(
        handle=1,
        work_area=Rect(x=0, y=0, width=resolution[0], height=resolution[1] - 48),
        dpi=dpi,
        resolution=resolution,
    )
    return WindowInfo(
        hwnd=10001,
        process_name=process_name,
        class_name=class_name,
        title=title,
        rect=Rect(x=100, y=80, width=1400, height=900),
        monitor=monitor,
        min_size=(400, 300),
    )


def test_put_get_delete_roundtrip() -> None:
    """验证 put / get / delete 往返、更新去重及 NULL title_rule 规避。"""
    with ProfileStore(":memory:") as store:
        key_none = _make_key(title_rule=None)
        key_rule = _make_key(process_name="msedge.exe", title_rule="bilibili.com")

        assert store.get(key_none) is None
        assert store.list_all() == []

        p1 = _make_profile(key_none, width=1200, height=800, score=88.5)
        store.put(p1)
        got = store.get(key_none)
        assert got == p1
        assert got is not None
        assert got.key.title_rule is None

        # 同一 (key, source) 且 title_rule=None 重复写入应原地更新，不产生重复行
        p1_updated = _make_profile(
            key_none,
            width=1280,
            height=840,
            anchor=Anchor.CENTER,
            score=95.0,
            updated_at=1_700_000_123.0,
        )
        store.put(p1_updated)
        all_rows = store.list_all()
        assert len(all_rows) == 1
        assert store.get(key_none) == p1_updated

        # 带 title_rule 的记录独立存放
        p2 = _make_profile(
            key_rule, width=1360, height=900, source=ProfileSource.MANUAL, score=None
        )
        store.put(p2)
        assert store.get(key_rule) == p2
        assert len(store.list_all()) == 2

        # 按来源删除不存在的记录不影响已有记录；指定来源删除或全删正确生效
        store.delete(key_none, source=ProfileSource.MANUAL)
        assert store.get(key_none) == p1_updated
        store.delete(key_none, source=ProfileSource.AUTO)
        assert store.get(key_none) is None

        # source=None 删除该键下所有来源
        store.put(_make_profile(key_rule, width=1100, height=700, source=ProfileSource.AUTO))
        assert len(store.list_all()) == 2
        store.delete(key_rule)
        assert store.get(key_rule) is None
        assert store.list_all() == []

        # 删除不存在的键不报错
        store.delete(_make_key(process_name="missing.exe"))


def test_manual_overrides_auto_priority() -> None:
    """验证 MANUAL 优先于 AUTO 且不同来源互不覆盖。"""
    with ProfileStore(":memory:") as store:
        key = _make_key(process_name="WindowsTerminal.exe".lower())
        auto_prof = _make_profile(
            key,
            width=1100,
            height=760,
            source=ProfileSource.AUTO,
            score=82.0,
            updated_at=100.0,
        )
        manual_prof = _make_profile(
            key,
            width=1320,
            height=880,
            anchor=Anchor.LEFT,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=200.0,
        )

        # 先写 AUTO，再写 MANUAL -> get 必须返回 MANUAL，且两条都在库里
        store.put(auto_prof)
        assert store.get(key) == auto_prof

        store.put(manual_prof)
        assert store.get(key) == manual_prof
        assert len(store.list_all()) == 2

        # 再更新 AUTO，绝不能覆盖已有的 MANUAL 优先级
        auto_newer = _make_profile(
            key,
            width=1180,
            height=790,
            source=ProfileSource.AUTO,
            score=96.0,
            updated_at=300.0,
        )
        store.put(auto_newer)
        assert store.get(key) == manual_prof

        # 仅删除 MANUAL 后，应回退返回最新的 AUTO
        store.delete(key, source=ProfileSource.MANUAL)
        assert store.get(key) == auto_newer

        # 删除 AUTO 后，返回 None
        store.delete(key, source=ProfileSource.AUTO)
        assert store.get(key) is None


def test_resolution_and_dpi_isolation() -> None:
    """验证不同分辨率与 DPI 的缓存键互不干扰。"""
    with ProfileStore(":memory:") as store:
        key_2k_125 = _make_key(resolution=(2560, 1440), dpi=120)
        key_2k_100 = _make_key(resolution=(2560, 1440), dpi=96)
        key_4k_150 = _make_key(resolution=(3840, 2160), dpi=144)

        p_2k_125 = _make_profile(key_2k_125, width=1280, height=860)
        p_2k_100 = _make_profile(key_2k_100, width=1024, height=700)
        p_4k_150 = _make_profile(key_4k_150, width=1920, height=1200)

        store.put(p_2k_125)
        store.put(p_2k_100)
        store.put(p_4k_150)

        assert store.get(key_2k_125) == p_2k_125
        assert store.get(key_2k_100) == p_2k_100
        assert store.get(key_4k_150) == p_4k_150
        assert store.get(_make_key(resolution=(1920, 1080), dpi=96)) is None


def test_export_and_import_json_roundtrip(tmp_path: Path) -> None:
    """验证导出 JSON 再导入新数据库后数据完全一致，且支持合并写入。"""
    src_db = tmp_path / "src" / "profiles.db"
    dst_db = tmp_path / "dst" / "profiles.db"
    export_file = tmp_path / "backup" / "profiles.json"

    k1 = _make_key(process_name="msedge.exe", title_rule="哔哩哔哩")
    k2 = _make_key(process_name="wechat.exe", class_name="WeChatMainWndForPC", title_rule=None)

    profiles = [
        _make_profile(
            k1,
            width=1360,
            height=900,
            anchor=Anchor.CENTER,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=1_700_000_001.5,
        ),
        _make_profile(
            k1,
            width=1280,
            height=840,
            anchor=Anchor.KEEP,
            source=ProfileSource.AUTO,
            score=91.25,
            updated_at=1_700_000_000.0,
        ),
        _make_profile(
            k2,
            width=960,
            height=720,
            anchor=Anchor.LEFT,
            source=ProfileSource.AUTO,
            score=88.0,
            updated_at=1_700_000_002.0,
        ),
    ]

    with ProfileStore(str(src_db)) as store1:
        for prof in profiles:
            store1.put(prof)
        store1.export_json(str(export_file))

    raw = json.loads(export_file.read_text(encoding="utf-8"))
    assert raw["schema_version"] == 1
    assert len(raw["profiles"]) == 3

    existing_key = _make_key(process_name="notepad.exe", class_name="Notepad")
    existing_prof = _make_profile(existing_key, width=800, height=600)

    with ProfileStore(str(dst_db)) as store2:
        store2.put(existing_prof)
        imported = store2.import_json(str(export_file))
        assert imported == 3

        assert store2.get(k1) == profiles[0]
        assert store2.get(k2) == profiles[2]
        assert store2.get(existing_key) == existing_prof
        assert len(store2.list_all()) == 4


def test_get_performance_under_1000_rows(tmp_path: Path) -> None:
    """验证 1,000 条记录下 get() 平均耗时远低于 2 ms，且命中主键索引。"""
    db_path = tmp_path / "perf.db"
    seed_file = tmp_path / "seed_1000.json"
    seed_profiles: list[dict[str, Any]] = []
    target_key: ProfileKey | None = None

    for idx in range(500):
        key = _make_key(
            process_name=f"app_{idx}.exe",
            class_name="MainWindow",
            title_rule=None if idx % 2 == 0 else f"tab_{idx}",
            resolution=(2560, 1440),
            dpi=120,
        )
        for source, width, height, score in (
            ("auto", 1000 + (idx % 300), 700 + (idx % 200), 88.0),
            ("manual", 1100 + (idx % 300), 750 + (idx % 200), None),
        ):
            seed_profiles.append(
                {
                    "key": {
                        "process_name": key.process_name,
                        "class_name": key.class_name,
                        "title_rule": key.title_rule,
                        "resolution": list(key.resolution),
                        "dpi": key.dpi,
                    },
                    "width": width,
                    "height": height,
                    "anchor": "keep",
                    "source": source,
                    "score": score,
                    "updated_at": 1_700_000_000.0 + idx,
                }
            )
        if idx == 420:
            target_key = key

    seed_file.write_text(
        json.dumps({"schema_version": 1, "profiles": seed_profiles}),
        encoding="utf-8",
    )

    with ProfileStore(str(db_path)) as store:
        assert store.import_json(str(seed_file)) == 1000
        assert len(store.list_all()) == 1000
        assert target_key is not None

        # 检查查询计划是否走复合主键索引，避免全表扫描
        plan_rows = store._conn.execute(
            """
            EXPLAIN QUERY PLAN
            SELECT process_name, class_name, title_rule, res_w, res_h, dpi,
                   source, width, height, anchor, score, updated_at
            FROM profiles
            WHERE process_name = ?
              AND class_name = ?
              AND title_rule = ?
              AND res_w = ?
              AND res_h = ?
              AND dpi = ?
            ORDER BY CASE source
                WHEN 'manual' THEN 0
                WHEN 'auto' THEN 1
                ELSE 2
            END
            LIMIT 1
            """,
            (target_key.process_name, target_key.class_name, "", 2560, 1440, 120),
        ).fetchall()
        plan_detail = " ".join(str(row["detail"]) for row in plan_rows)
        assert "SCAN" not in plan_detail
        assert "SEARCH profiles USING PRIMARY KEY" in plan_detail

        # 预热一次后连续测量 200 次 get()
        assert store.get(target_key) is not None
        iterations = 200
        start = time.perf_counter()
        for _ in range(iterations):
            res = store.get(target_key)
            assert res is not None
            assert res.source is ProfileSource.MANUAL
        elapsed_ms = (time.perf_counter() - start) * 1000.0
        avg_ms = elapsed_ms / iterations
        assert avg_ms < 2.0, f"1,000 条记录下单次 get() 平均耗时 {avg_ms:.3f} ms >= 2 ms"


def test_default_db_path_and_schema_version(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """验证默认路径、自动创建父目录、schema_version 表与版本保护。"""
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    expected = tmp_path / "AdaptiveWM" / "profiles.db"
    assert Path(default_db_path()) == expected

    with ProfileStore("") as store:
        assert expected.exists()
        row = store._conn.execute("SELECT version FROM schema_version").fetchone()
        assert row is not None
        assert int(row["version"]) == 1

    # LOCALAPPDATA 缺失时应能安全回退到用户主目录
    monkeypatch.delenv("LOCALAPPDATA", raising=False)
    fallback = Path(default_db_path())
    assert fallback.name == "profiles.db"
    assert fallback.parent.name == "AdaptiveWM"

    # 模拟存在更高版本 schema 的数据库，打开时应报错
    future_db = tmp_path / "future.db"
    conn = sqlite3.connect(str(future_db))
    conn.execute("CREATE TABLE schema_version (version INTEGER PRIMARY KEY)")
    conn.execute("INSERT INTO schema_version (version) VALUES (99)")
    conn.commit()
    conn.close()

    with pytest.raises(ValueError, match="schema"):
        ProfileStore(str(future_db))


def test_import_json_validation_and_atomicity(tmp_path: Path) -> None:
    """验证导入无效 JSON 时抛出清晰错误，且单条错误不会部分写入。"""
    valid_item: dict[str, Any] = {
        "key": {
            "process_name": "notepad.exe",
            "class_name": "Notepad",
            "title_rule": None,
            "resolution": [2560, 1440],
            "dpi": 96,
        },
        "width": 900,
        "height": 700,
        "anchor": "keep",
        "source": "auto",
        "score": 85.0,
        "updated_at": 1_700_000_000.0,
    }

    bad_payloads: list[tuple[Any, str]] = [
        (["not-an-object"], "根节点"),
        ({"schema_version": True, "profiles": []}, "schema_version"),
        ({"schema_version": 2, "profiles": []}, "schema_version"),
        ({"schema_version": 1, "profiles": {}}, "profiles"),
        ({"schema_version": 1, "profiles": ["bad-item"]}, "profiles\\[0\\]"),
        ({"schema_version": 1, "profiles": [{"key": "bad"}]}, "key"),
        (
            {
                "schema_version": 1,
                "profiles": [{**valid_item, "key": {**valid_item["key"], "process_name": ""}}],
            },
            "process_name",
        ),
        (
            {
                "schema_version": 1,
                "profiles": [{**valid_item, "key": {**valid_item["key"], "class_name": 123}}],
            },
            "class_name",
        ),
        (
            {
                "schema_version": 1,
                "profiles": [{**valid_item, "key": {**valid_item["key"], "title_rule": 123}}],
            },
            "title_rule",
        ),
        (
            {
                "schema_version": 1,
                "profiles": [{**valid_item, "key": {**valid_item["key"], "resolution": [1920]}}],
            },
            "resolution",
        ),
        (
            {
                "schema_version": 1,
                "profiles": [{**valid_item, "key": {**valid_item["key"], "dpi": 0}}],
            },
            "dpi",
        ),
        ({"schema_version": 1, "profiles": [{**valid_item, "width": -10}]}, "width"),
        ({"schema_version": 1, "profiles": [{**valid_item, "anchor": "bottom"}]}, "anchor"),
        ({"schema_version": 1, "profiles": [{**valid_item, "source": "cloud"}]}, "source"),
        ({"schema_version": 1, "profiles": [{**valid_item, "score": float("nan")}]}, "score"),
        ({"schema_version": 1, "profiles": [{**valid_item, "updated_at": True}]}, "updated_at"),
    ]

    with ProfileStore(":memory:") as store:
        for idx, (payload, pattern) in enumerate(bad_payloads):
            bad_file = tmp_path / f"bad_{idx}.json"
            bad_file.write_text(json.dumps(payload), encoding="utf-8")
            with pytest.raises(ValueError, match=pattern):
                store.import_json(str(bad_file))

        # 原子性：第一条有效、第二条无效时整批回滚，库中仍为空
        partial_file = tmp_path / "partial.json"
        partial_file.write_text(
            json.dumps(
                {
                    "schema_version": 1,
                    "profiles": [valid_item, {**valid_item, "width": 0}],
                }
            ),
            encoding="utf-8",
        )
        with pytest.raises(ValueError, match="width"):
            store.import_json(str(partial_file))
        assert store.list_all() == []

        # 空列表导入合法并返回 0
        empty_file = tmp_path / "empty.json"
        empty_file.write_text(json.dumps({"schema_version": 1, "profiles": []}), encoding="utf-8")
        assert store.import_json(str(empty_file)) == 0


def test_make_key_normalization_and_browser_hook() -> None:
    """验证 make_key 小写规范化、环境绑定与浏览器域名预留钩子。"""
    win_ide = _make_window(process_name="  Code.EXE ", resolution=(2560, 1440), dpi=120)
    key_ide = make_key(win_ide)
    assert key_ide == ProfileKey(
        process_name="code.exe",
        class_name="Chrome_WidgetWin_1",
        title_rule=None,
        resolution=(2560, 1440),
        dpi=120,
    )

    for browser in ("MSEdge.exe", "CHROME.EXE"):
        win_browser = _make_window(
            process_name=browser,
            title="某个没有收录的网站 - Microsoft Edge",
        )
        key_browser = make_key(win_browser)
        assert key_browser.process_name == browser.lower()
        assert key_browser.title_rule is None


def test_make_key_browser_site_title_rule() -> None:
    """浏览器窗口按站点区分缓存键；未收录站点与非浏览器不细分。"""
    edge_bilibili = _make_window(
        process_name="msedge.exe",
        title="【4K】某视频标题_哔哩哔哩_bilibili 和另外 3 个页面 - 个人 - Microsoft\u200b Edge",
    )
    assert make_key(edge_bilibili).title_rule == "bilibili-video"

    edge_unknown = _make_window(
        process_name="msedge.exe",
        title="Example Domain - Microsoft Edge",
    )
    assert make_key(edge_unknown).title_rule is None

    # 非浏览器进程即使标题看起来像 B 站视频也不细分
    notepad = _make_window(process_name="notepad.exe", title="笔记_哔哩哔哩_bilibili - 记事本")
    assert make_key(notepad).title_rule is None
