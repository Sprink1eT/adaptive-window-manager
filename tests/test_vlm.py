"""``wm.vlm`` 测试：全部使用注入的假客户端，不联网。"""

from __future__ import annotations

import json
from types import SimpleNamespace
from typing import Any

import numpy as np
import pytest

from wm.classify import WindowClassifier, compute_app_id
from wm.types import (
    ContentShape,
    InteractionMode,
    MonitorInfo,
    Rect,
    WindowInfo,
    WindowRole,
)
from wm.vlm import VlmConfig, VlmLabeler, downscale, parse_label

GOOD = json.dumps(
    {
        "role_hint": "reference",
        "shape": "document",
        "interaction": "reading",
        "pane_count": 2,
        "confidence": 0.9,
    }
)


class FakeClient:
    """按预设队列返回内容（或抛异常），记录每次调用的 model。"""

    def __init__(self, outputs: list[str | Exception]) -> None:
        self.outputs = outputs
        self.models: list[str] = []
        self.kwargs: list[dict[str, Any]] = []
        self.chat = SimpleNamespace(completions=SimpleNamespace(create=self._create))

    def _create(self, **kw: Any) -> Any:
        self.models.append(kw["model"])
        self.kwargs.append(kw)
        out = self.outputs.pop(0) if self.outputs else TimeoutError()
        if isinstance(out, Exception):
            raise out
        msg = SimpleNamespace(content=out)
        return SimpleNamespace(choices=[SimpleNamespace(message=msg)])


def make_win(proc: str = "notepad.exe", title: str = "秘密标题") -> WindowInfo:
    mon = MonitorInfo(1, Rect(0, 0, 2560, 1400), 96, (2560, 1440))
    return WindowInfo(1, proc, "Cls", title, Rect(0, 0, 800, 600), mon, None)


IMG = np.zeros((2000, 1000, 3), dtype=np.uint8)


def test_parse_label_ok_and_failures() -> None:
    t = parse_label(GOOD, source="vlm")
    assert t is not None
    assert t.role_hint is WindowRole.REFERENCE
    assert t.shape is ContentShape.DOCUMENT
    assert t.interaction is InteractionMode.READING
    assert t.pane_count == 2
    assert parse_label(json.dumps({"role_hint": "primary"}), source="vlm") is None
    bad = json.loads(GOOD)
    bad["shape"] = "nonsense"
    assert parse_label(json.dumps(bad), source="vlm") is None
    assert parse_label("not json", source="vlm") is None


def test_downscale() -> None:
    assert max(downscale(IMG).shape[:2]) == 1024
    small = np.zeros((100, 50, 3), dtype=np.uint8)
    assert downscale(small) is small


def test_local_success_no_title_sent() -> None:
    client = FakeClient([GOOD])
    lab = VlmLabeler(VlmConfig(), client=client)
    t = lab.label(make_win(), IMG, "sig")
    assert t is not None and t.source == "vlm"
    assert "秘密标题" not in json.dumps(client.kwargs[0], ensure_ascii=False)
    assert lab.cloud_log == []


def test_local_timeout_falls_back_to_cloud() -> None:
    client = FakeClient([TimeoutError(), GOOD])
    lab = VlmLabeler(VlmConfig(allow_cloud=True), client=client)
    assert lab.label(make_win(), IMG, "sig") is not None
    assert len(client.models) == 2
    assert len(lab.cloud_log) == 1
    assert len(lab.cloud_log[0][1]) == 64  # 只记录时间与哈希


def test_all_fail_returns_none() -> None:
    client = FakeClient([TimeoutError(), "garbage", TimeoutError()])
    lab = VlmLabeler(VlmConfig(allow_cloud=True), client=client)
    assert lab.label(make_win(), IMG, "sig") is None
    assert len(client.models) == 3


def test_cloud_never_called_when_disabled() -> None:
    client = FakeClient([TimeoutError(), TimeoutError()])
    lab = VlmLabeler(VlmConfig(allow_cloud=False), client=client)
    assert lab.label(make_win(), IMG, "sig") is None
    assert len(client.models) == 1  # 只有本地
    assert lab.cloud_log == []


