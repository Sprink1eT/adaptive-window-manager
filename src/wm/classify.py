"""窗口理解与注意力分类模块（纯逻辑，不导入任何 Windows API 或 PySide6）。

实现能力 B 设计方案 §6 与 §7 的两项核心职责：
1. ``WindowClassifier``：四级窗口理解查找（用户覆盖 → 内置规则表 → VLM 缓存 → 兜底），
   产出 ``WindowTraits``，并对微信等敏感应用在代码层强制 ``PrivacyLevel.LOCAL_ONLY``。
2. ``refine_roles`` 与 ``compute_weight``：结合前台焦点停留时长与交互方式修正最终角色，
   并按角色先验、焦点占比与近度计算 ``[0.0, 1.0]`` 初始权重。
"""

from __future__ import annotations

import time
from collections.abc import Callable, Mapping
from dataclasses import dataclass

from wm.browser import is_browser
from wm.sites import SiteKind, match_site
from wm.types import (
    ContentShape,
    InteractionMode,
    PrivacyLevel,
    WindowInfo,
    WindowRole,
    WindowTraits,
)

# VLM 缓存默认有效期：7 天（方案 §6）
VLM_CACHE_TTL_SECONDS: float = 7.0 * 24.0 * 3600.0

# 前台窗口切换为主角的连续停留时间门槛（方案 §7）
DEFAULT_FOCUS_THRESHOLD_S: float = 10.0

# 方案 §7 定义的角色初始先验权重
ROLE_PRIOR: dict[WindowRole, float] = {
    WindowRole.PRIMARY: 1.0,
    WindowRole.COMPANION: 0.7,
    WindowRole.REFERENCE: 0.45,
    WindowRole.AMBIENT: 0.2,
    WindowRole.EXCLUDED: 0.0,
}

# 强制仅本地处理的应用进程名（永不截图、不上云）
_LOCAL_ONLY_PROCESSES: frozenset[str] = frozenset({"wechat.exe", "weixin.exe"})

# 内置排除的系统/提权/辅助窗口进程名
_EXCLUDED_PROCESSES: frozenset[str] = frozenset({"taskmgr.exe"})

# Antigravity 主进程名
_ANTIGRAVITY_PROCESSES: frozenset[str] = frozenset({"antigravity.exe", "antigravity"})

# Windows Terminal 进程名与 Win32 类名
_WINDOWS_TERMINAL_PROCESS = "windowsterminal.exe"
_WINDOWS_TERMINAL_CLASS = "CASCADIA_HOSTING_WINDOW_CLASS"

# Claude 桌面版进程名
_CLAUDE_DESKTOP_PROCESS = "claude.exe"


@dataclass(frozen=True)
class UserOverride:
    """用户针对特定 ``app_id`` 的手动覆盖配置（第 1 级查找，最高优先级）。

    任意字段为 ``None`` 时，回退使用内置规则或默认值补全。
    """

    role: WindowRole | None = None
    privacy: PrivacyLevel | None = None
    shape: ContentShape | None = None
    interaction: InteractionMode | None = None
    pane_count: int | None = None


@dataclass(frozen=True)
class VlmCacheEntry:
    """VLM 窗口理解缓存条目（第 3 级查找，按 ``(app_id, layout_sig)`` 索引）。"""

    traits: WindowTraits
    updated_at: float


def _normalized_process_name(process_name: str) -> str:
    """规范化进程名为小写并去除首尾空白。"""
    return process_name.strip().lower()


def is_local_only_process(process_name: str) -> bool:
    """判断进程是否属于代码层强制仅本地处理的隐私应用（如微信）。"""
    return _normalized_process_name(process_name) in _LOCAL_ONLY_PROCESSES


def identify_terminal_agent(title: str) -> str | None:
    """根据 Windows Terminal 窗口标题关键词区分内置 AI CLI 会话。

    Returns:
        匹配到时返回 ``"claude_code"`` 或 ``"codex"``；否则返回 ``None``。
    """
    lowered = title.casefold()
    if "claude code" in lowered or "claude" in lowered:
        return "claude_code"
    if "codex" in lowered:
        return "codex"
    return None


def _is_windows_terminal(window: WindowInfo) -> bool:
    """判断窗口是否为 Windows Terminal（按进程名或已知宿主类名）。"""
    proc = _normalized_process_name(window.process_name)
    return proc == _WINDOWS_TERMINAL_PROCESS or window.class_name == _WINDOWS_TERMINAL_CLASS


