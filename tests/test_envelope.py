"""wm.envelope、store envelopes 表与 tier_probe 档位导出的单元测试。"""

from __future__ import annotations

import threading
from typing import Any

import pytest

from wm.arrange.pipeline import ArrangePipeline
from wm.envelope import (
    EnvelopeProvider,
    browser_envelope,
    estimated_envelope,
    is_envelope_stale,
    make_app_id,
    terminal_envelope,
)
from wm.layout import LayoutSignature
from wm.prober import ProbeCandidate, ProbeResult
from wm.sites import (
    ALL_RULES,
    BILIBILI,
    BILIBILI_VIDEO,
    GITHUB,
    UNKNOWN,
    WEIBO,
    XIAOHONGSHU,
    YOUTUBE,
    YOUTUBE_WATCH,
    SiteKind,
    SiteRule,
    X,
)
from wm.store import ProfileStore
from wm.tier_probe import (
    TierConfig,
    TierProber,
    build_envelope_from_probe,
    scale_px,
    terminal_width,
)
from wm.types import (
    EnvelopeSource,
    HeightRule,
    MonitorInfo,
    Rect,
    SizeEnvelope,
    SizeTier,
    WindowInfo,
)

WORK = Rect(0, 0, 2560, 1392)
_DEFAULT_RECT = Rect(100, 100, 1200, 800)
NOW = 1_750_000_000.0


def _make_win(
    *,
    hwnd: int = 0x100,
    process_name: str = "demo.exe",
    class_name: str = "DemoWnd",
    title: str = "Demo",
    rect: Rect = _DEFAULT_RECT,
    dpi: int = 96,
    work_area: Rect = WORK,
    min_size: tuple[int, int] | None = None,
) -> WindowInfo:
    return WindowInfo(
        hwnd=hwnd,
        process_name=process_name,
        class_name=class_name,
        title=title,
        rect=rect,
        monitor=MonitorInfo(
            handle=1,
            work_area=work_area,
            dpi=dpi,
            resolution=(2560, 1440),
        ),
        min_size=min_size,
    )


# ---------------------------------------------------------------------------
# 1. ProfileStore.envelopes 表 CRUD 与 JSON 往返
# ---------------------------------------------------------------------------


def test_store_envelope_crud_and_json_roundtrip() -> None:
    """验证 envelopes 表的保存、读取、覆盖更新、列表排序、删除与可空字段往返。"""
    with ProfileStore(":memory:") as store:
        assert store.get_envelope("claude.exe") is None
        assert store.list_envelopes() == []
        assert store.delete_envelope("claude.exe") is False

        env_claude = SizeEnvelope(
            app_id="claude.exe",
            tiers=(
                SizeTier(width=1316, min_height=480, max_height=1392, label="3栏", quality=0.8),
                SizeTier(
                    width=1600, min_height=480, max_height=1392, label="saturation", quality=1.0
                ),
            ),
            height_rule=HeightRule.ASPECT,
            source=EnvelopeSource.MEASURED,
            min_size=(1316, 480),
            saturation_width=1600,
            aspect_ratio=1.52,
            dpi=96,
            updated_at=NOW,
        )
        env_tool = SizeEnvelope(
            app_id="antigravity.exe",
            tiers=(SizeTier(width=1280, min_height=600, max_height=1392, label="min"),),
            height_rule=HeightRule.FREE,
            source=EnvelopeSource.MEASURED,
            min_size=(1280, 600),
            saturation_width=None,
            aspect_ratio=None,
            dpi=120,
            updated_at=NOW - 100.0,
        )

        store.save_envelope(env_claude)
        store.save_envelope(env_tool)

        assert store.get_envelope("claude.exe") == env_claude
        assert store.get_envelope("antigravity.exe") == env_tool
        # list_envelopes 按 app_id 升序
        listed = store.list_envelopes()
        assert [item.app_id for item in listed] == ["antigravity.exe", "claude.exe"]

        # 同 app_id 覆盖更新
        env_claude_v2 = SizeEnvelope(
            app_id="claude.exe",
            tiers=(
                SizeTier(width=1360, min_height=500, max_height=1392, label="3栏", quality=1.0),
            ),
            height_rule=HeightRule.ASPECT,
            source=EnvelopeSource.MEASURED,
            min_size=(1360, 500),
            saturation_width=1360,
            aspect_ratio=1.6,
            dpi=120,
            updated_at=NOW + 60.0,
        )
        store.save_envelope(env_claude_v2)
        assert store.get_envelope("claude.exe") == env_claude_v2
        assert len(store.list_envelopes()) == 2

        # 删除存在返回 True，再次删除返回 False
        assert store.delete_envelope("claude.exe") is True
        assert store.get_envelope("claude.exe") is None
        assert store.delete_envelope("claude.exe") is False
        assert len(store.list_envelopes()) == 1


