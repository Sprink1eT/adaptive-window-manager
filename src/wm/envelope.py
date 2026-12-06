"""尺寸包络（SizeEnvelope）提供者与过期校验（纯逻辑，不直接调用 Win32 API）。

将能力 A 的缓存、浏览器站点预设表与终端列数公式统一转换为多窗口求解器消费的
``SizeEnvelope``，按以下优先级依次查找：

1. 本地 SQLite ``envelopes`` 缓存（命中且未过期：距今 <= 30 天且 DPI 一致）；
2. 浏览器站点预设规则（结合 ``wm.sites`` 三档宽度与浏览器外壳偏移，视频页高度绑定）；
3. 终端列数公式（120 列 -> 140 列两档，最小高度 >= 40 行）；
4. 兜底估计包络（以窗口当前矩形构造单档 ``ESTIMATED``，不缩放只移动，尊重 ``min_size``）。
"""

from __future__ import annotations

import time
from collections.abc import Callable
from typing import Protocol

from wm.browser import chrome_size, is_browser
from wm.scorer import is_terminal
from wm.sites import SiteKind, match_site
from wm.tier_probe import aspect_height, harmonious_ratio, scale_px, terminal_width
from wm.types import (
    EnvelopeSource,
    HeightRule,
    SizeEnvelope,
    SizeTier,
    WindowInfo,
    WindowTraits,
)

DEFAULT_MAX_AGE_DAYS: float = 30.0
_SECONDS_PER_DAY: float = 86400.0
# 通用窗口的最小高度兜底（96 DPI，与 TierConfig.min_height_px 一致）
_DEFAULT_MIN_HEIGHT_96: int = 480
# 终端行高估算常量（96 DPI，与 wm.tier_probe.terminal_height 保持一致）
_TERMINAL_ROW_HEIGHT_96: float = 19.5
_TERMINAL_CHROME_HEIGHT_96: float = 70.0


class EnvelopeStore(Protocol):
    """尺寸包络持久化存储协议（由 ``wm.store.ProfileStore`` 实现）。"""

    def get_envelope(self, app_id: str) -> SizeEnvelope | None:
        """按应用标识读取已缓存的尺寸包络。"""
        ...


def make_app_id(win: WindowInfo, *, url: str | None = None) -> str:
    """根据窗口信息生成稳定的应用标识 ``app_id``。

    浏览器窗口会附加识别出的站点 ID（如 ``"msedge.exe:bilibili-video"``），确保不同站点
    缓存互不干扰；未收录站点与非浏览器进程使用规范化后的小写进程名；进程名为空时回退
    到句柄标识。
    """
    proc = win.process_name.strip().lower()
    if not proc:
        return f"hwnd:{win.hwnd}"
    if is_browser(proc):
        rule = match_site(url, win.title)
        if rule.kind is not SiteKind.UNKNOWN:
            return f"{proc}:{rule.site_id}"
    return proc


def is_envelope_stale(
    envelope: SizeEnvelope,
    current_dpi: int,
    now: float | None = None,
    max_age_days: float = DEFAULT_MAX_AGE_DAYS,
) -> bool:
    """判断已缓存的尺寸包络是否已过期或跨 DPI 失效。

    当满足以下任意条件时视为失效（返回 ``True``）：
    - 包络记录的 ``dpi`` 与当前显示器 ``current_dpi`` 不一致；
    - ``max_age_days < 0``；
    - ``updated_at`` 距当前时间超过 ``max_age_days`` 天（严格大于 30 天即作废）。

    Args:
        envelope: 待校验的尺寸包络。
        current_dpi: 窗口当前所在显示器的 DPI。
        now: 可选当前 Unix 时间戳（秒），单元测试可注入以保证确定性；默认取 ``time.time()``。
        max_age_days: 允许的最大缓存天数，默认 30 天。

    Returns:
        已过期或 DPI 不匹配时返回 ``True``，仍有效时返回 ``False``。
    """
    if envelope.dpi != current_dpi:
        return True
    if max_age_days < 0:
        return True
    current_time = time.time() if now is None else now
    age_seconds = current_time - envelope.updated_at
    return age_seconds > max_age_days * _SECONDS_PER_DAY


def _dedup_tiers_by_width(tiers: list[SizeTier]) -> tuple[SizeTier, ...]:
    """按宽度升序去重档位；宽度相同时保留后出现（通常质量更高）的档位。"""
    by_width: dict[int, SizeTier] = {}
    for tier in sorted(tiers, key=lambda item: item.width):
        by_width[tier.width] = tier
    return tuple(by_width[w] for w in sorted(by_width))


