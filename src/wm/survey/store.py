"""调查结果存储：追加写入的 JSON Lines，全部留在本地。

每完成一个场景追加一行，不改写旧行（用户“上一个”重答会追加新行，
分析时同一参与者同一场景取最后一行）。不记录任何个人信息：
参与者 id 是随机 uuid，身份只是用户自选的标签。
"""

from __future__ import annotations

import json
import os
import time
import uuid
from collections.abc import Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from wm import __version__
from wm.survey.logic import NRect
from wm.types import ArrangeWeights

SCHEMA_VERSION = 1
IDENTITY_CHOICES = ("程序员", "研究生", "设计", "办公", "其他")


def default_survey_dir() -> Path:
    """``%LOCALAPPDATA%\\AdaptiveWM\\survey``；非 Windows 退回 ``~/.local/share``。"""
    base = os.environ.get("LOCALAPPDATA")
    root = Path(base) if base else Path.home() / ".local" / "share"
    return root / "AdaptiveWM" / "survey"


def solver_version() -> str:
    """求解器版本标记：包版本（权重另存）。"""
    return f"wm-{__version__}"


def load_or_create_participant(directory: Path) -> str:
    """读取或生成参与者 id（随机 uuid），保存在同目录，方便中途退出后续答。"""
    path = directory / "participant.txt"
    if path.exists():
        text = path.read_text(encoding="utf-8").strip()
        if text:
            return text
    directory.mkdir(parents=True, exist_ok=True)
    pid = uuid.uuid4().hex
    path.write_text(pid, encoding="utf-8")
    return pid


@dataclass
class SurveyResponse:
    """一个场景的作答记录。

    Attributes:
        user_rects: 用户排布，``hwnd -> 归一化矩形``。
        candidates: 求解器 Top-3（按求解器顺序）的归一化矩形，用于离线分析。
        favourite: 第二步选的最爱（候选下标，0 起）；``None`` 表示“都不如我的”或未做第二步。
        none_better: 用户明确选了“都不如我的”。
        ratings: 对每个候选的 1–5 分。
    """

    participant_id: str
    scenario: str
    user_rects: dict[int, NRect] = field(default_factory=dict)
    identity: str = ""
    skipped: bool = False
    seconds: float = 0.0
    drags: int = 0
    candidates: list[dict[int, NRect]] = field(default_factory=list)
    favourite: int | None = None
    none_better: bool = False
    ratings: list[int] = field(default_factory=list)
    solver_version: str = field(default_factory=solver_version)
    weights: dict[str, float] = field(default_factory=lambda: ArrangeWeights().to_dict())
    timestamp: float = field(default_factory=time.time)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": SCHEMA_VERSION,
            "participant_id": self.participant_id,
            "identity": self.identity,
            "scenario": self.scenario,
            "skipped": self.skipped,
            "user_rects": {str(h): list(r) for h, r in self.user_rects.items()},
            "seconds": round(self.seconds, 2),
            "drags": self.drags,
            "candidates": [{str(h): list(r) for h, r in c.items()} for c in self.candidates],
            "favourite": self.favourite,
            "none_better": self.none_better,
            "ratings": self.ratings,
            "solver_version": self.solver_version,
            "weights": self.weights,
            "timestamp": self.timestamp,
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> SurveyResponse:
        def rects(raw: Mapping[str, Any]) -> dict[int, NRect]:
            return {
                int(h): (float(r[0]), float(r[1]), float(r[2]), float(r[3])) for h, r in raw.items()
            }

        fav = data.get("favourite")
        return cls(
            participant_id=str(data["participant_id"]),
            scenario=str(data["scenario"]),
            user_rects=rects(data.get("user_rects", {})),
            identity=str(data.get("identity", "")),
            skipped=bool(data.get("skipped", False)),
            seconds=float(data.get("seconds", 0.0)),
            drags=int(data.get("drags", 0)),
            candidates=[rects(c) for c in data.get("candidates", [])],
            favourite=int(fav) if fav is not None else None,
            none_better=bool(data.get("none_better", False)),
            ratings=[int(x) for x in data.get("ratings", [])],
            solver_version=str(data.get("solver_version", "")),
            weights={str(k): float(v) for k, v in data.get("weights", {}).items()},
            timestamp=float(data.get("timestamp", 0.0)),
        )


class SurveyStore:
    """追加写入的 JSONL 存储。"""

    def __init__(self, path: Path | None = None) -> None:
        self.path = path or default_survey_dir() / "responses.jsonl"

    def append(self, response: SurveyResponse) -> None:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        line = json.dumps(response.to_dict(), ensure_ascii=False)
        with self.path.open("a", encoding="utf-8") as f:
            f.write(line + "\n")

    def read_all(self) -> list[SurveyResponse]:
        """读出全部记录；跳过损坏的行（例如写到一半断电），不让一行坏数据毁掉整份。"""
        if not self.path.exists():
            return []
        out: list[SurveyResponse] = []
        for raw in self.path.read_text(encoding="utf-8").splitlines():
            if not raw.strip():
                continue
            try:
                out.append(SurveyResponse.from_dict(json.loads(raw)))
            except (ValueError, KeyError, TypeError, IndexError):
                continue
        return out

    def export_json(self, target: Path) -> int:
        """导出为一个可读的 JSON 文件（缩进数组），返回记录数。"""
        records = [r.to_dict() for r in self.read_all()]
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(json.dumps(records, ensure_ascii=False, indent=2), encoding="utf-8")
        return len(records)