# ---------------------------------------------------------------------------
# 2. 30 天 / DPI 过期失效与缓存优先级
# ---------------------------------------------------------------------------


def test_is_envelope_stale_age_and_dpi() -> None:
    """验证 30 天边界与 DPI 一致性校验。"""
    env = SizeEnvelope(
        app_id="claude.exe",
        tiers=(SizeTier(width=1316, min_height=480, max_height=1392),),
        height_rule=HeightRule.ASPECT,
        source=EnvelopeSource.MEASURED,
        dpi=96,
        updated_at=NOW,
    )

    assert is_envelope_stale(env, current_dpi=96, now=NOW) is False
    # 恰好 30 天整（<= 30 天）仍有效
    assert is_envelope_stale(env, current_dpi=96, now=NOW + 30 * 86400) is False
    # 超过 30 天 1 秒即作废
    assert is_envelope_stale(env, current_dpi=96, now=NOW + 30 * 86400 + 1) is True
    # DPI 变化立即作废
    assert is_envelope_stale(env, current_dpi=120, now=NOW) is True


def test_provider_cache_hit_and_stale_fallback() -> None:
    """命中有效缓存直接返回 MEASURED；过期或 DPI 不一致时降级到规则/兜底。"""
    with ProfileStore(":memory:") as store:
        win = _make_win(process_name="Claude.exe", rect=Rect(0, 0, 1500, 900), dpi=96)
        measured = SizeEnvelope(
            app_id="claude.exe",
            tiers=(
                SizeTier(width=1316, min_height=480, max_height=1392, label="3栏", quality=0.8),
                SizeTier(width=1600, min_height=480, max_height=1392, label="sat", quality=1.0),
            ),
            height_rule=HeightRule.ASPECT,
            source=EnvelopeSource.MEASURED,
            min_size=(1316, 480),
            saturation_width=1600,
            aspect_ratio=1.5,
            dpi=96,
            updated_at=NOW,
        )
        store.save_envelope(measured)
        provider = EnvelopeProvider(store)

        # 未过期且 DPI 一致 -> 直接命中缓存
        got = provider.get_envelope(win, now=NOW + 5 * 86400)
        assert got == measured
        assert got.source is EnvelopeSource.MEASURED

        # 超过 30 天 -> 降级为 ESTIMATED
        stale_got = provider.get_envelope(win, now=NOW + 31 * 86400)
        assert stale_got.source is EnvelopeSource.ESTIMATED
        assert stale_got.tiers[-1].width == 1500  # 最后一档是当前尺寸

        # DPI 变化 -> 降级为 ESTIMATED
        win_hidpi = _make_win(process_name="Claude.exe", rect=Rect(0, 0, 1500, 900), dpi=144)
        dpi_got = provider.get_envelope(win_hidpi, now=NOW)
        assert dpi_got.source is EnvelopeSource.ESTIMATED
        assert dpi_got.dpi == 144


# ---------------------------------------------------------------------------
# 3. 9 个内置浏览器站点（含 B 站 / YouTube 视频页 BOUND）
# ---------------------------------------------------------------------------

_SITE_CASES: list[tuple[SiteRule, str | None, str, int]] = [
    (
        BILIBILI_VIDEO,
        "https://www.bilibili.com/video/BV1xx411c7mD",
        "某视频_哔哩哔哩_bilibili - Microsoft Edge",
        3,
    ),
    (
        YOUTUBE_WATCH,
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        "Video - YouTube - Microsoft Edge",
        3,
    ),
    (
        BILIBILI,
        "https://www.bilibili.com/",
        "哔哩哔哩 (゜-゜)つロ 干杯~-bilibili - Microsoft Edge",
        3,
    ),
    (YOUTUBE, "https://www.youtube.com/", "YouTube - Microsoft Edge", 3),
    (
        XIAOHONGSHU,
        "https://www.xiaohongshu.com/explore",
        "小红书 - 你的生活兴趣社区 - Microsoft Edge",
        3,
    ),
    (X, "https://x.com/home", "主页 / X - Microsoft Edge", 3),
    (WEIBO, "https://weibo.com/", "微博 – 随时随地发现新鲜事 - Microsoft Edge", 2),
    (GITHUB, "https://github.com/python/cpython", "python/cpython: Python - Microsoft Edge", 2),
    (UNKNOWN, "https://example.com/", "Example Domain - Microsoft Edge", 3),
]


