"""浏览器站点预设表（纯逻辑，不碰任何 Windows API）。

为什么浏览器不走“扫描断点”的通用探测：网页布局由站点 CSS 决定，逐个宽度缩放窗口再
读 UIA 又慢又不稳定；而主流站点的断点是公开、稳定的。研究报告（2026-12-05 实测）给出了
每个站点三个关键宽度（都是 100% 缩放、即 96 dpi 下的**网页视口**宽度，不含浏览器外壳）：

- ``compact_width``：仍保持“正常布局”的最窄档（再窄就会塌成手机布局或丢侧栏）；
- ``viewport_width``：默认档，日常推荐的视口宽度；
- ``saturation_width``：饱和宽度，再宽只会让两侧空白变多，内容不再变多。

高度按内容类型决定：信息流、图文网格、代码页都是纵向滚动，用满工作区高度最划算；
视频页的播放器高度跟宽度绑定（16:9 播放器 + 标题/简介），所以按实测点插值算出高度。

调用方负责把物理像素换算成 96 dpi 的逻辑像素（或者用 ``scale`` 反向换算表里的值）。
"""

from __future__ import annotations

import math
import re
from dataclasses import dataclass
from enum import Enum
from urllib.parse import urlsplit

from wm.browser import is_browser

# 视频页高度的下限（96 dpi 视口像素）：再矮播放器和标题就挤在一起，没法看
_MIN_VIDEO_HEIGHT = 480


class SiteKind(Enum):
    """站点内容类型，决定高度策略。"""

    TEXT_FEED = "text_feed"  # 文字信息流（X、微博）
    MEDIA_GRID = "media_grid"  # 图片/视频卡片网格（B 站首页、YouTube 首页、小红书）
    VIDEO = "video"  # 视频播放页，高度随宽度变化
    CODE = "code"  # 代码托管（GitHub）
    UNKNOWN = "unknown"  # 未收录的站点，用通用档位


@dataclass(frozen=True)
class SiteRule:
    """单个站点的尺寸预设。所有宽高都是 96 dpi 下的网页视口像素。

    Attributes:
        site_id: 稳定的站点标识，会写进缓存键（``ProfileKey.title_rule``），不要随意改名。
        kind: 内容类型。
        compact_width: 保持正常布局的最窄视口宽度。
        viewport_width: 默认推荐的视口宽度。
        saturation_width: 饱和宽度，超过后只增加两侧空白。
        height_points: 仅视频页使用：实测的 ``(视口宽, 视口高)`` 点，按宽度升序。
    """

    site_id: str
    kind: SiteKind
    compact_width: int
    viewport_width: int
    saturation_width: int
    height_points: tuple[tuple[int, int], ...] = ()

    def viewport_height(self, viewport_width: int, work_height: int) -> int | None:
        """根据视口宽度给出视口高度。

        Args:
            viewport_width: 打算使用的视口宽度（96 dpi 像素）。
            work_height: 视口最多能用的高度（96 dpi 像素，通常是工作区高度减去浏览器外壳）。

        Returns:
            视频页返回与宽度绑定的高度（线性插值，超出实测范围时线性外推，再夹到
            ``[480, work_height]``）；其他类型返回 ``None``，表示“用满工作区高度”，
            因为滚动类内容越高一屏看到的越多，没有“刚好装下”的高度。
        """
        if self.kind is not SiteKind.VIDEO or not self.height_points:
            return None
        height = _interpolate(self.height_points, viewport_width)
        # 先保证下限再受工作区约束：工作区比下限还矮时，以工作区为准（窗口不能超出屏幕）
        return min(max(round(height), _MIN_VIDEO_HEIGHT), work_height)


def _interpolate(points: tuple[tuple[int, int], ...], x: int) -> float:
    """分段线性插值；``x`` 落在实测范围外时，用最外侧那一段的斜率外推。"""
    if len(points) == 1:
        return float(points[0][1])
    # 找到 x 所在的区间；范围外就用第一段或最后一段
    for index in range(1, len(points)):
        if x <= points[index][0] or index == len(points) - 1:
            (x0, y0), (x1, y1) = points[index - 1], points[index]
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0)
    raise AssertionError("unreachable")  # 上面的循环在最后一段一定会 return


# ---------------------------------------------------------------------------
# 预设表（数值来自 2026-12-05 的研究报告，单位：96 dpi 视口像素）
# ---------------------------------------------------------------------------

