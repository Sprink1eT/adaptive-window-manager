"""窗口尺寸配置（Profile）的本地持久化缓存实现。

底层使用标准库 sqlite3 存储，支持按应用与显示环境读写、手动偏好覆盖自动探测。
"""

from __future__ import annotations

import json
import os
import sqlite3
from pathlib import Path
from types import TracebackType
from typing import Any

from wm.sites import site_title_rule
from wm.types import (
    Anchor,
    EnvelopeSource,
    HeightRule,
    Profile,
    ProfileKey,
    ProfileSource,
    SizeEnvelope,
    SizeTier,
    WindowInfo,
)

_APP_DIR_NAME = "AdaptiveWM"
_DEFAULT_DB_FILENAME = "profiles.db"
_CURRENT_SCHEMA_VERSION = 1

# 尺寸配置表的 upsert SQL，同键同来源存在时原地更新
_UPSERT_SQL = """
INSERT INTO profiles (
    process_name, class_name, title_rule, res_w, res_h, dpi,
    source, width, height, anchor, score, updated_at
) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT (process_name, class_name, title_rule, res_w, res_h, dpi, source)
DO UPDATE SET
    width = excluded.width,
    height = excluded.height,
    anchor = excluded.anchor,
    score = excluded.score,
    updated_at = excluded.updated_at
"""


# 尺寸包络缓存的 upsert SQL，按 app_id 主键覆盖更新
_UPSERT_ENVELOPE_SQL = """
INSERT INTO envelopes (
    app_id, tiers_json, height_rule, source,
    min_width, min_height, saturation_width, aspect_ratio, dpi, updated_at
) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT (app_id)
DO UPDATE SET
    tiers_json = excluded.tiers_json,
    height_rule = excluded.height_rule,
    source = excluded.source,
    min_width = excluded.min_width,
    min_height = excluded.min_height,
    saturation_width = excluded.saturation_width,
    aspect_ratio = excluded.aspect_ratio,
    dpi = excluded.dpi,
    updated_at = excluded.updated_at
"""


def default_db_path() -> str:
    """返回默认 SQLite 缓存文件的完整路径。

    优先使用环境变量 ``LOCALAPPDATA``（即 ``%LOCALAPPDATA%\\AdaptiveWM\\profiles.db``），
    若环境变量未设置则回退到当前用户主目录下的 ``AppData/Local/AdaptiveWM/profiles.db``。

    Returns:
        默认数据库文件路径字符串。
    """
    local_app_data = os.environ.get("LOCALAPPDATA")
    base_dir = Path(local_app_data) if local_app_data else Path.home() / "AppData" / "Local"
    return str(base_dir / _APP_DIR_NAME / _DEFAULT_DB_FILENAME)


def _encode_title_rule(title_rule: str | None) -> str:
    """将可选标题规则编码为非空字符串。

    SQLite 中 NULL 在复合主键/唯一约束里会被视为互不相等，导致 ON CONFLICT 去重失效
    且索引无法精确命中，因此将 None 规范化为空串 "" 存储。
    """
    return "" if title_rule is None else title_rule


def _decode_title_rule(raw: str) -> str | None:
    """将数据库中存储的空串标题规则还原为 None。"""
    return None if raw == "" else raw


def _profile_to_params(profile: Profile) -> tuple[Any, ...]:
    """将 Profile 序列化为 _UPSERT_SQL 所需的参数元组。"""
    key = profile.key
    return (
        key.process_name,
        key.class_name,
        _encode_title_rule(key.title_rule),
        key.resolution[0],
        key.resolution[1],
        key.dpi,
        profile.source.value,
        profile.width,
        profile.height,
        profile.anchor.value,
        profile.score,
        profile.updated_at,
    )


def _row_to_profile(row: sqlite3.Row) -> Profile:
    """将 SQLite 查询行反序列化为 Profile 对象。"""
    key = ProfileKey(
        process_name=str(row["process_name"]),
        class_name=str(row["class_name"]),
        title_rule=_decode_title_rule(str(row["title_rule"])),
        resolution=(int(row["res_w"]), int(row["res_h"])),
        dpi=int(row["dpi"]),
    )
    raw_score = row["score"]
    return Profile(
        key=key,
        width=int(row["width"]),
        height=int(row["height"]),
        anchor=Anchor(str(row["anchor"])),
        source=ProfileSource(str(row["source"])),
        score=float(raw_score) if raw_score is not None else None,
        updated_at=float(row["updated_at"]),
    )


