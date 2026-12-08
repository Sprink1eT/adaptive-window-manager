"""窗口截图打标签（可插拔 VLM 后端）、隐私闸门与 SQLite 缓存。

设计要点（为什么这样做）：
- VLM 只产出 ``WindowTraits``（角色/形态/交互/栏数），永远不输出坐标。
- 隐私闸门写在 ``label`` 的最前面：仅本地应用在“截图编码之前”就返回，
  任何后端都不会被调用（M15）；云端后端只有 ``allow_cloud=True`` 才进入链条。
- 缓存按 ``(app_id, layout_sig)``，7 天有效，库里不存窗口标题。
"""

from __future__ import annotations

import hashlib
import json
import os
import sqlite3
import threading
import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Any
from urllib.parse import urlsplit

import cv2
import numpy as np

from wm.classify import (
    VLM_CACHE_TTL_SECONDS,
    VlmCacheEntry,
    compute_app_id,
    is_local_only_process,
)
from wm.types import (
    ContentShape,
    InteractionMode,
    PrivacyLevel,
    WindowInfo,
    WindowRole,
    WindowTraits,
)

# 云端后端的固定参数；api_key 只从环境变量读取，绝不写进仓库。
_BAILIAN_URL = "https://dashscope.aliyuncs.com/compatible-mode/v1"
_BAILIAN_MODEL = "qwen-vl-max"
_BAILIAN_KEY_ENV = "DASHSCOPE_API_KEY"
_DEEPSEEK_URL = "https://api.deepseek.com/v1"
_DEEPSEEK_MODEL = "deepseek-chat"
_DEEPSEEK_KEY_ENV = "DEEPSEEK_API_KEY"
_LOCAL_HOSTS = frozenset({"localhost", "127.0.0.1", "::1"})


def _is_loopback_url(url: str) -> bool:
    """仅当地址指向本机回环主机时返回 ``True``，防止未开云端时误连公网端点。"""
    try:
        host = (urlsplit(url).hostname or "").strip().lower()
    except ValueError:
        return False
    return host in _LOCAL_HOSTS


_ROLE_VALUES = tuple(r.value for r in WindowRole if r is not WindowRole.EXCLUDED)
_SHAPE_VALUES = tuple(s.value for s in ContentShape)
_INTERACTION_VALUES = tuple(i.value for i in InteractionMode)

# 输出契约（JSON Schema），同时用于约束模型与说明文档。
LABEL_SCHEMA: dict[str, Any] = {
    "type": "object",
    "properties": {
        "role_hint": {"type": "string", "enum": list(_ROLE_VALUES)},
        "shape": {"type": "string", "enum": list(_SHAPE_VALUES)},
        "interaction": {"type": "string", "enum": list(_INTERACTION_VALUES)},
        "pane_count": {"type": "integer", "minimum": 1},
        "confidence": {"type": "number", "minimum": 0, "maximum": 1},
    },
    "required": ["role_hint", "shape", "interaction", "pane_count", "confidence"],
    "additionalProperties": False,
}

_PROMPT = (
    "You label a desktop application window screenshot. Application process: {proc}. "
    "Reply with JSON only, matching the schema: role_hint, shape, interaction, "
    "pane_count (main content columns), confidence (0-1). Never output coordinates."
)


@dataclass(frozen=True)
class VlmConfig:
    """VLM 配置；默认只用本地 Ollama，云端总开关默认关。"""

    base_url: str = "http://localhost:11434/v1"  # 本地 Ollama，OpenAI 兼容
    model: str = "qwen3.5:9b"
    api_key: str = "ollama"
    timeout_s: float = 8.0
    allow_cloud: bool = False  # 云端总开关，默认关


@dataclass(frozen=True)
class _Backend:
    """后端链中的一环：同一个 openai 客户端换 base_url/model/api_key。"""

    name: str
    base_url: str
    model: str
    api_key: str | None  # None 表示需要但缺失（真实客户端会被跳过）
    is_cloud: bool


