"""wm.classify 单元测试。"""

from __future__ import annotations

import ast
from pathlib import Path

import pytest

from wm.arrange.pipeline import ArrangePipeline
from wm.classify import (
    VLM_CACHE_TTL_SECONDS,
    UserOverride,
    VlmCacheEntry,
    WindowClassifier,
    compute_app_id,
    compute_weight,
    identify_terminal_agent,
    refine_roles,
)
from wm.types import (
    ContentShape,
    InteractionMode,
    MonitorInfo,
    PrivacyLevel,
    Rect,
    WindowInfo,
    WindowRole,
    WindowTraits,
)

_MONITOR = MonitorInfo(
    handle=1,
    work_area=Rect(0, 0, 2560, 1392),
    dpi=96,
    resolution=(2560, 1440),
)


def _make_window(
    hwnd: int = 100,
    process_name: str = "unknown.exe",
    class_name: str = "TestClass",
    title: str = "Test Window",
) -> WindowInfo:
    return WindowInfo(
        hwnd=hwnd,
        process_name=process_name,
        class_name=class_name,
        title=title,
        rect=Rect(100, 100, 1000, 800),
        monitor=_MONITOR,
        min_size=None,
    )


def test_no_windows_api_or_pyside6_imported() -> None:
    """确认 wm.classify 不依赖任何 Windows API 或 PySide6（静态 AST 检查，不受其他测试污染）。"""
    classify_path = Path(__file__).resolve().parents[1] / "src" / "wm" / "classify.py"
    tree = ast.parse(classify_path.read_text(encoding="utf-8"), filename=str(classify_path))
    forbidden = {
        "PySide6",
        "ctypes",
        "win32gui",
        "win32api",
        "win32con",
        "uiautomation",
        "wm.winapi",
    }
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                assert alias.name.split(".")[0] not in forbidden
                assert alias.name not in forbidden
        elif isinstance(node, ast.ImportFrom) and node.module is not None:
            assert node.module.split(".")[0] not in forbidden
            assert node.module not in forbidden


# ---------------------------------------------------------------------------
# 第 2 级：内置规则表
# ---------------------------------------------------------------------------


def test_builtin_antigravity() -> None:
    classifier = WindowClassifier()
    win = _make_window(1, "Antigravity.exe", "Chrome_WidgetWin_1", "wm - Antigravity")
    traits = classifier.classify(win)
    assert traits.role_hint is WindowRole.PRIMARY
    assert traits.shape is ContentShape.MULTIPANE
    assert traits.interaction is InteractionMode.TYPING
    assert traits.privacy is PrivacyLevel.NORMAL
    assert traits.source == "rule"


def test_builtin_windows_terminal_distinguishes_claude_code_and_codex() -> None:
    classifier = WindowClassifier()

    claude_win = _make_window(
        2,
        "WindowsTerminal.exe",
        "CASCADIA_HOSTING_WINDOW_CLASS",
        "Claude Code - adaptive-window-manager",
    )
    codex_win = _make_window(
        3,
        "wt_custom.exe",
        "CASCADIA_HOSTING_WINDOW_CLASS",
        "OpenAI Codex CLI",
    )
    plain_win = _make_window(
        4,
        "WindowsTerminal.exe",
        "CASCADIA_HOSTING_WINDOW_CLASS",
        "Windows PowerShell",
    )

    assert identify_terminal_agent(claude_win.title) == "claude_code"
    assert identify_terminal_agent(codex_win.title) == "codex"
    assert identify_terminal_agent(plain_win.title) is None

    assert compute_app_id(claude_win) == "windowsterminal.exe:claude_code"
    assert compute_app_id(codex_win) == "wt_custom.exe:codex"

    for win in (claude_win, codex_win, plain_win):
        traits = classifier.classify(win)
        assert traits.role_hint is WindowRole.COMPANION
        assert traits.shape is ContentShape.TEXT_STREAM
        assert traits.interaction is InteractionMode.TYPING
        assert traits.source == "rule"

    assert classifier.classify(claude_win).confidence > classifier.classify(plain_win).confidence
    assert classifier.classify(codex_win).confidence > classifier.classify(plain_win).confidence