@pytest.mark.parametrize("allow_cloud", [False, True])
def test_local_only_app_never_screenshots_or_calls(
    allow_cloud: bool, monkeypatch: pytest.MonkeyPatch
) -> None:
    """M15：仅本地应用在截图编码前即被拒绝，任何后端都不被调用。"""
    import wm.vlm as vlm

    def boom(*a: Any, **k: Any) -> Any:
        raise AssertionError("local-only 应用不应触发截图处理")

    monkeypatch.setattr(vlm, "downscale", boom)
    client = FakeClient([GOOD, GOOD, GOOD])
    lab = VlmLabeler(VlmConfig(allow_cloud=allow_cloud), client=client)
    assert lab.label(make_win("WeChat.exe"), IMG, "sig") is None
    assert client.models == []
    assert lab.cloud_log == []


def test_cache_hit_and_expiry() -> None:
    now = [1000.0]
    client = FakeClient([GOOD, GOOD])
    lab = VlmLabeler(VlmConfig(), client=client, time_fn=lambda: now[0])
    win = make_win()
    first = lab.label(win, IMG, "sig")
    second = lab.label(win, IMG, "sig")
    assert first is not None and second is not None
    assert second.source == "cache"
    assert len(client.models) == 1
    now[0] += 8 * 86400  # 超过 7 天
    lab.label(win, IMG, "sig")
    assert len(client.models) == 2


def test_cache_has_no_title_and_works_with_classifier() -> None:
    client = FakeClient([GOOD])
    lab = VlmLabeler(VlmConfig(), client=client)
    win = make_win()
    lab.label(win, IMG, "sig")
    dump = "\n".join(lab._db.iterdump())  # noqa: SLF001
    assert "秘密标题" not in dump
    entry = lab.as_cache_lookup()(compute_app_id(win), "sig")
    assert entry is not None
    cls = WindowClassifier(vlm_cache_lookup=lab.as_cache_lookup())
    traits = cls.classify(win, layout_sig="sig")
    assert traits.role_hint is WindowRole.REFERENCE


def test_no_cloud_requests_constructed_when_cloud_disabled(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """默认 allow_cloud=False 时绝不构造云端 OpenAI 客户端（即使配置非回环 URL）。"""
    import types

    created_urls: list[str] = []

    class FakeOpenAI:
        def __init__(self, *, base_url: str, **_kw: Any) -> None:
            created_urls.append(base_url)
            self.chat = SimpleNamespace(
                completions=SimpleNamespace(
                    create=lambda **_c: (_ for _ in ()).throw(TimeoutError())
                )
            )

    monkeypatch.setitem(
        __import__("sys").modules,
        "openai",
        types.SimpleNamespace(OpenAI=FakeOpenAI),
    )

    lab_local = VlmLabeler(VlmConfig(allow_cloud=False))
    assert lab_local.label(make_win(), IMG, "sig") is None
    assert created_urls == ["http://localhost:11434/v1"]
    assert lab_local.cloud_log == []

    created_urls.clear()
    lab_remote = VlmLabeler(VlmConfig(base_url="https://api.example.com/v1", allow_cloud=False))
    assert lab_remote.label(make_win(), IMG, "sig") is None
    assert created_urls == []
    assert lab_remote.cloud_log == []


@pytest.mark.parametrize("proc", ["", "PrivateApp.exe"])
def test_custom_or_empty_process_never_constructs_openai_client(
    proc: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    import types

    def fail_openai(**_kw: Any) -> Any:
        raise AssertionError("隐私或未知进程绝不应构造 OpenAI 客户端")

    monkeypatch.setitem(
        __import__("sys").modules,
        "openai",
        types.SimpleNamespace(OpenAI=fail_openai),
    )
    lab = VlmLabeler(VlmConfig(allow_cloud=True), local_only_apps=["privateapp.exe"])
    assert lab.label(make_win(proc=proc), IMG, "sig") is None
    assert lab.cloud_log == []