def parse_label(text: str, *, source: str) -> WindowTraits | None:
    """把模型输出解析为 ``WindowTraits``；任何不合法情形返回 ``None``（纯函数）。"""
    try:
        data = json.loads(text)
    except (ValueError, TypeError):
        return None
    if not isinstance(data, dict):
        return None
    try:
        role = WindowRole(data["role_hint"])
        shape = ContentShape(data["shape"])
        interaction = InteractionMode(data["interaction"])
        pane = data["pane_count"]
        conf = data["confidence"]
    except (KeyError, ValueError, TypeError):
        return None
    # EXCLUDED 由规则/用户决定，不接受 VLM 输出；bool 是 int 子类需排除
    if role is WindowRole.EXCLUDED:
        return None
    if isinstance(pane, bool) or not isinstance(pane, int) or pane < 1:
        return None
    if isinstance(conf, bool) or not isinstance(conf, (int, float)) or not 0.0 <= conf <= 1.0:
        return None
    return WindowTraits(
        role_hint=role,
        shape=shape,
        interaction=interaction,
        privacy=PrivacyLevel.NORMAL,
        confidence=float(conf),
        source=source,
        pane_count=pane,
    )


def downscale(image: np.ndarray, max_side: int = 1024) -> np.ndarray:
    """把图像长边缩到 ``max_side`` 以内（不放大），降低上传量与推理耗时。"""
    h, w = image.shape[:2]
    longest = max(h, w)
    if longest <= max_side:
        return image
    scale = max_side / longest
    new_size = (max(1, round(w * scale)), max(1, round(h * scale)))
    resized: np.ndarray = cv2.resize(image, new_size, interpolation=cv2.INTER_AREA)
    return resized