def _envelope_to_params(envelope: SizeEnvelope) -> tuple[Any, ...]:
    """将 SizeEnvelope 序列化为 _UPSERT_ENVELOPE_SQL 所需的参数元组。"""
    tiers_payload = [
        {
            "width": tier.width,
            "min_height": tier.min_height,
            "max_height": tier.max_height,
            "label": tier.label,
            "quality": tier.quality,
        }
        for tier in envelope.tiers
    ]
    tiers_json = json.dumps(tiers_payload, ensure_ascii=False, separators=(",", ":"))
    return (
        envelope.app_id,
        tiers_json,
        envelope.height_rule.value,
        envelope.source.value,
        envelope.min_size[0],
        envelope.min_size[1],
        envelope.saturation_width,
        envelope.aspect_ratio,
        envelope.dpi,
        envelope.updated_at,
    )


def _row_to_envelope(row: sqlite3.Row) -> SizeEnvelope:
    """将 envelopes 表查询行反序列化为 SizeEnvelope 对象。"""
    raw_tiers = json.loads(str(row["tiers_json"]))
    tiers = tuple(
        SizeTier(
            width=int(item["width"]),
            min_height=int(item["min_height"]),
            max_height=int(item["max_height"]),
            label=str(item.get("label", "")),
            quality=float(item.get("quality", 1.0)),
        )
        for item in raw_tiers
    )
    raw_sat = row["saturation_width"]
    raw_ar = row["aspect_ratio"]
    return SizeEnvelope(
        app_id=str(row["app_id"]),
        tiers=tiers,
        height_rule=HeightRule(str(row["height_rule"])),
        source=EnvelopeSource(str(row["source"])),
        min_size=(int(row["min_width"]), int(row["min_height"])),
        saturation_width=int(raw_sat) if raw_sat is not None else None,
        aspect_ratio=float(raw_ar) if raw_ar is not None else None,
        dpi=int(row["dpi"]),
        updated_at=float(row["updated_at"]),
    )


