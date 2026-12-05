"""wm.sites 模块的单元测试（纯逻辑）。"""

from __future__ import annotations

import pytest

from wm.sites import (
    ALL_RULES,
    SiteKind,
    match_site,
    page_title,
    scale,
    site_title_rule,
)

ZWSP = "​"


@pytest.mark.parametrize(
    ("window_title", "expected"),
    [
        (
            f"视频标题_哔哩哔哩_bilibili 和另外 3 个页面 - 个人 - Microsoft{ZWSP} Edge",
            "视频标题_哔哩哔哩_bilibili",
        ),
        ("Some video - YouTube - Microsoft Edge", "Some video - YouTube"),
        ("Some video - YouTube - Personal - Microsoft Edge", "Some video - YouTube"),
        ("Home / X and 3 more pages - Personal - Microsoft Edge", "Home / X"),
        ("Home / X and 1 more page - Work - Microsoft Edge", "Home / X"),
        ("微博 - 随时随地发现新鲜事 - 个人 - Microsoft Edge", "微博 - 随时随地发现新鲜事"),
        ("GitHub - owner/repo: desc - Google Chrome", "GitHub - owner/repo: desc"),
        ("小红书 - 你的生活指南 - Google Chrome - 张三", "小红书 - 你的生活指南"),
        (
            "adaptive-window-manager - Visual Studio Code",
            "adaptive-window-manager - Visual Studio Code",
        ),
        ("  无后缀  ", "无后缀"),
    ],
)
def test_page_title_strips_browser_suffixes(window_title: str, expected: str) -> None:
    assert page_title(window_title) == expected


@pytest.mark.parametrize(
    ("url", "site_id"),
    [
        ("https://www.bilibili.com/video/BV1xx411c7mD", "bilibili-video"),
        ("https://www.bilibili.com/bangumi/play/ep123", "bilibili-video"),
        ("https://m.bilibili.com/video/BV1xx411c7mD?p=2", "bilibili-video"),
        ("https://www.bilibili.com/", "bilibili"),
        ("https://space.bilibili.com/12345", "bilibili"),
        ("https://www.youtube.com/watch?v=abc", "youtube-watch"),
        ("https://m.youtube.com/watch?v=abc", "youtube-watch"),
        ("https://youtu.be/abc", "youtube-watch"),
        ("https://www.youtube.com/", "youtube"),
        ("https://www.youtube.com/@channel/videos", "youtube"),
        ("https://www.xiaohongshu.com/explore", "xiaohongshu"),
        ("https://x.com/home", "x"),
        ("https://twitter.com/someone", "x"),
        ("https://weibo.com/u/1", "weibo"),
        ("https://m.weibo.cn/detail/1", "weibo"),
        ("https://github.com/owner/repo", "github"),
        ("HTTPS://GitHub.COM/owner/repo", "github"),
        ("https://example.com/", "unknown"),
        # 子串而非子域名，不能误判
        ("https://notbilibili.com/video/1", "unknown"),
        ("https://box.com/", "unknown"),
    ],
)
def test_match_site_by_url(url: str, site_id: str) -> None:
    assert match_site(url, "").site_id == site_id


def test_url_wins_over_title() -> None:
    # 地址是 GitHub，但标题像 B 站视频：以地址为准
    assert match_site("https://github.com/a/b", "x_哔哩哔哩_bilibili").site_id == "github"
    # 地址是未收录站点：同样以地址为准，不被标题里的 "GitHub" 带偏
    assert match_site("https://news.example.com/a", "GitHub 发布新功能").site_id == "unknown"
    # YouTube 播放页只能靠地址识别
    assert match_site("https://www.youtube.com/watch?v=1", "Video - YouTube").site_id == (
        "youtube-watch"
    )


@pytest.mark.parametrize("url", [None, "", "edge://newtab/", "about:blank", "not a url"])
def test_unusable_url_falls_back_to_title(url: str | None) -> None:
    assert match_site(url, "视频_哔哩哔哩_bilibili - Microsoft Edge").site_id == "bilibili-video"


@pytest.mark.parametrize(
    ("title", "site_id"),
    [
        ("【4K】某视频_哔哩哔哩_bilibili", "bilibili-video"),
        ("哔哩哔哩 (゜-゜)つロ 干杯~-bilibili", "bilibili"),
        ("某番剧-番剧-全集-高清独家在线观看-bilibili-哔哩哔哩", "bilibili"),
        ("YouTube", "youtube"),
        ("Cool video - YouTube", "youtube"),
        # 结尾格式优先于关键词：YouTube 视频标题里带 bilibili 也仍是 YouTube
        ("bilibili 搬运合集 - YouTube", "youtube"),
        ("小红书 - 你的生活指南", "xiaohongshu"),
        ("Home / X", "x"),
        ("微博 - 随时随地发现新鲜事", "weibo"),
        ("GitHub - owner/repo: desc", "github"),
        ("Fix bug · Issue #1 · owner/repo · GitHub", "github"),
        ("Example Domain", "unknown"),
        ("", "unknown"),
    ],
)
def test_match_site_by_title(title: str, site_id: str) -> None:
    assert match_site(None, title).site_id == site_id