def test_all_9_builtin_sites_covered() -> None:
    """确认测试覆盖了 wm.sites.ALL_RULES 中的全部 9 个内置站点规则。"""
    assert len(ALL_RULES) == 9
    assert {rule.site_id for rule, _, _, _ in _SITE_CASES} == {r.site_id for r in ALL_RULES}


@pytest.mark.parametrize(("rule", "url", "title", "expected_tiers"), _SITE_CASES)
def test_browser_envelope_for_each_builtin_site(
    rule: SiteRule,
    url: str | None,
    title: str,
    expected_tiers: int,
) -> None:
    """验证 9 个内置站点的档位宽度、外壳偏移、饱和宽度与视频页 BOUND 高度规则。"""
    extra = (4, 92)
    win = _make_win(process_name="msedge.exe", class_name="Chrome_WidgetWin_1", title=title, dpi=96)
    provider = EnvelopeProvider(chrome_size_fn=lambda _w: extra)
    env = provider.get_envelope(win, url=url, now=NOW)

    assert env.source is EnvelopeSource.PRESET
    assert len(env.tiers) == expected_tiers
    # 档位宽度严格升序
    widths = [t.width for t in env.tiers]
    assert widths == sorted(set(widths))
    assert widths[0] == rule.compact_width + extra[0]
    assert widths[-1] == rule.saturation_width + extra[0]
    assert env.saturation_width == widths[-1]

    if rule.kind is SiteKind.VIDEO:
        assert env.height_rule is HeightRule.BOUND
        for tier, vw in zip(
            env.tiers,
            (rule.compact_width, rule.viewport_width, rule.saturation_width),
            strict=True,
        ):
            vh = rule.viewport_height(vw, WORK.height - extra[1])
            assert vh is not None
            expected_h = vh + extra[1]
            assert tier.min_height == expected_h
            assert tier.max_height == expected_h
    else:
        assert env.height_rule is HeightRule.FREE
        for tier in env.tiers:
            assert tier.min_height == 480
            assert tier.max_height == WORK.height


def test_browser_envelope_dpi_scaling() -> None:
    """高 DPI 下浏览器视口宽度与默认外壳偏移按 DPI 缩放。"""
    win = _make_win(
        process_name="chrome.exe",
        title="某视频_哔哩哔哩_bilibili - Google Chrome",
        dpi=144,
        work_area=Rect(0, 0, 3840, 2100),
    )
    env = browser_envelope(win, now=NOW)
    assert env.height_rule is HeightRule.BOUND
    assert env.app_id == "chrome.exe:bilibili-video"
    # 默认外壳 extra_w = 2，144 DPI 缩放 1.5 倍
    assert env.tiers[0].width == scale_px(BILIBILI_VIDEO.compact_width, 144) + 2
    assert env.tiers[1].width == scale_px(BILIBILI_VIDEO.viewport_width, 144) + 2
    assert env.tiers[2].width == scale_px(BILIBILI_VIDEO.saturation_width, 144) + 2


# ---------------------------------------------------------------------------
# 4. 终端 120 / 140 列 PRESET 包络
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("dpi", [96, 120, 144])
def test_terminal_envelope_120_and_140_cols_min_40_rows(dpi: int) -> None:
    """验证终端生成 120 列 -> 140 列两档 PRESET 包络，且最小高度 >= 40 行。"""
    win = _make_win(
        process_name="WindowsTerminal.exe",
        class_name="CASCADIA_HOSTING_WINDOW_CLASS",
        title="Claude Code",
        dpi=dpi,
        work_area=Rect(0, 0, 2560, 1392),
    )
    provider = EnvelopeProvider()
    env = provider.get_envelope(win, now=NOW)

    assert env.source is EnvelopeSource.PRESET
    assert env.height_rule is HeightRule.FREE
    assert len(env.tiers) == 2
    assert env.tiers[0].width == terminal_width(dpi, 120)
    assert env.tiers[0].label == "120列"
    assert env.tiers[1].width == terminal_width(dpi, 140)
    assert env.tiers[1].label == "140列"
    assert env.saturation_width == env.tiers[1].width

    expected_min_h = scale_px(40 * 19.5 + 70, dpi)
    assert env.tiers[0].min_height >= expected_min_h
    assert env.tiers[1].min_height >= expected_min_h
    assert env.min_size[0] == env.tiers[0].width
    assert env.min_size[1] >= expected_min_h