class VlmLabeler:
    """窗口标签器：隐私闸门 → 缓存 → 后端链（本地 → 百炼 → DeepSeek）。"""

    def __init__(
        self,
        config: VlmConfig,
        cache_path: str | None = None,
        *,
        client: object | None = None,
        time_fn: Callable[[], float] | None = None,
        local_only_apps: Sequence[str] = (),
    ) -> None:
        self._config = config
        self._client = client
        self._time_fn = time_fn if time_fn is not None else time.time
        self._local_only_apps = frozenset(
            app.strip().lower() for app in local_only_apps if app.strip()
        )
        self._lock = threading.Lock()
        self._db = sqlite3.connect(cache_path or ":memory:", check_same_thread=False)
        self._db.execute(
            "CREATE TABLE IF NOT EXISTS vlm_cache ("
            "app_id TEXT NOT NULL, layout_sig TEXT NOT NULL, role_hint TEXT NOT NULL, "
            "shape TEXT NOT NULL, interaction TEXT NOT NULL, pane_count INTEGER NOT NULL, "
            "confidence REAL NOT NULL, updated_at REAL NOT NULL, "
            "PRIMARY KEY (app_id, layout_sig))"
        )
        self._db.commit()
        # 云端调用审计：只记录时间与截图哈希，不含标题或图像
        self.cloud_log: list[tuple[float, str]] = []

    def _is_private(self, process_name: str) -> bool:
        """进程名为空、在内置隐私名单或用户自定义仅本地名单中，均拒绝打标签与外连。"""
        proc = process_name.strip().lower()
        return not proc or is_local_only_process(proc) or proc in self._local_only_apps

    # ------------------------------------------------------------------ 缓存
    def _cache_get(self, app_id: str, layout_sig: str) -> VlmCacheEntry | None:
        """读取缓存；过期条目视为未命中。"""
        with self._lock:
            row = self._db.execute(
                "SELECT role_hint, shape, interaction, pane_count, confidence, updated_at "
                "FROM vlm_cache WHERE app_id=? AND layout_sig=?",
                (app_id, layout_sig),
            ).fetchone()
        if row is None:
            return None
        updated_at = float(row[5])
        age = self._time_fn() - updated_at
        if age < 0 or age > VLM_CACHE_TTL_SECONDS:
            return None
        try:
            traits = WindowTraits(
                role_hint=WindowRole(row[0]),
                shape=ContentShape(row[1]),
                interaction=InteractionMode(row[2]),
                privacy=PrivacyLevel.NORMAL,
                confidence=float(row[4]),
                source="cache",
                pane_count=int(row[3]),
            )
        except ValueError:
            return None
        return VlmCacheEntry(traits=traits, updated_at=updated_at)

    def _cache_put(self, app_id: str, layout_sig: str, traits: WindowTraits) -> None:
        """写缓存（不含窗口标题）。"""
        with self._lock:
            self._db.execute(
                "INSERT OR REPLACE INTO vlm_cache VALUES (?,?,?,?,?,?,?,?)",
                (
                    app_id,
                    layout_sig,
                    traits.role_hint.value,
                    traits.shape.value,
                    traits.interaction.value,
                    traits.pane_count,
                    traits.confidence,
                    self._time_fn(),
                ),
            )
            self._db.commit()

    def as_cache_lookup(self) -> Callable[[str, str], VlmCacheEntry | None]:
        """给 ``WindowClassifier(vlm_cache_lookup=...)`` 用的查表函数。"""
        return self._cache_get

    # ------------------------------------------------------------------ 后端
    def _backends(self) -> list[_Backend]:
        """按“本地 → 云端百炼 → DeepSeek”构造后端链；云端只在总开关开启时出现。"""
        cfg = self._config
        chain: list[_Backend] = []
        primary_is_cloud = not _is_loopback_url(cfg.base_url)
        if not primary_is_cloud or cfg.allow_cloud:
            chain.append(_Backend("local", cfg.base_url, cfg.model, cfg.api_key, primary_is_cloud))
        if cfg.allow_cloud:
            chain.append(
                _Backend(
                    "bailian",
                    _BAILIAN_URL,
                    _BAILIAN_MODEL,
                    os.environ.get(_BAILIAN_KEY_ENV),
                    True,
                )
            )
            chain.append(
                _Backend(
                    "deepseek",
                    _DEEPSEEK_URL,
                    _DEEPSEEK_MODEL,
                    os.environ.get(_DEEPSEEK_KEY_ENV),
                    True,
                )
            )
        return chain

    def _client_for(self, backend: _Backend) -> Any | None:
        """注入的客户端优先（测试用）；否则按后端新建 openai 客户端。"""
        if backend.is_cloud and not self._config.allow_cloud:
            return None
        if self._client is not None:
            return self._client
        if backend.api_key is None:
            return None
        from openai import OpenAI

        return OpenAI(
            base_url=backend.base_url,
            api_key=backend.api_key,
            timeout=self._config.timeout_s,
        )

    def _call(self, backend: _Backend, png_b64: str, proc: str) -> WindowTraits | None:
        """调用单个后端并解析；超时、异常、解析失败都返回 ``None``。"""
        if backend.is_cloud and not self._config.allow_cloud:
            return None
        client = self._client_for(backend)
        if client is None:
            return None
        try:
            resp = client.chat.completions.create(
                model=backend.model,
                temperature=0,
                timeout=self._config.timeout_s,
                response_format={
                    "type": "json_schema",
                    "json_schema": {"name": "window_label", "schema": LABEL_SCHEMA},
                },
                # 关闭思考模式的参数因后端而异（Ollama 用 think=False，百炼用
                # enable_thinking=False）；此处两者都带，待设备实测后确认并精简。
                extra_body={"think": False, "enable_thinking": False},
                messages=[
                    {
                        "role": "user",
                        "content": [
                            {"type": "text", "text": _PROMPT.format(proc=proc)},
                            {
                                "type": "image_url",
                                "image_url": {"url": f"data:image/png;base64,{png_b64}"},
                            },
                        ],
                    }
                ],
            )
            text = resp.choices[0].message.content
        except Exception:  # 超时/网络/格式错误统一降级到下一个后端
            return None
        if not isinstance(text, str):
            return None
        return parse_label(text, source="vlm")

    # ------------------------------------------------------------------ 主入口
    def label(self, win: WindowInfo, image: np.ndarray, layout_sig: str) -> WindowTraits | None:
        """给窗口截图打标签；失败返回 ``None``，由管线用兜底特征继续。

        只发送缩放后的截图和进程名，不含窗口标题。
        """
        # 隐私闸门：必须在任何截图处理/缓存/后端调用之前
        if self._is_private(win.process_name):
            return None

        app_id = compute_app_id(win)
        hit = self._cache_get(app_id, layout_sig)
        if hit is not None:
            return hit.traits

        backends = self._backends()
        if not backends:
            return None

        import base64

        small = downscale(image)
        ok, buf = cv2.imencode(".png", small)
        if not ok:
            return None
        raw = buf.tobytes()
        png_b64 = base64.b64encode(raw).decode("ascii")
        digest = hashlib.sha256(raw).hexdigest()

        for backend in backends:
            # 双保险：云端后端必须 allow_cloud 且窗口非仅本地
            if backend.is_cloud and (
                not self._config.allow_cloud or self._is_private(win.process_name)
            ):
                continue
            if backend.is_cloud:
                self.cloud_log.append((self._time_fn(), digest))
            traits = self._call(backend, png_b64, win.process_name)
            if traits is not None:
                self._cache_put(app_id, layout_sig, traits)
                return traits
        return None

    def close(self) -> None:
        """关闭缓存数据库连接。"""
        with self._lock:
            self._db.close()