def browser_envelope(
    win: WindowInfo,
    *,
    url: str | None = None,
    chrome_extra: tuple[int, int] | None = None,
    now: float | None = None,
) -> SizeEnvelope:
    """根据 ``wm.sites`` 站点规则与浏览器外壳偏移生成浏览器 ``PRESET`` 包络。

    使用站点的 ``compact / viewport / saturation`` 三档视口宽度加上浏览器外壳宽度构造档位；
    当站点的 ``viewport_width == saturation_width``（如微博、GitHub）时自动去重，保持档位
    宽度严格递增。视频播放页设为 ``HeightRule.BOUND``，高度按站点实测插值点绑定。
    """
    dpi = win.monitor.dpi
    scale = max(dpi, 1) / 96.0
    work_h = win.monitor.work_area.height
    extra_w, extra_h = (
        chrome_extra if chrome_extra is not None else chrome_size(win.rect, None, dpi)
    )
    sys_min_w, sys_min_h = win.min_size if win.min_size is not None else (0, 0)
    base_min_h = max(scale_px(_DEFAULT_MIN_HEIGHT_96, dpi), sys_min_h)
    if work_h > 0:
        base_min_h = min(base_min_h, work_h)

    rule = match_site(url, win.title)
    is_video = rule.kind is SiteKind.VIDEO
    height_rule = HeightRule.BOUND if is_video else HeightRule.FREE
    work_h_96 = round(max(1, work_h - extra_h) / scale) if work_h > 0 else 10**6

    raw_specs: tuple[tuple[str, int, float], ...] = (
        ("compact", rule.compact_width, 0.6),
        ("viewport", rule.viewport_width, 0.85),
        ("saturation", rule.saturation_width, 1.0),
    )

    tiers: list[SizeTier] = []
    default_w = max(scale_px(rule.viewport_width, dpi) + extra_w, sys_min_w)
    default_h: int | None = None

    for label, vw, quality in raw_specs:
        width = max(scale_px(vw, dpi) + extra_w, sys_min_w)
        if is_video:
            vh = rule.viewport_height(vw, work_h_96)
            bound_h = scale_px(vh, dpi) + extra_h if vh is not None else base_min_h
            if work_h > 0:
                bound_h = min(bound_h, work_h)
            bound_h = max(bound_h, base_min_h)
            min_h = bound_h
            max_h = bound_h
            if label == "viewport":
                default_h = bound_h
        else:
            min_h = base_min_h
            max_h = work_h if work_h > 0 else max(min_h, aspect_height(width, dpi, 0))
            max_h = max(min_h, max_h)
        tiers.append(
            SizeTier(
                width=width,
                min_height=min_h,
                max_height=max_h,
                label=label,
                quality=quality,
            )
        )

    deduped = _dedup_tiers_by_width(tiers)
    if is_video and default_h is not None and default_h > 0:
        aspect_ratio = round(default_w / default_h, 4)
    else:
        aspect_ratio = round(harmonious_ratio(rule.viewport_width), 4)

    eff_min_size = (
        max(sys_min_w, deduped[0].width),
        max(sys_min_h, deduped[0].min_height),
    )
    return SizeEnvelope(
        app_id=make_app_id(win, url=url),
        tiers=deduped,
        height_rule=height_rule,
        source=EnvelopeSource.PRESET,
        min_size=eff_min_size,
        saturation_width=deduped[-1].width,
        aspect_ratio=aspect_ratio,
        dpi=dpi,
        updated_at=time.time() if now is None else now,
    )


def terminal_envelope(
    win: WindowInfo,
    *,
    cols_tiers: tuple[int, ...] = (120, 140),
    min_rows: int = 40,
    now: float | None = None,
) -> SizeEnvelope:
    """复用 ``terminal_width`` 生成终端 ``PRESET`` 包络（默认 120 列 -> 140 列，>= 40 行）。"""
    dpi = win.monitor.dpi
    work_h = win.monitor.work_area.height
    sys_min_w, sys_min_h = win.min_size if win.min_size is not None else (0, 0)

    ordered_cols = tuple(sorted(set(cols_tiers))) if cols_tiers else (120, 140)
    min_rows_h = scale_px(min_rows * _TERMINAL_ROW_HEIGHT_96 + _TERMINAL_CHROME_HEIGHT_96, dpi)
    min_h = max(min_rows_h, sys_min_h)
    max_h = max(min_h, work_h) if work_h > 0 else max(min_h, round(min_h * 1.5))

    tiers: list[SizeTier] = []
    total = len(ordered_cols)
    for idx, cols in enumerate(ordered_cols):
        width = max(terminal_width(dpi, cols), sys_min_w)
        # 多档时质量从 0.8 线性递增到 1.0；单档直接取 1.0
        quality = 1.0 if total == 1 else round(0.8 + 0.2 * (idx / (total - 1)), 4)
        tiers.append(
            SizeTier(
                width=width,
                min_height=min_h,
                max_height=max_h,
                label=f"{cols}列",
                quality=quality,
            )
        )

    deduped = _dedup_tiers_by_width(tiers)
    eff_min_size = (
        max(sys_min_w, deduped[0].width),
        max(sys_min_h, deduped[0].min_height),
    )
    return SizeEnvelope(
        app_id=make_app_id(win),
        tiers=deduped,
        height_rule=HeightRule.FREE,
        source=EnvelopeSource.PRESET,
        min_size=eff_min_size,
        saturation_width=deduped[-1].width,
        aspect_ratio=1.5,
        dpi=dpi,
        updated_at=time.time() if now is None else now,
    )