def test_terminal_envelope_respects_window_min_size() -> None:
    """当系统声明的 min_size 大于公式估算值时，终端包络尊重 min_size。"""
    win = _make_win(
        process_name="WindowsTerminal.exe",
        class_name="CASCADIA_HOSTING_WINDOW_CLASS",
        dpi=96,
        min_size=(1300, 950),
    )
    env = terminal_envelope(win, now=NOW)
    assert env.tiers[0].width == 1300
    assert env.tiers[0].min_height == 950
    assert env.min_size == (1300, 950)


# ---------------------------------------------------------------------------
# 5. 未知应用 ESTIMATED 兜底与 ArrangePipeline 槽位兼容
# ---------------------------------------------------------------------------


def test_estimated_envelope_fallback_and_min_size() -> None:
    """未知应用生成带可缩小阶梯的 ESTIMATED 包络，并尊重 min_size。"""
    win = _make_win(
        process_name="MyCustomApp.exe",
        rect=Rect(50, 60, 1080, 720),
        min_size=(400, 300),
    )
    provider = EnvelopeProvider()
    env = provider.get_envelope(win, now=NOW)

    assert env.app_id == "mycustomapp.exe"
    assert env.source is EnvelopeSource.ESTIMATED
    assert env.height_rule is HeightRule.FREE
    # 可缩小阶梯：800 / 1000 为备选档，最后一档是当前尺寸（质量最高）
    assert [t.width for t in env.tiers] == [800, 1000, 1080]
    assert env.tiers[-1].min_height == 720
    assert env.tiers[-1].max_height == 720
    assert env.tiers[-1].quality == 1.0
    assert all(t.quality < 1.0 for t in env.tiers[:-1])
    assert env.tiers[0].min_height == round(800 / 1.5)
    assert env.saturation_width == 1080

    # 当前矩形比 min_size 还小时，提升到 min_size
    tiny_win = _make_win(
        process_name="TinyApp.exe",
        rect=Rect(0, 0, 200, 150),
        min_size=(500, 400),
    )
    tiny_env = estimated_envelope(tiny_win, now=NOW)
    assert tiny_env.tiers[0].width == 500
    assert tiny_env.tiers[0].min_height == 400
    assert tiny_env.tiers[0].max_height == 400
    assert tiny_env.min_size == (500, 400)


def test_envelope_provider_works_with_arrange_pipeline() -> None:
    """EnvelopeProvider 可直接作为 EnvelopeProviderSlot 注入 ArrangePipeline。"""
    win = _make_win(
        process_name="WindowsTerminal.exe",
        class_name="CASCADIA_HOSTING_WINDOW_CLASS",
        title="Codex",
    )
    pipeline = ArrangePipeline(envelope_provider=EnvelopeProvider())
    req = pipeline.build_request([win], WORK)
    assert len(req.windows) == 1
    assert req.windows[0].envelope.source is EnvelopeSource.PRESET
    assert req.windows[0].envelope.tiers[0].width == terminal_width(96, 120)


def test_make_app_id_handles_empty_process_name() -> None:
    win = _make_win(hwnd=0x77, process_name="   ")
    assert make_app_id(win) == f"hwnd:{0x77}"


# ---------------------------------------------------------------------------
# 6. tier_probe.build_envelope_from_probe 档位导出与闭环
# ---------------------------------------------------------------------------


def test_build_envelope_from_tier_prober_run_and_roundtrip_store() -> None:
    """从 TierProber 真实扫描记录构建 MEASURED 包络，存入 ProfileStore 后可被 Provider 命中。"""

    class FakeBackend:
        def __init__(self) -> None:
            self.rect: Rect | None = None

        def save_state(self, win: WindowInfo) -> None:
            self.rect = win.rect

        def restore_state(self) -> None:
            pass

        def is_minimized(self, hwnd: int) -> bool:
            return False

        def set_rect(self, hwnd: int, rect: Rect) -> Rect:
            self.rect = rect
            return rect

        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            assert self.rect is not None
            return self.rect.width

        def read_uia(self, hwnd: int, timeout_s: float) -> Any:
            return None

        def viewport_rect(self, hwnd: int) -> Rect | None:
            return None

        def read_url(self, hwnd: int, timeout_s: float) -> str | None:
            return None

    def analyze(image: Any, dpi: int) -> LayoutSignature:
        w = int(image)
        # >=1300 三栏，1300..1600 内容随宽度增长，>1600 内容宽度饱和在 1500
        if w >= 1300:
            content_w = min(w - 100, 1500)
            return LayoutSignature(w, (240, 560), 3, 0, content_w)
        return LayoutSignature(w, (240,), 2, 0, min(w - 80, 900))

    win = _make_win(
        process_name="claude.exe",
        class_name="Chrome_WidgetWin_1",
        title="Claude",
        rect=Rect(100, 100, 1920, 1000),
    )
    prober = TierProber(backend=FakeBackend(), config=TierConfig(), analyze=analyze)
    probe_result = prober.run(win, threading.Event())
    assert probe_result.status == "ok"
    assert probe_result.best_rect is not None

    envelope = build_envelope_from_probe(win, probe_result, now=NOW)
    assert envelope.app_id == "claude.exe"
    assert envelope.source is EnvelopeSource.MEASURED
    assert envelope.height_rule is HeightRule.ASPECT
    assert envelope.tiers[0].width == probe_result.best_rect.width
    assert envelope.tiers[0].label == "3栏"
    assert envelope.saturation_width is not None
    assert envelope.saturation_width >= envelope.tiers[0].width
    # 饱和宽度应识别到 1600 附近，而非无脑拉到 1920
    assert envelope.saturation_width <= 1650

    with ProfileStore(":memory:") as store:
        store.save_envelope(envelope)
        provider = EnvelopeProvider(store)
        got = provider.get_envelope(win, now=NOW + 60.0)
        assert got == envelope