def test_builtin_edge_sites_docs_vs_video() -> None:
    classifier = WindowClassifier()

    docs_win = _make_window(10, "msedge.exe", "Chrome_WidgetWin_1", "Python Docs - Microsoft Edge")
    github_win = _make_window(
        11,
        "msedge.exe",
        "Chrome_WidgetWin_1",
        "owner/repo: 简介 - Microsoft Edge",
    )
    bili_video = _make_window(
        12,
        "msedge.exe",
        "Chrome_WidgetWin_1",
        "测试视频_哔哩哔哩_bilibili - 个人 - Microsoft Edge",
    )
    yt_watch = _make_window(
        13,
        "msedge.exe",
        "Chrome_WidgetWin_1",
        "Talk - YouTube - Microsoft Edge",
    )

    docs_traits = classifier.classify(docs_win)
    assert docs_traits.role_hint is WindowRole.REFERENCE
    assert docs_traits.shape is ContentShape.DOCUMENT
    assert docs_traits.source == "rule"

    gh_traits = classifier.classify(github_win)
    assert gh_traits.role_hint is WindowRole.REFERENCE
    assert gh_traits.shape is ContentShape.DOCUMENT

    bili_traits = classifier.classify(bili_video)
    assert bili_traits.role_hint is WindowRole.REFERENCE
    assert bili_traits.shape is ContentShape.MEDIA

    yt_traits = classifier.classify(yt_watch, url="https://www.youtube.com/watch?v=dQw4w9WgXcQ")
    assert yt_traits.role_hint is WindowRole.REFERENCE
    assert yt_traits.shape is ContentShape.MEDIA


@pytest.mark.parametrize("proc_name", ["WeChat.exe", "Weixin.exe", "wechat.exe"])
def test_builtin_wechat_forced_local_only(proc_name: str) -> None:
    classifier = WindowClassifier()
    win = _make_window(20, proc_name, "WeChatMainWndForPC", "微信")
    traits = classifier.classify(win)
    assert traits.role_hint is WindowRole.AMBIENT
    assert traits.shape is ContentShape.FIXED
    assert traits.interaction is InteractionMode.GLANCING
    assert traits.privacy is PrivacyLevel.LOCAL_ONLY
    assert traits.source == "rule"


def test_builtin_claude_desktop() -> None:
    classifier = WindowClassifier()
    win = _make_window(21, "Claude.exe", "Chrome_WidgetWin_1", "Claude")
    traits = classifier.classify(win)
    assert traits.role_hint is WindowRole.COMPANION
    assert traits.shape is ContentShape.MULTIPANE
    assert traits.interaction is InteractionMode.TYPING
    assert traits.source == "rule"


def test_builtin_excluded_windows() -> None:
    classifier = WindowClassifier()

    taskmgr = _make_window(30, "Taskmgr.exe", "TaskManagerWindow", "任务管理器")
    fullscreen_win = _make_window(31, "game.exe", "GameClass", "Game")
    topmost_win = _make_window(32, "overlay.exe", "OverlayClass", "Recorder")

    assert classifier.classify(taskmgr).role_hint is WindowRole.EXCLUDED
    assert classifier.classify(fullscreen_win, is_fullscreen=True).role_hint is WindowRole.EXCLUDED
    assert classifier.classify(topmost_win, is_topmost=True).role_hint is WindowRole.EXCLUDED


# ---------------------------------------------------------------------------
# 4 级优先级、VLM 缓存与兜底
# ---------------------------------------------------------------------------