def test_rule_table_widths_and_kinds() -> None:
    by_id = {rule.site_id: rule for rule in ALL_RULES}
    expected = {
        "bilibili-video": (SiteKind.VIDEO, 1400, 1600, 2270),
        "youtube-watch": (SiteKind.VIDEO, 1400, 1600, 2270),
        "bilibili": (SiteKind.MEDIA_GRID, 1120, 1440, 2260),
        "youtube": (SiteKind.MEDIA_GRID, 1216, 1440, 2260),
        "xiaohongshu": (SiteKind.MEDIA_GRID, 1216, 1440, 1728),
        "x": (SiteKind.TEXT_FEED, 720, 1100, 1265),
        "weibo": (SiteKind.TEXT_FEED, 900, 1216, 1216),
        "github": (SiteKind.CODE, 1012, 1312, 1312),
        "unknown": (SiteKind.UNKNOWN, 1024, 1280, 1312),
    }
    assert set(by_id) == set(expected)
    for site_id, (kind, compact, default, saturation) in expected.items():
        rule = by_id[site_id]
        assert (rule.kind, rule.compact_width, rule.viewport_width, rule.saturation_width) == (
            kind,
            compact,
            default,
            saturation,
        )
        assert rule.compact_width <= rule.viewport_width <= rule.saturation_width


def test_non_video_height_is_none() -> None:
    for rule in ALL_RULES:
        if rule.kind is not SiteKind.VIDEO:
            assert rule.viewport_height(rule.viewport_width, 1300) is None


def test_bilibili_video_height_interpolation() -> None:
    rule = match_site("https://www.bilibili.com/video/BV1", "")
    # 实测点原样返回
    assert rule.viewport_height(1200, 2000) == 725
    assert rule.viewport_height(1400, 2000) == 837
    assert rule.viewport_height(1600, 2000) == 950
    assert rule.viewport_height(1920, 2000) == 1095
    # 区间内线性插值：1500 在 1400(837) 与 1600(950) 中间
    assert rule.viewport_height(1500, 2000) == round((837 + 950) / 2)
    # 超出范围线性外推：用最后一段斜率 (1095-950)/320
    assert rule.viewport_height(2240, 2000) == round(1095 + 145 * 320 / 320)
    # 用第一段斜率向下外推，再夹到下限 480
    assert rule.viewport_height(1000, 2000) == round(725 - 112 * 200 / 200)
    assert rule.viewport_height(400, 2000) == 480
    # 受工作区高度限制
    assert rule.viewport_height(1920, 1000) == 1000
    # 工作区比下限还矮时以工作区为准
    assert rule.viewport_height(1600, 400) == 400


def test_youtube_watch_height() -> None:
    rule = match_site("https://www.youtube.com/watch?v=1", "")
    assert rule.viewport_height(1400, 2000) == 656
    assert rule.viewport_height(1600, 2000) == 738
    assert rule.viewport_height(1920, 2000) == 868
    assert rule.viewport_height(1760, 2000) == round((738 + 868) / 2)


@pytest.mark.parametrize(
    ("process_name", "title", "expected"),
    [
        ("msedge.exe", "视频_哔哩哔哩_bilibili - Microsoft Edge", "bilibili-video"),
        ("MSEDGE.EXE", "Home / X - Personal - Microsoft Edge", "x"),
        ("chrome.exe", "GitHub - a/b - Google Chrome", "github"),
        ("chrome.exe", "Example Domain - Google Chrome", None),
        ("notepad.exe", "视频_哔哩哔哩_bilibili - 记事本", None),
        ("firefox.exe", "Home / X — Mozilla Firefox", None),
    ],
)
def test_site_title_rule(process_name: str, title: str, expected: str | None) -> None:
    assert site_title_rule(process_name, title) == expected


@pytest.mark.parametrize(
    ("px", "dpi", "expected"),
    [
        (1440, 96, 1440),
        (1440, 120, 1800),
        (1440, 144, 2160),
        (88, 120, 110),
        (1, 144, 2),
        (3, 120, 4),
    ],
)
def test_scale(px: int, dpi: int, expected: int) -> None:
    assert scale(px, dpi) == expected


@pytest.mark.parametrize(
    "title",
    [
        "Sprink1eT/adaptive-window-manager: 内容感知 和另外 1 个页面 - 个人 - Microsoft Edge",
        "Pull requests · Sprink1eT/adaptive-window-manager - Microsoft Edge",
        "tier_probe · Pull Request #12 · Sprink1eT/adaptive-window-manager - Microsoft Edge",
    ],
)
def test_github_titles_without_brand(title: str) -> None:
    """实测：GitHub 仓库页标题不带 "GitHub"，按 owner/repo 格式识别。"""
    assert match_site(None, title).site_id == "github"


@pytest.mark.parametrize(
    "title",
    [
        "12/05: meeting notes",
        "TCP/IP: basics",
        "AI/大模型: 入门",
        "I/O",
        "km/h",
        "and/or",
        "Photos · 2026/12",
        "News · 24/7",
        "a/b testing: guide",
    ],
)
def test_ordinary_titles_are_not_github(title: str) -> None:
    """带斜杠的普通标题不能被当成 GitHub（审核 S1）。"""
    assert match_site(None, title).site_id != "github"


def test_bilibili_search_title_is_grid() -> None:
    assert (
        match_site(
            None, "ai 多鼠标-哔哩哔哩_bilibili 和另外 1 个页面 - 个人 - Microsoft Edge"
        ).site_id
        == "bilibili"
    )