def compute_app_id(window: WindowInfo, *, url: str | None = None) -> str:
    """生成稳定的应用标识 ``app_id``。

    对浏览器窗口附加命中的站点 ID，对 Windows Terminal 附加识别到的 Agent 标识，
    以便用户覆盖和 VLM 缓存既能按进程粒度也能按内容粒度区分。
    """
    proc = _normalized_process_name(window.process_name)
    base = proc or f"hwnd:{window.hwnd}"
    if is_browser(proc):
        site = match_site(url, window.title)
        if site.kind is not SiteKind.UNKNOWN:
            return f"{base}:{site.site_id}"
        return base
    if _is_windows_terminal(window):
        agent = identify_terminal_agent(window.title)
        if agent is not None:
            return f"{base}:{agent}"
    return base


def _match_builtin_rule(
    window: WindowInfo,
    *,
    url: str | None = None,
    is_fullscreen: bool = False,
    is_topmost: bool = False,
) -> WindowTraits | None:
    """第 2 级：内置规则表匹配。未命中时返回 ``None``。"""
    proc = _normalized_process_name(window.process_name)

    # 1. 系统/全屏/置顶悬浮排除窗口
    if is_fullscreen or is_topmost or proc in _EXCLUDED_PROCESSES:
        return WindowTraits(
            role_hint=WindowRole.EXCLUDED,
            shape=ContentShape.UNKNOWN,
            interaction=InteractionMode.GLANCING,
            privacy=PrivacyLevel.LOCAL_ONLY if is_local_only_process(proc) else PrivacyLevel.NORMAL,
            confidence=1.0,
            source="rule",
        )

    # 2. 微信：强制 LOCAL_ONLY，永不截图或上云
    if is_local_only_process(proc):
        return WindowTraits(
            role_hint=WindowRole.AMBIENT,
            shape=ContentShape.FIXED,
            interaction=InteractionMode.GLANCING,
            privacy=PrivacyLevel.LOCAL_ONLY,
            confidence=0.95,
            source="rule",
        )

    # 3. Antigravity IDE
    if proc in _ANTIGRAVITY_PROCESSES:
        return WindowTraits(
            role_hint=WindowRole.PRIMARY,
            shape=ContentShape.MULTIPANE,
            interaction=InteractionMode.TYPING,
            privacy=PrivacyLevel.NORMAL,
            confidence=0.95,
            source="rule",
            pane_count=3,
        )

    # 4. Windows Terminal（区分 Claude Code / Codex / 普通终端）
    if _is_windows_terminal(window):
        agent = identify_terminal_agent(window.title)
        confidence = 0.95 if agent is not None else 0.85
        return WindowTraits(
            role_hint=WindowRole.COMPANION,
            shape=ContentShape.TEXT_STREAM,
            interaction=InteractionMode.TYPING,
            privacy=PrivacyLevel.NORMAL,
            confidence=confidence,
            source="rule",
        )

    # 5. Claude 桌面版
    if proc == _CLAUDE_DESKTOP_PROCESS:
        return WindowTraits(
            role_hint=WindowRole.COMPANION,
            shape=ContentShape.MULTIPANE,
            interaction=InteractionMode.TYPING,
            privacy=PrivacyLevel.NORMAL,
            confidence=0.95,
            source="rule",
            pane_count=3,
        )

    # 6. Chromium 系浏览器（Edge / Chrome）：复用 wm.sites.match_site
    if is_browser(proc):
        site = match_site(url, window.title)
        if site.kind is SiteKind.VIDEO:
            # 视频页保留 REFERENCE 作为基础角色，并标记为 MEDIA 以支持无输入型窗口时升级为主角
            return WindowTraits(
                role_hint=WindowRole.REFERENCE,
                shape=ContentShape.MEDIA,
                interaction=InteractionMode.GLANCING,
                privacy=PrivacyLevel.NORMAL,
                confidence=0.9,
                source="rule",
            )
        if site.kind is SiteKind.TEXT_FEED:
            return WindowTraits(
                role_hint=WindowRole.REFERENCE,
                shape=ContentShape.TEXT_STREAM,
                interaction=InteractionMode.READING,
                privacy=PrivacyLevel.NORMAL,
                confidence=0.9,
                source="rule",
            )
        confidence = 0.9 if site.kind is not SiteKind.UNKNOWN else 0.75
        return WindowTraits(
            role_hint=WindowRole.REFERENCE,
            shape=ContentShape.DOCUMENT,
            interaction=InteractionMode.READING,
            privacy=PrivacyLevel.NORMAL,
            confidence=confidence,
            source="rule",
        )

    return None