def test_four_level_priority_and_vlm_cache_ttl() -> None:
    now = 1_700_000_000.0
    cached_traits = WindowTraits(
        role_hint=WindowRole.COMPANION,
        shape=ContentShape.DOCUMENT,
        interaction=InteractionMode.READING,
        privacy=PrivacyLevel.NORMAL,
        confidence=0.88,
        source="vlm",
    )
    cache = {
        ("obsidian.exe", "sig-2col"): VlmCacheEntry(
            traits=cached_traits,
            updated_at=now - 3600.0,
        ),
        ("expired.exe", "sig-1"): VlmCacheEntry(
            traits=cached_traits,
            updated_at=now - VLM_CACHE_TTL_SECONDS - 1.0,
        ),
    }
    overrides = {
        "msedge.exe": UserOverride(role=WindowRole.PRIMARY),
        "wechat.exe": UserOverride(role=WindowRole.COMPANION, privacy=PrivacyLevel.NORMAL),
    }
    classifier = WindowClassifier(
        user_overrides=overrides,
        vlm_cache=cache,
        time_fn=lambda: now,
    )

    # 第 1 级：用户覆盖高于内置规则
    edge_win = _make_window(40, "msedge.exe", "Chrome_WidgetWin_1", "Docs - Microsoft Edge")
    edge_traits = classifier.classify(edge_win)
    assert edge_traits.role_hint is WindowRole.PRIMARY
    assert edge_traits.source == "user_override"
    assert edge_traits.shape is ContentShape.DOCUMENT

    # 微信即使用户覆盖了角色，隐私等级依然强制 LOCAL_ONLY
    wechat_win = _make_window(41, "WeChat.exe", "WeChatMainWndForPC", "微信")
    wechat_traits = classifier.classify(wechat_win)
    assert wechat_traits.role_hint is WindowRole.COMPANION
    assert wechat_traits.privacy is PrivacyLevel.LOCAL_ONLY
    assert wechat_traits.source == "user_override"

    # 第 3 级：VLM 缓存命中且在 7 天有效期内
    obs_win = _make_window(42, "Obsidian.exe", "Chrome_WidgetWin_1", "Notes")
    obs_traits = classifier.classify(obs_win, layout_sig="sig-2col")
    assert obs_traits.role_hint is WindowRole.COMPANION
    assert obs_traits.shape is ContentShape.DOCUMENT
    assert obs_traits.source == "cache"

    # 过期缓存自动失效，退回第 4 级兜底
    exp_win = _make_window(43, "expired.exe", "SomeClass", "Expired")
    exp_traits = classifier.classify(exp_win, layout_sig="sig-1")
    assert exp_traits.shape is ContentShape.UNKNOWN
    assert exp_traits.confidence == pytest.approx(0.2)
    assert exp_traits.source == "fallback"


def test_vlm_cache_callback_lookup() -> None:
    called: list[tuple[str, str]] = []

    def _lookup(app_id: str, layout_sig: str) -> WindowTraits | None:
        called.append((app_id, layout_sig))
        if app_id == "figma.exe" and layout_sig == "canvas":
            return WindowTraits(
                role_hint=WindowRole.PRIMARY,
                shape=ContentShape.MULTIPANE,
                interaction=InteractionMode.TYPING,
                privacy=PrivacyLevel.NORMAL,
                confidence=0.91,
                source="vlm",
            )
        return None

    classifier = WindowClassifier(vlm_cache_lookup=_lookup)
    figma = _make_window(50, "Figma.exe", "Chrome_WidgetWin_1", "Design")
    traits = classifier.classify(figma, layout_sig="canvas")
    assert called == [("figma.exe", "canvas")]
    assert traits.role_hint is WindowRole.PRIMARY
    assert traits.source == "cache"


def test_classifier_satisfies_pipeline_slot() -> None:
    pipeline = ArrangePipeline(classifier=WindowClassifier())
    req = pipeline.build_request(
        [
            _make_window(1, "Antigravity.exe", "Chrome_WidgetWin_1", "Editor"),
            _make_window(2, "WeChat.exe", "WeChatMainWndForPC", "微信"),
        ],
        work_area=_MONITOR.work_area,
    )
    assert len(req.windows) == 2
    assert req.windows[0].role is WindowRole.PRIMARY
    assert req.windows[1].role is WindowRole.AMBIENT


# ---------------------------------------------------------------------------
# §7 角色修正规则
# ---------------------------------------------------------------------------


def _traits(
    role: WindowRole,
    shape: ContentShape = ContentShape.DOCUMENT,
    interaction: InteractionMode = InteractionMode.READING,
) -> WindowTraits:
    return WindowTraits(
        role_hint=role,
        shape=shape,
        interaction=interaction,
        privacy=PrivacyLevel.NORMAL,
        confidence=0.9,
        source="rule",
    )


