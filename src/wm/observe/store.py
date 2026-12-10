"""观察样本的 sqlite 存储（``observations`` 表，建表语句在 ``wm.learn`` 的统一 schema 里）。

只存数字、``app_id`` 集合哈希、时间戳与 gain；不存标题、截图、URL。
"""

from __future__ import annotations

import hashlib
import json
import sqlite3
import time
from collections.abc import Sequence
from dataclasses import dataclass, field

from wm.observe.geometry import NRect

OBSERVATION_CAP = 2000  # 最多保留的观察条数


def app_set_hash(app_ids: Sequence[str]) -> str:
    """应用集合（与顺序无关、去重）的哈希，用来判断“同一组应用”。"""
    payload = "|".join(sorted(set(app_ids)))
    return hashlib.sha1(payload.encode("utf-8")).hexdigest()[:16]


@dataclass(frozen=True)
class Observation:
    """一次日常摆放对应的学习样本。

    ``rects`` 按 ``app_id`` 排序后的归一化矩形；``app_ids`` 仅在内存里供“最近学到了什么”展示，
    不入库（库里只有 ``app_hash``）。
    """

    ts: float
    app_hash: str
    kind: str
    gain: float
    chosen: dict[str, float]
    skipped: list[dict[str, float]]
    rects: tuple[NRect, ...]
    app_ids: tuple[str, ...] = field(default=(), compare=False)


class ObservationStore:
    """``observations`` 表的读写（线程安全由持有者 ``Learner`` 的锁保证）。"""

    def __init__(self, conn: sqlite3.Connection) -> None:
        self._conn = conn

    def add(self, obs: Observation, *, commit: bool = True) -> None:
        """写入一条观察；``commit=False`` 时由调用方的事务统一提交或回滚。"""
        self._conn.execute(
            "INSERT INTO observations(ts, app_hash, kind, gain, chosen, skipped, rects) "
            "VALUES (?, ?, ?, ?, ?, ?, ?)",
            (
                obs.ts,
                obs.app_hash,
                obs.kind,
                obs.gain,
                json.dumps(obs.chosen),
                json.dumps(obs.skipped),
                json.dumps([list(r) for r in obs.rects]),
            ),
        )
        self._conn.execute(
            "DELETE FROM observations WHERE id <= (SELECT MAX(id) FROM observations) - ?",
            (OBSERVATION_CAP,),
        )
        if commit:
            self._conn.commit()

    def count(self) -> int:
        return int(self._conn.execute("SELECT COUNT(*) FROM observations").fetchone()[0])

    def recent(self, limit: int = 20, app_hash: str | None = None) -> list[Observation]:
        """最近的观察（新的在前）；可只取某个应用集合的。"""
        sql = "SELECT ts, app_hash, kind, gain, chosen, skipped, rects FROM observations"
        args: tuple[object, ...] = ()
        if app_hash is not None:
            sql += " WHERE app_hash = ?"
            args = (app_hash,)
        rows = self._conn.execute(sql + " ORDER BY id DESC LIMIT ?", (*args, limit)).fetchall()
        return [
            Observation(
                ts=float(ts),
                app_hash=str(h),
                kind=str(kind),
                gain=float(gain),
                chosen=json.loads(c),
                skipped=json.loads(s),
                rects=tuple((r[0], r[1], r[2], r[3]) for r in json.loads(rects)),
            )
            for ts, h, kind, gain, c, s, rects in rows
        ]

    def prune_expired(
        self, retention_days: int, now: float | None = None, *, commit: bool = True
    ) -> int:
        """按保留期清理过期观察样本；``retention_days <= 0`` 表示永久保留，不做清理。"""
        if retention_days <= 0:
            return 0
        current = time.time() if now is None else float(now)
        cutoff = current - retention_days * 86400.0
        cur = self._conn.execute("DELETE FROM observations WHERE ts < ?", (cutoff,))
        if commit:
            self._conn.commit()
        return max(0, int(cur.rowcount))