class WindowClassifier:
    """四级窗口理解分类器，满足 ``ClassifierSlot`` 协议。

    查找顺序（前一级命中即停止）：
    1. 用户覆盖（按 ``app_id`` 或进程名查表）
    2. 内置规则表（进程名 / 类名 / 标题关键词 / ``wm.sites``）
    3. 可选 VLM 缓存查表（按 ``(app_id, layout_sig)``，7 天有效）
    4. 兜底返回低置信度（0.2）``UNKNOWN`` 形态特征
    """

    def __init__(
        self,
        *,
        user_overrides: Mapping[str, UserOverride] | None = None,
        vlm_cache: Mapping[tuple[str, str], VlmCacheEntry] | None = None,
        vlm_cache_lookup: Callable[[str, str], VlmCacheEntry | WindowTraits | None] | None = None,
        cache_ttl_s: float = VLM_CACHE_TTL_SECONDS,
        time_fn: Callable[[], float] | None = None,
    ) -> None:
        self._user_overrides: dict[str, UserOverride] = (
            {k.strip().lower(): v for k, v in user_overrides.items()} if user_overrides else {}
        )
        self._vlm_cache = vlm_cache
        self._vlm_cache_lookup = vlm_cache_lookup
        self._cache_ttl_s = cache_ttl_s
        self._time_fn = time_fn if time_fn is not None else time.time

    def _lookup_override(self, candidate_ids: tuple[str, ...]) -> UserOverride | None:
        """按候选标识顺序查找用户覆盖配置。"""
        for key in candidate_ids:
            override = self._user_overrides.get(key)
            if override is not None:
                return override
        return None

    def _lookup_vlm_cache(
        self,
        candidate_ids: tuple[str, ...],
        layout_sig: str,
        current_time: float,
    ) -> WindowTraits | None:
        """按候选标识与布局签名查询未过期的 VLM 缓存。"""
        for key in candidate_ids:
            hit: VlmCacheEntry | WindowTraits | None = None
            if self._vlm_cache_lookup is not None:
                hit = self._vlm_cache_lookup(key, layout_sig)
            elif self._vlm_cache is not None:
                hit = self._vlm_cache.get((key, layout_sig))

            if hit is None:
                continue
            if isinstance(hit, VlmCacheEntry):
                age = current_time - hit.updated_at
                if age < 0 or age > self._cache_ttl_s:
                    continue
                traits = hit.traits
            else:
                traits = hit

            return WindowTraits(
                role_hint=traits.role_hint,
                shape=traits.shape,
                interaction=traits.interaction,
                privacy=traits.privacy,
                confidence=traits.confidence,
                source="cache",
                pane_count=traits.pane_count,
            )
        return None

    def classify(
        self,
        window: WindowInfo,
        *,
        url: str | None = None,
        layout_sig: str = "",
        app_id: str | None = None,
        is_fullscreen: bool = False,
        is_topmost: bool = False,
        now: float | None = None,
    ) -> WindowTraits:
        """为单个窗口生成 ``WindowTraits`` 分类结果。"""
        base_proc = _normalized_process_name(window.process_name)
        computed_id = compute_app_id(window, url=url)
        raw_candidates = [
            app_id.strip().lower() if app_id else "",
            computed_id,
            base_proc,
        ]
        # 去重同时保留优先级顺序
        candidate_ids = tuple(dict.fromkeys(cid for cid in raw_candidates if cid))

        builtin = _match_builtin_rule(
            window,
            url=url,
            is_fullscreen=is_fullscreen,
            is_topmost=is_topmost,
        )

        # 第 1 级：用户覆盖（最高优先级）
        override = self._lookup_override(candidate_ids)
        if override is not None:
            role = (
                override.role
                if override.role is not None
                else (builtin.role_hint if builtin is not None else WindowRole.REFERENCE)
            )
            shape = (
                override.shape
                if override.shape is not None
                else (builtin.shape if builtin is not None else ContentShape.UNKNOWN)
            )
            interaction = (
                override.interaction
                if override.interaction is not None
                else (builtin.interaction if builtin is not None else InteractionMode.READING)
            )
            pane_count = (
                override.pane_count
                if override.pane_count is not None
                else (builtin.pane_count if builtin is not None else 1)
            )
            # 微信等仅本地应用在代码层强制保持 LOCAL_ONLY
            if is_local_only_process(base_proc):
                privacy = PrivacyLevel.LOCAL_ONLY
            elif override.privacy is not None:
                privacy = override.privacy
            elif builtin is not None:
                privacy = builtin.privacy
            else:
                privacy = PrivacyLevel.NORMAL
            return WindowTraits(
                role_hint=role,
                shape=shape,
                interaction=interaction,
                privacy=privacy,
                confidence=1.0,
                source="user_override",
                pane_count=pane_count,
            )

        # 第 2 级：内置规则表
        if builtin is not None:
            return builtin

        # 第 3 级：可选 VLM 缓存查表（7 天有效）
        current_time = now if now is not None else self._time_fn()
        cached = self._lookup_vlm_cache(candidate_ids, layout_sig, current_time)
        if cached is not None:
            return cached

        # 第 4 级：兜底返回 UNKNOWN（低置信度 0.2）
        return WindowTraits(
            role_hint=WindowRole.REFERENCE,
            shape=ContentShape.UNKNOWN,
            interaction=InteractionMode.READING,
            privacy=PrivacyLevel.NORMAL,
            confidence=0.2,
            source="fallback",
        )