def test_build_envelope_from_probe_fixed_height_and_intermediate_tiers() -> None:
    """验证固定高度探测导出 HeightRule.FIXED，且中间布局变化点被保留为档位。"""
    win = _make_win(
        process_name="tool.exe",
        class_name="ToolWnd",
        rect=Rect(0, 0, 1600, 720),
    )
    result = ProbeResult(
        profile=None,
        original_rect=win.rect,
        best_rect=Rect(0, 0, 1000, 700),
        candidates=[
            ProbeCandidate(
                phase="height",
                requested=Rect(0, 0, 1600, 700),
                actual=Rect(0, 0, 1600, 700),
                score=0.0,
                breakdown={},
                elapsed_ms=10.0,
            ),
            ProbeCandidate(
                phase="start",
                requested=Rect(0, 0, 1600, 700),
                actual=Rect(0, 0, 1600, 700),
                score=0.0,
                breakdown={"panes": 3.0, "columns": 4.0, "content_width": 1520.0},
                elapsed_ms=10.0,
            ),
            ProbeCandidate(
                phase="scan",
                requested=Rect(0, 0, 1280, 700),
                actual=Rect(0, 0, 1280, 700),
                score=0.0,
                breakdown={
                    "panes": 2.0,
                    "columns": 3.0,
                    "content_width": 1220.0,
                    "same_layout": 1.0,
                },
                elapsed_ms=10.0,
            ),
            ProbeCandidate(
                phase="scan",
                requested=Rect(0, 0, 1000, 700),
                actual=Rect(0, 0, 1000, 700),
                score=0.0,
                breakdown={
                    "panes": 2.0,
                    "columns": 2.0,
                    "content_width": 940.0,
                    "same_layout": 1.0,
                },
                elapsed_ms=10.0,
            ),
            ProbeCandidate(
                phase="scan",
                requested=Rect(0, 0, 1440, 700),
                actual=Rect(0, 0, 1440, 700),
                score=0.0,
                breakdown={
                    "panes": 3.0,
                    "columns": 4.0,
                    "content_width": 1380.0,
                    "same_layout": 1.0,
                },
                elapsed_ms=10.0,
            ),
        ],
    )
    env = build_envelope_from_probe(win, result, now=NOW)
    assert env.height_rule is HeightRule.FIXED
    assert env.source is EnvelopeSource.MEASURED
    widths = [t.width for t in env.tiers]
    assert widths[0] == 1000
    assert 1440 in widths  # panes 2->3 变化点被保留
    assert widths[-1] == 1600
    for tier in env.tiers:
        assert tier.min_height == 700
        assert tier.max_height == 700


def test_estimated_envelope_ladder_respects_system_min_width() -> None:
    """备选缩小档不低于窗口自身最小宽度；本身已很窄时只有当前一档。"""
    win = _make_win(process_name="A.exe", rect=Rect(0, 0, 1500, 900), min_size=(900, 500))
    env = estimated_envelope(win, now=NOW)
    assert [t.width for t in env.tiers] == [1000, 1280, 1500]
    assert env.min_size[0] == 1000

    narrow = _make_win(process_name="B.exe", rect=Rect(0, 0, 700, 600))
    env2 = estimated_envelope(narrow, now=NOW)
    assert [t.width for t in env2.tiers] == [700]