class ProfileStore:
    """基于本地 SQLite 的窗口尺寸配置存储库。"""

    def __init__(self, db_path: str = "") -> None:
        """初始化配置存储库并准备数据库表结构。

        Args:
            db_path: SQLite 数据库文件路径；传入空字符串时使用默认路径
                ``%LOCALAPPDATA%\\AdaptiveWM\\profiles.db``；传入 ``":memory:"`` 可用于单元测试。

        Returns:
            None。
        """
        resolved_path = db_path if db_path else default_db_path()
        is_uri = resolved_path.startswith("file:")
        is_memory = resolved_path == ":memory:" or is_uri
        if not is_memory:
            Path(resolved_path).parent.mkdir(parents=True, exist_ok=True)

        self._db_path = resolved_path
        self._conn = sqlite3.connect(resolved_path, uri=is_uri)
        self._conn.row_factory = sqlite3.Row
        try:
            self._init_schema()
        except Exception:
            self._conn.close()
            raise

    def _init_schema(self) -> None:
        """创建并校验 schema_version 与 profiles 表。"""
        with self._conn:
            self._conn.execute(
                """
                CREATE TABLE IF NOT EXISTS schema_version (
                    version INTEGER PRIMARY KEY
                )
                """
            )
            row = self._conn.execute("SELECT version FROM schema_version LIMIT 1").fetchone()
            if row is None:
                self._conn.execute(
                    "INSERT INTO schema_version (version) VALUES (?)",
                    (_CURRENT_SCHEMA_VERSION,),
                )
            else:
                version = int(row["version"])
                if version > _CURRENT_SCHEMA_VERSION:
                    raise ValueError(
                        f"不支持的数据库 schema 版本: {version}"
                        f"（当前仅支持 <= {_CURRENT_SCHEMA_VERSION}）"
                    )

            self._conn.execute(
                """
                CREATE TABLE IF NOT EXISTS profiles (
                    process_name TEXT NOT NULL,
                    class_name TEXT NOT NULL,
                    title_rule TEXT NOT NULL DEFAULT '',
                    res_w INTEGER NOT NULL,
                    res_h INTEGER NOT NULL,
                    dpi INTEGER NOT NULL,
                    source TEXT NOT NULL,
                    width INTEGER NOT NULL,
                    height INTEGER NOT NULL,
                    anchor TEXT NOT NULL,
                    score REAL,
                    updated_at REAL NOT NULL,
                    PRIMARY KEY (
                        process_name,
                        class_name,
                        title_rule,
                        res_w,
                        res_h,
                        dpi,
                        source
                    )
                ) WITHOUT ROWID
                """
            )

            self._conn.execute(
                """
                CREATE TABLE IF NOT EXISTS envelopes (
                    app_id TEXT PRIMARY KEY,
                    tiers_json TEXT NOT NULL,
                    height_rule TEXT NOT NULL,
                    source TEXT NOT NULL,
                    min_width INTEGER NOT NULL,
                    min_height INTEGER NOT NULL,
                    saturation_width INTEGER,
                    aspect_ratio REAL,
                    dpi INTEGER NOT NULL,
                    updated_at REAL NOT NULL
                )
                """
            )

    def close(self) -> None:
        """关闭数据库连接，释放文件句柄。"""
        self._conn.close()

    def __enter__(self) -> ProfileStore:
        """进入上下文管理器并返回当前存储库实例。"""
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_val: BaseException | None,
        exc_tb: TracebackType | None,
    ) -> None:
        """退出上下文管理器时自动关闭数据库连接，避免 Windows 临时文件被占用。"""
        self.close()

    def get(self, key: ProfileKey) -> Profile | None:
        """按缓存键查询最匹配的窗口尺寸配置。

        当同一键同时存在手动保存（``MANUAL``）和自动探测（``AUTO``）记录时，
        必须优先返回手动偏好。查询严格命中复合主键前 6 列前缀索引。

        Args:
            key: 包含进程名、类名、标题规则、分辨率（物理像素）与 DPI 的缓存键。

        Returns:
            命中的 ``Profile``；若无匹配记录则返回 ``None``。
        """
        row = self._conn.execute(
            """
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
            (
                key.process_name,
                key.class_name,
                _encode_title_rule(key.title_rule),
                key.resolution[0],
                key.resolution[1],
                key.dpi,
            ),
        ).fetchone()
        return _row_to_profile(row) if row is not None else None

    def put(self, profile: Profile) -> None:
        """写入或更新一条窗口尺寸配置记录。

        同一 ``(key, source)`` 组合存在旧记录时执行覆盖更新，不会互相覆盖不同来源
        （如 ``AUTO`` 不会覆盖已有的 ``MANUAL``）。

        Args:
            profile: 待保存的配置对象（宽高单位为物理像素，``updated_at`` 为 Unix 秒级时间戳）。

        Returns:
            None。
        """
        with self._conn:
            self._conn.execute(_UPSERT_SQL, _profile_to_params(profile))

    def delete(self, key: ProfileKey, source: ProfileSource | None = None) -> None:
        """删除指定缓存键对应的配置记录。

        Args:
            key: 目标缓存键。
            source: 指定仅删除某来源（``AUTO`` 或 ``MANUAL``）的记录；
                为 ``None`` 时删除该键下所有来源的记录。

        Returns:
            None。
        """
        encoded_rule = _encode_title_rule(key.title_rule)
        base_params: tuple[Any, ...] = (
            key.process_name,
            key.class_name,
            encoded_rule,
            key.resolution[0],
            key.resolution[1],
            key.dpi,
        )
        with self._conn:
            if source is None:
                self._conn.execute(
                    """
                    DELETE FROM profiles
                    WHERE process_name = ?
                      AND class_name = ?
                      AND title_rule = ?
                      AND res_w = ?
                      AND res_h = ?
                      AND dpi = ?
                    """,
                    base_params,
                )
            else:
                self._conn.execute(
                    """
                    DELETE FROM profiles
                    WHERE process_name = ?
                      AND class_name = ?
                      AND title_rule = ?
                      AND res_w = ?
                      AND res_h = ?
                      AND dpi = ?
                      AND source = ?
                    """,
                    (*base_params, source.value),
                )

    def list_all(self) -> list[Profile]:
        """列出数据库中保存的全部窗口尺寸配置。

        Returns:
            全部 ``Profile`` 记录组成的列表。
        """
        rows = self._conn.execute(
            """
            SELECT process_name, class_name, title_rule, res_w, res_h, dpi,
                   source, width, height, anchor, score, updated_at
            FROM profiles
            ORDER BY process_name, class_name, title_rule, res_w, res_h, dpi, source
            """
        ).fetchall()
        return [_row_to_profile(row) for row in rows]

    def save_envelope(self, envelope: SizeEnvelope) -> None:
        """写入或更新指定应用的尺寸包络缓存。

        Args:
            envelope: 待保存的不可变 ``SizeEnvelope`` 对象。

        Returns:
            None。
        """
        with self._conn:
            self._conn.execute(_UPSERT_ENVELOPE_SQL, _envelope_to_params(envelope))

    def get_envelope(self, app_id: str) -> SizeEnvelope | None:
        """按应用标识查询已缓存的尺寸包络。

        Args:
            app_id: 稳定应用标识。

        Returns:
            命中的 ``SizeEnvelope``；若不存在则返回 ``None``。
        """
        row = self._conn.execute(
            """
            SELECT app_id, tiers_json, height_rule, source,
                   min_width, min_height, saturation_width, aspect_ratio, dpi, updated_at
            FROM envelopes
            WHERE app_id = ?
            """,
            (app_id,),
        ).fetchone()
        return _row_to_envelope(row) if row is not None else None

    def list_envelopes(self) -> list[SizeEnvelope]:
        """列出数据库中保存的全部尺寸包络记录（按 ``app_id`` 升序）。

        Returns:
            全部 ``SizeEnvelope`` 记录组成的列表。
        """
        rows = self._conn.execute(
            """
            SELECT app_id, tiers_json, height_rule, source,
                   min_width, min_height, saturation_width, aspect_ratio, dpi, updated_at
            FROM envelopes
            ORDER BY app_id
            """
        ).fetchall()
        return [_row_to_envelope(row) for row in rows]

    def delete_envelope(self, app_id: str) -> bool:
        """删除指定应用标识对应的尺寸包络缓存。

        Args:
            app_id: 目标应用标识。

        Returns:
            实际删除了记录时返回 ``True``，未命中任何记录时返回 ``False``。
        """
        with self._conn:
            cursor = self._conn.execute(
                "DELETE FROM envelopes WHERE app_id = ?",
                (app_id,),
            )
        return cursor.rowcount > 0


def _extract_title_rule(process_name: str, title: str) -> str | None:
    """按窗口标题区分浏览器站点，返回写进缓存键的站点 id。

    同一个浏览器里，B 站视频页和 GitHub 需要的宽度差很多，所以浏览器的缓存按站点分开存；
    只看标题（不读地址栏），保证缓存命中路径足够快。未收录的站点和非浏览器进程返回
    ``None``，即不按标题细分。
    """
    return site_title_rule(process_name, title)


def make_key(win: WindowInfo) -> ProfileKey:
    """根据窗口信息生成规范化的配置缓存键。

    负责提取规范化进程名（小写）、窗口类名、可选标题规则（如浏览器站点区分），并绑定
    所在显示器的物理分辨率与 DPI。

    Args:
        win: 目标窗口快照信息。

    Returns:
        生成的不可变 ``ProfileKey`` 对象。
    """
    process_name = win.process_name.strip().lower()
    title_rule = _extract_title_rule(process_name, win.title)
    return ProfileKey(
        process_name=process_name,
        class_name=win.class_name,
        title_rule=title_rule,
        resolution=win.monitor.resolution,
        dpi=win.monitor.dpi,
    )
