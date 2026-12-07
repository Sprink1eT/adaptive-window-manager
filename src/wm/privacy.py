"""隐私文案常量与“查看我们存了什么”只读统计后端（任务 57）。

本模块不依赖 Qt 或 Win32，供设置页“隐私”小节（任务 59b）直接读取文案并展示
只读数据清单。所有统计只读取文件元信息与数据库行数，绝不创建缺失文件，
也绝不读取或返回窗口标题、网址、日志正文或截图内容。
"""

from __future__ import annotations

import os
import sqlite3
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Final

from wm._capture_image import debug_dir
from wm.learn import default_db_path as default_learn_db_path
from wm.settings import (
    DEFAULT_LEARNING_RETENTION_DAYS,
    default_settings_path,
    load_settings,
)
from wm.store import default_db_path as default_profiles_db_path
from wm.survey.store import default_survey_dir

# ---------------------------------------------------------------------------
# 设置页“隐私”小节面向最终用户的中文文案（供 59b 统一排版）
# ---------------------------------------------------------------------------

PRIVACY_SECTION_TITLE: Final[str] = "隐私"
PRIVACY_SUMMARY: Final[str] = "数据不上传，截图用完即删"
PRIVACY_DETAIL: Final[str] = (
    "所有设置、尺寸缓存和学习样本只保存在本机；正常使用时的截图仅在内存中处理，用完立即释放。"
)
PRIVACY_RETENTION_TITLE: Final[str] = "学习数据保留期"
PRIVACY_RETENTION_DESC: Final[str] = "超过保留期的日常摆放样本会在启动时自动清理"
PRIVACY_RETENTION_LABELS: Final[dict[int, str]] = {
    30: "30 天",
    90: "90 天（默认）",
    0: "永久保留",
}
PRIVACY_INSPECT_TITLE: Final[str] = "查看我们存了什么"
PRIVACY_INSPECT_DESC: Final[str] = "只读查看本地保存的项目、数量与占用空间，不含任何窗口标题或截图"
PRIVACY_INSPECT_BTN: Final[str] = "查看清单"
PRIVACY_DIALOG_TITLE: Final[str] = "本地保存的数据清单"
PRIVACY_DIALOG_EMPTY: Final[str] = "当前本机尚未保存任何数据文件"


def format_retention_label(days: int) -> str:
    """把保留天数格式化为面向用户的中文说明。"""
    if days in PRIVACY_RETENTION_LABELS:
        return PRIVACY_RETENTION_LABELS[days]
    if days < 0:
        return PRIVACY_RETENTION_LABELS[DEFAULT_LEARNING_RETENTION_DAYS]
    return f"{days} 天"


def format_bytes(size_bytes: int) -> str:
    """把字节数格式化为易读大小（如 ``0 B``、``12.3 KB``）。"""
    size = max(0, int(size_bytes))
    if size < 1024:
        return f"{size} B"
    if size < 1024 * 1024:
        return f"{size / 1024:.1f} KB"
    return f"{size / (1024 * 1024):.1f} MB"


# ---------------------------------------------------------------------------
# 只读数据清单统计
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class StoredDataItem:
    """单项本地数据的只读摘要（仅含分类、数量与大小，不含敏感内容）。"""

    key: str
    name: str
    purpose: str
    location: str
    exists: bool
    count: int
    count_unit: str
    size_bytes: int
    retention: str


def _default_log_path() -> Path:
    """默认主日志路径（不导入 ``wm.app``，避免拉起 PySide6）。"""
    local = os.environ.get("LOCALAPPDATA")
    base = Path(local) if local else Path.home() / "AppData" / "Local"
    return base / "AdaptiveWM" / "awm.log"


def _safe_file_size(path: Path) -> int:
    try:
        return int(path.stat().st_size) if path.is_file() else 0
    except OSError:
        return 0


def _sqlite_size_with_sidecars(db_path: Path) -> int:
    return sum(
        _safe_file_size(Path(f"{db_path}{suffix}")) for suffix in ("", "-wal", "-shm", "-journal")
    )


def _count_sqlite_rows(db_path: Path, tables: Sequence[str]) -> int:
    """以只读 URI 模式统计指定表的总行数；文件不存在或不可读时返回 0。"""
    if not db_path.is_file():
        return 0
    uri = f"file:{db_path.resolve().as_posix()}?mode=ro"
    try:
        conn = sqlite3.connect(uri, uri=True, timeout=1.0)
    except sqlite3.Error:
        return 0
    total = 0
    try:
        existing = {
            str(row[0])
            for row in conn.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall()
        }
        for table in tables:
            if table in existing:
                row = conn.execute(f"SELECT COUNT(*) FROM {table}").fetchone()
                if row is not None:
                    total += int(row[0])
    except sqlite3.Error:
        return 0
    finally:
        conn.close()
    return total


def _count_jsonl_records(path: Path) -> int:
    if not path.is_file():
        return 0
    try:
        with path.open("r", encoding="utf-8", errors="ignore") as handle:
            return sum(1 for line in handle if line.strip())
    except OSError:
        return 0


def _inspect_settings(path: Path) -> StoredDataItem:
    exists = path.is_file()
    return StoredDataItem(
        key="settings",
        name="用户设置",
        purpose="保存快捷键、探测偏好、保留期与隐私名单",
        location=str(path),
        exists=exists,
        count=1 if exists else 0,
        count_unit="份",
        size_bytes=_safe_file_size(path),
        retention="修改或恢复默认前长期保留",
    )