BILIBILI_VIDEO = SiteRule(
    "bilibili-video",
    SiteKind.VIDEO,
    1400,
    1600,
    2270,
    height_points=((1200, 725), (1400, 837), (1600, 950), (1920, 1095)),
)
YOUTUBE_WATCH = SiteRule(
    "youtube-watch",
    SiteKind.VIDEO,
    1400,
    1600,
    2270,
    height_points=((1400, 656), (1600, 738), (1920, 868)),
)
BILIBILI = SiteRule("bilibili", SiteKind.MEDIA_GRID, 1120, 1440, 2260)
YOUTUBE = SiteRule("youtube", SiteKind.MEDIA_GRID, 1216, 1440, 2260)
XIAOHONGSHU = SiteRule("xiaohongshu", SiteKind.MEDIA_GRID, 1216, 1440, 1728)
X = SiteRule("x", SiteKind.TEXT_FEED, 720, 1100, 1265)
WEIBO = SiteRule("weibo", SiteKind.TEXT_FEED, 900, 1216, 1216)
GITHUB = SiteRule("github", SiteKind.CODE, 1012, 1312, 1312)
UNKNOWN = SiteRule("unknown", SiteKind.UNKNOWN, 1024, 1280, 1312)

ALL_RULES: tuple[SiteRule, ...] = (
    BILIBILI_VIDEO,
    YOUTUBE_WATCH,
    BILIBILI,
    YOUTUBE,
    XIAOHONGSHU,
    X,
    WEIBO,
    GITHUB,
    UNKNOWN,
)


# ---------------------------------------------------------------------------
# 窗口标题 -> 网页标题
# ---------------------------------------------------------------------------

# Edge 的 "Microsoft Edge" 中间可能夹着零宽空格（U+200B），所以空白部分写成 [\s​]*
_EDGE_SUFFIX = re.compile(r"\s+-\s+Microsoft[\s​]*Edge[\s​]*$", re.IGNORECASE)
# Chrome 在部分版本里会在末尾再挂一个用户资料名："<页面> - Google Chrome - <资料名>"
_CHROME_SUFFIX = re.compile(r"\s+-\s+Google Chrome(\s+-\s+[^-]*)?$", re.IGNORECASE)
# Edge 一个窗口开了多个标签页时，会在页面标题后加“和另外 N 个页面”，后面再接资料名
_MORE_PAGES = re.compile(r"\s+(和另外\s*\d+\s*个页面|and\s+\d+\s+more\s+pages?)(\s+-\s+.*)?$")
# 没有“和另外 N 个页面”时，资料名直接跟在页面标题后面。页面标题本身也常含 " - "，
# 所以只认常见的资料名，避免把 "视频 - YouTube" 里的 YouTube 当成资料名删掉
_EDGE_PROFILE = re.compile(
    r"\s+-\s+(个人|工作|Personal|Work|Default|InPrivate|\[InPrivate\]"
    r"|(配置文件|用户|Profile)\s*\d+)$",
    re.IGNORECASE,
)


def page_title(window_title: str) -> str:
    """从浏览器窗口标题里去掉浏览器名、资料名和“另外 N 个页面”，只留下网页标题。

    例：``"标题_哔哩哔哩_bilibili 和另外 3 个页面 - 个人 - Microsoft​ Edge"``
    -> ``"标题_哔哩哔哩_bilibili"``。不是浏览器标题时原样返回（只去掉首尾空白）。
    """
    title = window_title.strip()
    edge_match = _EDGE_SUFFIX.search(title)
    if edge_match is not None:
        title = title[: edge_match.start()]
        more_pages = _MORE_PAGES.search(title)
        if more_pages is not None:
            title = title[: more_pages.start()]
        else:
            title = _EDGE_PROFILE.sub("", title)
    else:
        chrome_match = _CHROME_SUFFIX.search(title)
        if chrome_match is not None:
            title = title[: chrome_match.start()]
    return title.strip()


# ---------------------------------------------------------------------------
# 匹配
# ---------------------------------------------------------------------------


def _host_matches(host: str, domain: str) -> bool:
    """``host`` 是 ``domain`` 本身或它的子域名（www.、m.、space. 等）时为真。"""
    return host == domain or host.endswith("." + domain)