def test_refine_roles_focus_duration_threshold_9_9s_vs_10_0s() -> None:
    traits_map = {
        1: _traits(WindowRole.PRIMARY, ContentShape.MULTIPANE, InteractionMode.TYPING),
        2: _traits(WindowRole.COMPANION, ContentShape.TEXT_STREAM, InteractionMode.TYPING),
        3: _traits(WindowRole.REFERENCE, ContentShape.DOCUMENT, InteractionMode.READING),
    }

    # 前台停留 9.9s：不切换主角，保留上一个 PRIMARY (hwnd=1)
    under = refine_roles(
        traits_map,
        foreground_hwnd=3,
        foreground_duration_s=9.9,
        previous_primary_hwnd=1,
    )
    assert under[1] is WindowRole.PRIMARY
    assert under[3] is WindowRole.REFERENCE

    # 前台停留 10.0s：切换主角到 hwnd=3，原主角 hwnd=1 降级为 COMPANION，且仅一个 PRIMARY
    reached = refine_roles(
        traits_map,
        foreground_hwnd=3,
        foreground_duration_s=10.0,
        previous_primary_hwnd=1,
    )
    assert reached[3] is WindowRole.PRIMARY
    assert reached[1] is WindowRole.COMPANION
    assert sum(1 for role in reached.values() if role is WindowRole.PRIMARY) == 1


def test_refine_roles_ambient_foreground_preserves_previous_primary() -> None:
    traits_map = {
        1: _traits(WindowRole.PRIMARY, ContentShape.MULTIPANE, InteractionMode.TYPING),
        2: _traits(WindowRole.AMBIENT, ContentShape.FIXED, InteractionMode.GLANCING),
        3: _traits(WindowRole.REFERENCE, ContentShape.DOCUMENT, InteractionMode.READING),
    }

    # 切去回微信（AMBIENT）即使超过 10s，主角仍保留上一个 PRIMARY (hwnd=1)
    roles = refine_roles(
        traits_map,
        foreground_hwnd=2,
        foreground_duration_s=25.0,
        previous_primary_hwnd=1,
    )
    assert roles[1] is WindowRole.PRIMARY
    assert roles[2] is WindowRole.AMBIENT
    assert sum(1 for role in roles.values() if role is WindowRole.PRIMARY) == 1


def test_refine_roles_media_promoted_when_no_typing_window() -> None:
    # 无任何 TYPING 窗口时，前台视频页（MEDIA）直接升为 PRIMARY
    no_typing_map = {
        10: _traits(WindowRole.REFERENCE, ContentShape.MEDIA, InteractionMode.GLANCING),
        11: _traits(WindowRole.AMBIENT, ContentShape.FIXED, InteractionMode.GLANCING),
    }
    promoted = refine_roles(
        no_typing_map,
        foreground_hwnd=10,
        foreground_duration_s=1.0,
    )
    assert promoted[10] is WindowRole.PRIMARY
    assert promoted[11] is WindowRole.AMBIENT

    # 存在 TYPING 窗口时，视频页不因无输入规则直接升主角（未满 10s 仍保持 REFERENCE）
    with_typing_map = {
        10: _traits(WindowRole.REFERENCE, ContentShape.MEDIA, InteractionMode.GLANCING),
        12: _traits(WindowRole.PRIMARY, ContentShape.MULTIPANE, InteractionMode.TYPING),
    }
    kept = refine_roles(
        with_typing_map,
        foreground_hwnd=10,
        foreground_duration_s=2.0,
        previous_primary_hwnd=12,
    )
    assert kept[10] is WindowRole.REFERENCE
    assert kept[12] is WindowRole.PRIMARY


# ---------------------------------------------------------------------------
# §7 初始权重公式
# ---------------------------------------------------------------------------


def test_compute_weight_formula_and_clamping() -> None:
    assert compute_weight(WindowRole.PRIMARY, 0.0, 0.0) == pytest.approx(0.5)
    assert compute_weight(WindowRole.COMPANION, 0.0, 0.0) == pytest.approx(0.35)
    assert compute_weight(WindowRole.REFERENCE, 0.0, 0.0) == pytest.approx(0.225)
    assert compute_weight(WindowRole.AMBIENT, 0.0, 0.0) == pytest.approx(0.1)
    assert compute_weight(WindowRole.EXCLUDED, 0.0, 0.0) == pytest.approx(0.0)

    assert compute_weight(WindowRole.PRIMARY, 1.0, 1.0) == pytest.approx(1.0)
    assert compute_weight(WindowRole.COMPANION, 0.5, 0.5) == pytest.approx(0.6)

    # 越界输入被夹在 [0.0, 1.0]
    assert compute_weight(WindowRole.PRIMARY, 2.0, 2.0) == 1.0
    assert compute_weight(WindowRole.EXCLUDED, -1.0, -1.0) == 0.0