def _inspect_profiles(db_path: Path) -> StoredDataItem:
    exists = db_path.is_file()
    count = _count_sqlite_rows(db_path, ("profiles", "envelopes"))
    return StoredDataItem(
        key="profiles",
        name="尺寸缓存",
        purpose="按应用标识与分辨率缓存窗口理想尺寸（不含标题）",
        location=str(db_path),
        exists=exists,
        count=count,
        count_unit="条",
        size_bytes=_sqlite_size_with_sidecars(db_path) if exists else 0,
        retention="手动删除或清除前长期保留",
    )


def _inspect_learning(db_path: Path, retention_days: int) -> StoredDataItem:
    exists = db_path.is_file()
    count = _count_sqlite_rows(db_path, ("observations", "choices", "scenes", "sides"))
    retention = (
        "永久保留" if retention_days <= 0 else f"{retention_days} 天（启动时自动清理过期记录）"
    )
    return StoredDataItem(
        key="learning",
        name="偏好学习样本",
        purpose="仅存应用标识与归一化位置数字，用于优化排布",
        location=str(db_path),
        exists=exists,
        count=count,
        count_unit="条",
        size_bytes=_sqlite_size_with_sidecars(db_path) if exists else 0,
        retention=retention,
    )


def _inspect_logs(log_path: Path) -> StoredDataItem:
    candidates = (log_path, log_path.parent / "awm-hang.log")
    existing = [p for p in candidates if p.is_file()]
    return StoredDataItem(
        key="logs",
        name="运行与诊断日志",
        purpose="记录耗时、异常与卡死调用栈，绝不记录窗口标题",
        location=str(log_path),
        exists=bool(existing),
        count=len(existing),
        count_unit="个文件",
        size_bytes=sum(_safe_file_size(p) for p in existing),
        retention="仅保存在本机，可随时删除",
    )


def _inspect_debug_images(directory: Path) -> StoredDataItem:
    pngs: list[Path] = []
    if directory.is_dir():
        try:
            pngs = [p for p in directory.iterdir() if p.is_file() and p.suffix.lower() == ".png"]
        except OSError:
            pngs = []
    return StoredDataItem(
        key="debug_images",
        name="调试截图",
        purpose="仅在显式开启调试截图时生成；正常使用不写盘",
        location=str(directory),
        exists=bool(pngs),
        count=len(pngs),
        count_unit="张",
        size_bytes=sum(_safe_file_size(p) for p in pngs),
        retention="默认关闭；开启时 24 小时后自动清理",
    )


def _inspect_survey(responses_path: Path) -> StoredDataItem:
    participant_path = responses_path.parent / "participant.txt"
    exists = responses_path.is_file() or participant_path.is_file()
    size_bytes = _safe_file_size(responses_path) + _safe_file_size(participant_path)
    return StoredDataItem(
        key="survey",
        name="离线问卷记录",
        purpose="仅在主动填写排布问卷时生成的匿名偏好作答",
        location=str(responses_path),
        exists=exists,
        count=_count_jsonl_records(responses_path),
        count_unit="条",
        size_bytes=size_bytes,
        retention="仅本地保存，可随时删除",
    )


def inspect_stored_data(
    *,
    settings_path: Path | None = None,
    profiles_db_path: Path | None = None,
    learn_db_path: Path | None = None,
    log_path: Path | None = None,
    debug_directory: Path | None = None,
    survey_path: Path | None = None,
    retention_days: int | None = None,
) -> list[StoredDataItem]:
    """返回本机已存数据的只读清单（绝不创建缺失文件，也不返回窗口标题或敏感内容）。"""
    resolved_settings = settings_path if settings_path is not None else default_settings_path()
    resolved_profiles = (
        profiles_db_path if profiles_db_path is not None else Path(default_profiles_db_path())
    )
    resolved_learn = learn_db_path if learn_db_path is not None else default_learn_db_path()
    resolved_log = log_path if log_path is not None else _default_log_path()
    resolved_debug = debug_directory if debug_directory is not None else debug_dir()
    resolved_survey = (
        survey_path if survey_path is not None else default_survey_dir() / "responses.jsonl"
    )
    days = (
        load_settings(resolved_settings).learning_retention_days
        if retention_days is None
        else int(retention_days)
    )
    return [
        _inspect_settings(resolved_settings),
        _inspect_profiles(resolved_profiles),
        _inspect_learning(resolved_learn, days),
        _inspect_logs(resolved_log),
        _inspect_debug_images(resolved_debug),
        _inspect_survey(resolved_survey),
    ]


__all__ = [
    "PRIVACY_DETAIL",
    "PRIVACY_DIALOG_EMPTY",
    "PRIVACY_DIALOG_TITLE",
    "PRIVACY_INSPECT_BTN",
    "PRIVACY_INSPECT_DESC",
    "PRIVACY_INSPECT_TITLE",
    "PRIVACY_RETENTION_DESC",
    "PRIVACY_RETENTION_LABELS",
    "PRIVACY_RETENTION_TITLE",
    "PRIVACY_SECTION_TITLE",
    "PRIVACY_SUMMARY",
    "StoredDataItem",
    "format_bytes",
    "format_retention_label",
    "inspect_stored_data",
]