def _match_url(url: str) -> SiteRule | None:
    """按地址匹配站点。地址无法解析出 http(s) 主机名时返回 ``None``（交给标题兜底）。"""
    try:
        parts = urlsplit(url.strip())
        host = parts.hostname  # urlsplit 会把主机名转成小写，并去掉端口和用户名
    except ValueError:
        return None
    if parts.scheme.lower() not in ("http", "https") or not host:
        return None
    path = parts.path

    # 顺序很重要：视频页规则必须排在同站点的网格规则前面
    if _host_matches(host, "bilibili.com") and path.startswith(("/video/", "/bangumi/play/")):
        return BILIBILI_VIDEO
    if (_host_matches(host, "youtube.com") and path.startswith("/watch")) or _host_matches(
        host, "youtu.be"
    ):
        return YOUTUBE_WATCH
    if _host_matches(host, "bilibili.com"):
        return BILIBILI
    if _host_matches(host, "youtube.com"):
        return YOUTUBE
    if _host_matches(host, "xiaohongshu.com"):
        return XIAOHONGSHU
    if _host_matches(host, "x.com") or _host_matches(host, "twitter.com"):
        return X
    if _host_matches(host, "weibo.com") or _host_matches(host, "weibo.cn"):
        return WEIBO
    if _host_matches(host, "github.com"):
        return GITHUB
    # 地址明确是一个未收录的网站：信任地址，不再用标题猜（标题里出现 "GitHub" 的新闻页不是 GitHub）
    return UNKNOWN


# GitHub 仓库页标题常常不带 "GitHub"（实测："Sprink1eT/adaptive-window-manager: 简介"），
# 但有固定格式："owner/repo: 简介"、"Issues · owner/repo"、"标题 · Pull Request #12 · owner/repo"
# 收紧（审核 S1）：只认 ASCII；owner 不能全是数字（排除 "12/05: 会议记录"）；
# "owner/repo: 简介" 要求 repo 至少 3 个字符且含字母（排除 "TCP/IP: 入门"）；
# "· owner/repo" 结尾的形式要求前面有 GitHub 固定的页面名（排除 "News · 24/7"）。
_GH_OWNER = r"(?![0-9]+/)[A-Za-z0-9][A-Za-z0-9-]*"
_GH_REPO = r"(?=[A-Za-z0-9._-]*[A-Za-z])[A-Za-z0-9._-]{3,}"
_GH_PAGES = (
    r"Issues|Issue #\d+|Pull requests|Pull Request #\d+|Actions|Commits|Releases"
    r"|Discussions|Branches|Tags|Settings|Insights"
)
_GITHUB_TITLE = re.compile(
    rf"^{_GH_OWNER}/{_GH_REPO}: |(?:^|· )(?:{_GH_PAGES})\b.*· {_GH_OWNER}/[A-Za-z0-9._-]+$",
    re.ASCII,
)


def _match_title(title: str) -> SiteRule:
    """按网页标题匹配站点。

    先查“结尾固定格式”的规则（最可靠），再查“包含关键词”的规则，避免例如
    “bilibili 搬运 - YouTube” 这种 YouTube 视频被关键词 bilibili 抢走。
    """
    lowered = title.casefold()
    # 1) 结尾固定格式
    if title.endswith("_哔哩哔哩_bilibili"):
        return BILIBILI_VIDEO
    if title == "YouTube" or title.endswith(" - YouTube"):
        # 标题区分不了 YouTube 播放页和首页，只能按网格处理；有地址时才能识别播放页
        return YOUTUBE
    if title == "X" or title.endswith(" / X"):
        return X
    # 2) 包含关键词
    if "哔哩哔哩" in title or "bilibili" in lowered:
        return BILIBILI
    if "小红书" in title:
        return XIAOHONGSHU
    if "微博" in title:
        return WEIBO
    if "GitHub" in title or _GITHUB_TITLE.search(title):
        return GITHUB
    return UNKNOWN


def match_site(url: str | None, title: str) -> SiteRule:
    """找出当前网页对应的站点预设。

    Args:
        url: 地址栏里的网址（可为 ``None``，例如 UIA 读取失败）。能解析出 http(s) 主机名时
            以地址为准，包括判为 ``UNKNOWN``；否则退回按标题匹配。
        title: 窗口标题或网页标题；内部会先调用 ``page_title`` 去掉浏览器后缀。

    Returns:
        匹配到的 ``SiteRule``；都不匹配时返回 ``UNKNOWN`` 预设。
    """
    if url:
        by_url = _match_url(url)
        if by_url is not None:
            return by_url
    return _match_title(page_title(title))


def site_title_rule(process_name: str, title: str) -> str | None:
    """为缓存键生成按站点区分的 ``title_rule``。

    只按标题判断（缓存查询要快，不能等 UIA 读地址栏）。浏览器且识别出站点时返回站点 id；
    未收录站点返回 ``None``，让所有未知网页共用同一条浏览器缓存；非浏览器进程返回 ``None``。
    """
    if not is_browser(process_name):
        return None
    rule = match_site(None, title)
    return None if rule.kind is SiteKind.UNKNOWN else rule.site_id


def scale(px: int, dpi: int) -> int:
    """把 96 dpi 下的像素换算到指定 DPI（四舍五入，0.5 向上取整）。"""
    return math.floor(px * dpi / 96 + 0.5)