# 无探测数据时的可缩小阶梯：空间不足时允许窗口缩到这些宽度，但绝不小于 800 px（避免被挤成窄条）
_ESTIMATED_LADDER_WIDTHS = (800, 1000, 1280)
_ESTIMATED_MIN_QUALITY = 0.5
_ESTIMATED_RATIO = 1.5


def estimated_envelope(
    win: WindowInfo,
    *,
    now: float | None = None,
) -> SizeEnvelope:
    """为未探测应用生成 ``ESTIMATED`` 兜底包络。

    以当前尺寸为最舒适档（quality=1），再补一组更窄的备选档（800/1000/1280 px，3:2 高度），
    空间不足时求解器可缩小窗口而不是把所有窗口叠在一起；备选档质量更低，空间够时仍保持当前尺寸。
    窗口自身最小尺寸（``min_size``）总是被尊重。
    """
    sys_min_w, sys_min_h = win.min_size if win.min_size is not None else (0, 0)
    width = max(1, win.rect.width, sys_min_w)
    height = max(1, win.rect.height, sys_min_h)
    widths = sorted({w for w in _ESTIMATED_LADDER_WIDTHS if max(sys_min_w, 1) <= w < width})
    tiers: list[SizeTier] = []
    for w in widths:
        min_h = min(height, max(sys_min_h, round(w / _ESTIMATED_RATIO)))
        quality = max(_ESTIMATED_MIN_QUALITY, w / width)
        label = f"est-{w}"
        tiers.append(SizeTier(w, min_h, height, label=label, quality=quality))
    tiers.append(SizeTier(width=width, min_height=height, max_height=height, label="current"))
    return SizeEnvelope(
        app_id=make_app_id(win),
        tiers=tuple(tiers),
        height_rule=HeightRule.FREE,
        source=EnvelopeSource.ESTIMATED,
        min_size=(tiers[0].width, tiers[0].min_height),
        saturation_width=width,
        aspect_ratio=None,
        dpi=win.monitor.dpi,
        updated_at=time.time() if now is None else now,
    )


class EnvelopeProvider:
    """多窗口排布尺寸包络提供者（实现 ``wm.arrange.pipeline.EnvelopeProviderSlot``）。"""

    def __init__(
        self,
        store: EnvelopeStore | None = None,
        *,
        max_age_days: float = DEFAULT_MAX_AGE_DAYS,
        chrome_size_fn: Callable[[WindowInfo], tuple[int, int]] | None = None,
    ) -> None:
        """初始化包络提供者。

        Args:
            store: 可选的本地包络缓存库（如 ``ProfileStore``）。
            max_age_days: 缓存包络的有效天数上限，默认 30 天。
            chrome_size_fn: 可选的浏览器外壳尺寸回调 ``(WindowInfo) -> (extra_w, extra_h)``，
                未提供时使用 ``wm.browser.chrome_size`` 的纯逻辑兜底值。
        """
        self._store = store
        self._max_age_days = max_age_days
        self._chrome_size_fn = chrome_size_fn

    def get_envelope(
        self,
        window: WindowInfo,
        traits: WindowTraits | None = None,
        *,
        url: str | None = None,
        chrome_extra: tuple[int, int] | None = None,
        now: float | None = None,
    ) -> SizeEnvelope:
        """按优先级为单个窗口解析尺寸包络。

        查找顺序：
        1. ``store.get_envelope(app_id)`` 命中且未过期（<= 30 天且 DPI 一致）；
        2. 浏览器站点预设（``PRESET``）；
        3. 终端列数预设（``PRESET``）；
        4. 兜底当前尺寸单档（``ESTIMATED``）。

        Args:
            window: 目标窗口只读快照。
            traits: 可选窗口特征标签（用于满足 ``EnvelopeProviderSlot`` 协议）。
            url: 可选浏览器网址，用于区分需要地址才能识别的站点（如 YouTube 播放页）。
            chrome_extra: 可选显式传入的浏览器外壳宽高偏移 ``(extra_w, extra_h)``。
            now: 可选当前 Unix 时间戳（秒），用于过期判断与测试确定性。

        Returns:
            生成的不可变 ``SizeEnvelope``。
        """
        del traits  # 保留参数以兼容 EnvelopeProviderSlot 协议
        app_id = make_app_id(window, url=url)

        if self._store is not None:
            cached = self._store.get_envelope(app_id)
            if (
                cached is not None
                and cached.tiers
                and not is_envelope_stale(
                    cached,
                    window.monitor.dpi,
                    now=now,
                    max_age_days=self._max_age_days,
                )
            ):
                return cached

        if is_browser(window.process_name):
            extra = chrome_extra
            if extra is None and self._chrome_size_fn is not None:
                extra = self._chrome_size_fn(window)
            return browser_envelope(window, url=url, chrome_extra=extra, now=now)

        if is_terminal(window.process_name, window.class_name):
            return terminal_envelope(window, now=now)

        return estimated_envelope(window, now=now)