def _demoted_role(traits: WindowTraits) -> WindowRole:
    """当原 PRIMARY 窗口让位给新主角时，计算其降级后的角色。"""
    if traits.role_hint is not WindowRole.PRIMARY:
        return traits.role_hint
    if traits.interaction is InteractionMode.TYPING or traits.shape is ContentShape.MULTIPANE:
        return WindowRole.COMPANION
    return WindowRole.REFERENCE


def refine_roles(
    traits_by_hwnd: Mapping[int, WindowTraits],
    *,
    foreground_hwnd: int | None = None,
    foreground_duration_s: float = 0.0,
    previous_primary_hwnd: int | None = None,
    focus_threshold_s: float = DEFAULT_FOCUS_THRESHOLD_S,
) -> dict[int, WindowRole]:
    """根据当前前台注意力状态修正各窗口的最终角色（方案 §7 三条规则）。

    规则：
    1. 前台窗口基础角色为 PRIMARY/COMPANION/REFERENCE 且连续前台停留 >= 10s 才切换为主角候选；
    2. 同一时刻最多一个 PRIMARY；当前前台为 AMBIENT（如切去回微信）时保留上一个 PRIMARY；
    3. 若没有任何 TYPING 输入型窗口，前台的视频页（ContentShape.MEDIA）升为 PRIMARY。
    """
    roles: dict[int, WindowRole] = {
        hwnd: traits.role_hint for hwnd, traits in traits_by_hwnd.items()
    }
    if not roles:
        return roles

    has_typing = any(
        traits.interaction is InteractionMode.TYPING and traits.role_hint is not WindowRole.EXCLUDED
        for traits in traits_by_hwnd.values()
    )

    fg_traits = traits_by_hwnd.get(foreground_hwnd) if foreground_hwnd is not None else None
    valid_prev_primary = (
        previous_primary_hwnd
        if previous_primary_hwnd is not None
        and previous_primary_hwnd in traits_by_hwnd
        and traits_by_hwnd[previous_primary_hwnd].role_hint is not WindowRole.EXCLUDED
        else None
    )

    chosen_primary: int | None = None

    # 规则 3：无输入型窗口时，前台视频页（MEDIA）直接升为主角
    if (
        not has_typing
        and foreground_hwnd is not None
        and fg_traits is not None
        and fg_traits.shape is ContentShape.MEDIA
        and fg_traits.role_hint is not WindowRole.EXCLUDED
    ):
        chosen_primary = foreground_hwnd
    elif fg_traits is not None and fg_traits.role_hint in (
        WindowRole.PRIMARY,
        WindowRole.COMPANION,
        WindowRole.REFERENCE,
    ):
        # 规则 1：连续前台停留 >= focus_threshold_s（默认 10s）才切换为主角
        if foreground_duration_s >= focus_threshold_s:
            chosen_primary = foreground_hwnd
        elif valid_prev_primary is not None:
            chosen_primary = valid_prev_primary
    elif fg_traits is not None and fg_traits.role_hint is WindowRole.AMBIENT:
        # 规则 2：切到 AMBIENT（如微信）时，保留上一个主角
        chosen_primary = valid_prev_primary
    else:
        chosen_primary = valid_prev_primary

    # 若尚未选出主角，则保留窗口集合中第一个基础角色为 PRIMARY 的窗口
    if chosen_primary is None:
        for hwnd, role in roles.items():
            if role is WindowRole.PRIMARY:
                chosen_primary = hwnd
                break

    # 强制“同一时刻最多一个 PRIMARY”
    if chosen_primary is not None:
        for hwnd in list(roles):
            if hwnd == chosen_primary:
                roles[hwnd] = WindowRole.PRIMARY
            elif roles[hwnd] is WindowRole.PRIMARY:
                roles[hwnd] = _demoted_role(traits_by_hwnd[hwnd])

    return roles


def compute_weight(
    role: WindowRole,
    focus_share: float = 0.0,
    recency: float = 0.0,
) -> float:
    """计算窗口初始重要性权重（方案 §7），结果夹在 ``[0.0, 1.0]``。

    公式：``weight = 0.5 * role_prior + 0.3 * focus_share + 0.2 * recency``。
    """
    role_prior = ROLE_PRIOR[role]
    raw = 0.5 * role_prior + 0.3 * focus_share + 0.2 * recency
    return min(1.0, max(0.0, raw))
