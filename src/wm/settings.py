"""用户设置：保存在 ``%LOCALAPPDATA%\\AdaptiveWM\\settings.json`` 的一个小 JSON 文件。

为什么用 JSON 而不是 SQLite：设置只有十几个字段，人也能直接用记事本看和改；
尺寸缓存（``profiles.db``）才是需要查询的数据。

读取原则是“宽进”：文件不存在、损坏、字段缺失或类型不对，都退回默认值，
绝不能因为设置文件坏了而让程序起不来。写入用“先写临时文件再替换”，防止写到一半断电留下坏文件。
"""

from __future__ import annotations

import json
import logging
import math
import os
from collections.abc import Mapping
from dataclasses import asdict, dataclass, field, fields
from pathlib import Path
from typing import Any, Final

from wm._hotkey_probe import parse_hotkey

logger = logging.getLogger(__name__)

SETTINGS_FILENAME: Final[str] = "settings.json"
_APP_DIR_NAME: Final[str] = "AdaptiveWM"

HEIGHT_STYLES: Final[tuple[str, ...]] = ("aspect", "full", "ratio")
HEIGHT_STYLE_LABELS: Final[dict[str, str]] = {
    "aspect": "协调比例（默认，宽越大越接近 16:10）",
    "ratio": "固定宽高比（用下面的数值）",
    "full": "占满屏幕高度",
}
RATIO_MIN: Final[float] = 0.5
RATIO_MAX: Final[float] = 2.5

ARRANGE_SLACK_STRATEGIES: Final[tuple[str, ...]] = ("compact", "fill")
DEFAULT_LOCAL_ONLY_APPS: Final[tuple[str, ...]] = ("wechat.exe", "weixin.exe")
KEYBOARD_PRESETS: Final[tuple[str, ...]] = ("standard", "compact_75")
# 动画速度档：快 0.6× / 适中 1× / 华丽 1.6×（倍率统一由 wm.ui.motion 提供）
MOTION_STYLE_SPEEDS: Final[tuple[str, ...]] = ("fast", "normal", "lavish")
MOTION_STYLES: Final[tuple[str, ...]] = ("off", "grid", "drafting")
DEFAULT_MOTION_STYLE: Final[str] = "grid"
DEFAULT_MOTION_STYLE_SPEED: Final[str] = "normal"
CAPSULE_EDGES: Final[tuple[str, ...]] = ("left", "right")
CAPSULE_Y_RATIO_MIN: Final[float] = 0.1
CAPSULE_Y_RATIO_MAX: Final[float] = 0.9
DEFAULT_CAPSULE_Y_RATIO: Final[float] = 0.65
DEFAULT_LEARNING_RETENTION_DAYS: Final[int] = 90
LEARNING_RETENTION_CHOICES: Final[tuple[int, ...]] = (30, 90, 0)

# 与 wm.hotkey.DEFAULT_HOTKEYS 保持一致（这里不导入 hotkey，避免 settings 依赖 Qt）
DEFAULT_HOTKEYS: Final[dict[str, str]] = {
    "fit": "Ctrl+Alt+F",
    "reprobe": "Ctrl+Alt+Shift+F",
    "save": "Ctrl+Alt+S",
    "undo": "Ctrl+Alt+Z",
    "cycle_stack": "Ctrl+Alt+.",
    "cycle_stack_back": "Ctrl+Alt+,",
    "arrange": "Ctrl+Alt+L",
    "video_fit": "Ctrl+Alt+V",
    "toggle_capsule": "Ctrl+Alt+E",
    "open_settings": "Ctrl+Alt+O",
}
HOTKEY_LABELS: Final[dict[str, str]] = {
    "fit": "一键适配当前窗口",
    "reprobe": "重新探测当前窗口",
    "save": "记住当前窗口尺寸",
    "undo": "撤销上一步",
    "cycle_stack": "轮换当前叠放组窗口",
    "cycle_stack_back": "反向轮换叠放组窗口",
    "arrange": "排布当前桌面",
    "video_fit": "按视频比例适配窗口",
    "toggle_capsule": "显示/隐藏边缘条",
    "open_settings": "打开设置与状态",
}

# 旧版本（v0.2 及之前）默认叠放快捷键，用于一次性平滑迁移
_LEGACY_BACKQUOTE_DEFAULTS: Final[dict[str, tuple[frozenset[str], ...]]] = {
    "cycle_stack": (
        frozenset({"ctrl", "alt", "`"}),
        frozenset({"control", "alt", "`"}),
        frozenset({"ctrl", "alt", "backquote"}),
        frozenset({"control", "alt", "backquote"}),
    ),
    "cycle_stack_back": (
        frozenset({"ctrl", "alt", "shift", "`"}),
        frozenset({"control", "alt", "shift", "`"}),
        frozenset({"ctrl", "alt", "shift", "backquote"}),
        frozenset({"control", "alt", "shift", "backquote"}),
    ),
}


def default_hotkeys_for_preset(preset: str = "standard") -> dict[str, str]:
    """返回指定键盘预设的默认快捷键映射（标准与 75% 预设均不含 F 区/`/导航区）。"""
    del preset
    return dict(DEFAULT_HOTKEYS)


def _combo_signature(combo: str) -> tuple[int, int] | frozenset[str]:
    """把组合键规范化为可比较签名，用于迁移前判重（兼容大小写、空格与键名别名）。"""
    try:
        return parse_hotkey(combo)
    except ValueError:
        return frozenset(part.strip().lower() for part in combo.split("+") if part.strip())


def _occupied_hotkey_signatures(
    hotkeys: Mapping[str, Any],
    *,
    exclude: str,
) -> set[tuple[int, int] | frozenset[str]]:
    """收集除 ``exclude`` 外所有已知动作当前占用的有效组合键签名。"""
    occupied: set[tuple[int, int] | frozenset[str]] = set()
    for name, default_combo in DEFAULT_HOTKEYS.items():
        if name == exclude:
            continue
        raw_val = hotkeys.get(name)
        combo = raw_val.strip() if isinstance(raw_val, str) and raw_val.strip() else default_combo
        occupied.add(_combo_signature(combo))
    return occupied


def _migrate_legacy_hotkeys(raw_hotkeys: dict[str, Any]) -> tuple[dict[str, Any], bool]:
    """仅把仍停留在旧默认值（反引号）的叠放绑定迁到新默认；目标键冲突或已自定义则原样保留。"""
    updated = dict(raw_hotkeys)
    migrated = False
    for action, legacy_sets in _LEGACY_BACKQUOTE_DEFAULTS.items():
        val = updated.get(action)
        if not isinstance(val, str):
            continue
        tokens = frozenset(part.strip().lower() for part in val.split("+") if part.strip())
        if tokens not in legacy_sets:
            continue
        target_combo = DEFAULT_HOTKEYS[action]
        if _combo_signature(target_combo) in _occupied_hotkey_signatures(updated, exclude=action):
            # 目标默认组合已被其他动作占用：保留旧绑定，避免制造内部冲突
            continue
        updated[action] = target_combo
        migrated = True
    return updated, migrated


def _validate_retention_days(raw: Any) -> int:
    """仅允许 30 / 90 / 0（永久），布尔或非法值统一回退默认 90 天。"""
    if isinstance(raw, bool):
        return DEFAULT_LEARNING_RETENTION_DAYS
    if isinstance(raw, int):
        days = raw
    elif isinstance(raw, str):
        try:
            days = int(raw.strip())
        except ValueError:
            return DEFAULT_LEARNING_RETENTION_DAYS
    else:
        return DEFAULT_LEARNING_RETENTION_DAYS
    return days if days in LEARNING_RETENTION_CHOICES else DEFAULT_LEARNING_RETENTION_DAYS


def default_settings_path() -> Path:
    """默认设置文件路径 ``%LOCALAPPDATA%\\AdaptiveWM\\settings.json``。"""
    local = os.environ.get("LOCALAPPDATA")
    base = Path(local) if local else Path.home() / "AppData" / "Local"
    return base / _APP_DIR_NAME / SETTINGS_FILENAME


def _clamp_capsule_y_ratio(raw: Any) -> float:
    """把边缘条纵向停靠比例校验为有限浮点数并夹紧到安全区间。"""
    if isinstance(raw, bool):
        return DEFAULT_CAPSULE_Y_RATIO
    try:
        value = float(raw)
    except (TypeError, ValueError):
        return DEFAULT_CAPSULE_Y_RATIO
    if not math.isfinite(value):
        return DEFAULT_CAPSULE_Y_RATIO
    return min(max(value, CAPSULE_Y_RATIO_MIN), CAPSULE_Y_RATIO_MAX)


@dataclass
class Settings:
    """全部用户可调选项。

    Attributes:
        hotkeys: 动作名 → 组合键字符串（键同 ``DEFAULT_HOTKEYS``）。
        keyboard_preset: 键盘预设（``standard`` / ``compact_75``）。
        motion_style_speed: 动画速度档（``fast`` / ``normal`` / ``lavish``，默认适中）。
        hotkey_migration_notice: 老版本 ``Ctrl+Alt+` `` 自动迁移后是否需要首次提示一次。
        height_style: ``aspect`` / ``ratio`` / ``full``，含义见 ``HEIGHT_STYLE_LABELS``。
        custom_ratio: ``height_style == "ratio"`` 时的宽 ÷ 高。
        toast_timeout_s: 探测结果卡片自动保留的倒计时秒数。
        show_progress_overlay: 探测时是否显示进度浮层。
        arrange_enabled: 是否启用能力 B（多窗口自动排布）与对应快捷键。
        arrange_slack_strategy: 多窗口排布的剩余空间策略（``compact`` / ``fill``）。
        arrange_auto: 是否跳过预览直接应用（默认 ``False``，先预览再应用）。
        observe_enabled: 是否在日常使用中观察窗口摆放并学习偏好（默认开；只存数字与应用名）。
        video_hint_enabled: 前台视频窗口出现持续黑边时，是否弹卡片提示一键适配（默认开）。
        vlm_enabled: 规则兜底窗口是否允许调用本地 VLM 辅助打标签。
        vlm_allow_cloud: 是否允许云端 VLM 兜底（默认 ``False``）。
        local_only_apps: 强制仅本地处理的隐私应用进程名列表（永不截图、不上云）。
        floating_capsule_enabled: 是否启用桌面边缘隐藏条（默认关闭）。
        floating_capsule_edge: 边缘条停靠侧边（``"left"`` 或 ``"right"``）。
        floating_capsule_y_ratio: 边缘条纵向停靠比例（夹紧到 ``[0.1, 0.9]``）。
        debug_capture_enabled: 是否允许写入调试截图到 ``debug/``（默认 ``False``）。
        learning_retention_days: 学习样本保留天数（仅 ``30`` / ``90`` / ``0``，
            ``0`` 为永久；默认 ``90``）。
        onboarding_done: 首次使用引导是否已完成（跳过或看完都算完成，默认 ``False``）。
    """

    hotkeys: dict[str, str] = field(default_factory=lambda: dict(DEFAULT_HOTKEYS))
    keyboard_preset: str = "standard"
    hotkey_migration_notice: bool = False
    motion_style_speed: str = DEFAULT_MOTION_STYLE_SPEED
    motion_style: str = DEFAULT_MOTION_STYLE
    height_style: str = "aspect"
    custom_ratio: float = 1.6
    toast_timeout_s: int = 8
    show_progress_overlay: bool = True
    arrange_enabled: bool = True
    arrange_slack_strategy: str = "compact"
    arrange_auto: bool = False
    observe_enabled: bool = True
    video_hint_enabled: bool = True
    vlm_enabled: bool = False
    vlm_allow_cloud: bool = False
    local_only_apps: list[str] = field(default_factory=lambda: list(DEFAULT_LOCAL_ONLY_APPS))
    floating_capsule_enabled: bool = False
    floating_capsule_edge: str = "right"
    floating_capsule_y_ratio: float = DEFAULT_CAPSULE_Y_RATIO
    debug_capture_enabled: bool = False
    learning_retention_days: int = DEFAULT_LEARNING_RETENTION_DAYS
    onboarding_done: bool = False
    launch_animation_always: bool = False
    launch_animation_version: str = ""

    def validate(self) -> Settings:
        """把非法值纠正为默认值 / 合法范围，返回自己（方便链式调用）。"""
        merged = dict(DEFAULT_HOTKEYS)
        for name, combo in self.hotkeys.items():
            if name in merged and isinstance(combo, str) and combo.strip():
                merged[name] = combo.strip()
        self.hotkeys = merged
        if self.keyboard_preset not in KEYBOARD_PRESETS:
            self.keyboard_preset = "standard"
        if self.motion_style_speed not in MOTION_STYLE_SPEEDS:
            self.motion_style_speed = DEFAULT_MOTION_STYLE_SPEED
        if self.motion_style not in MOTION_STYLES:
            self.motion_style = DEFAULT_MOTION_STYLE
        self.hotkey_migration_notice = bool(self.hotkey_migration_notice)
        if self.height_style not in HEIGHT_STYLES:
            self.height_style = "aspect"
        try:
            ratio = float(self.custom_ratio)
        except (TypeError, ValueError):
            ratio = 1.6
        self.custom_ratio = min(max(ratio, RATIO_MIN), RATIO_MAX)
        try:
            self.toast_timeout_s = min(max(int(self.toast_timeout_s), 2), 60)
        except (TypeError, ValueError):
            self.toast_timeout_s = 8
        self.show_progress_overlay = bool(self.show_progress_overlay)
        self.arrange_enabled = bool(self.arrange_enabled)
        if self.arrange_slack_strategy not in ARRANGE_SLACK_STRATEGIES:
            self.arrange_slack_strategy = "compact"
        self.arrange_auto = bool(self.arrange_auto)
        self.observe_enabled = bool(self.observe_enabled)
        self.video_hint_enabled = bool(self.video_hint_enabled)
        self.vlm_enabled = bool(self.vlm_enabled)
        self.vlm_allow_cloud = bool(self.vlm_allow_cloud)
        self._validate_capsule_settings()
        if isinstance(self.local_only_apps, (list, tuple)):
            cleaned = [
                item.strip().lower()
                for item in self.local_only_apps
                if isinstance(item, str) and item.strip()
            ]
            # 微信等内置隐私应用始终强制保留在仅本地列表中
            merged_apps = list(dict.fromkeys([*DEFAULT_LOCAL_ONLY_APPS, *cleaned]))
            self.local_only_apps = merged_apps
        else:
            self.local_only_apps = list(DEFAULT_LOCAL_ONLY_APPS)
        self.debug_capture_enabled = bool(self.debug_capture_enabled)
        self.learning_retention_days = _validate_retention_days(self.learning_retention_days)
        self.onboarding_done = bool(self.onboarding_done)
        self.launch_animation_always = bool(self.launch_animation_always)
        if not isinstance(self.launch_animation_version, str):
            self.launch_animation_version = ""
        return self

    def _validate_capsule_settings(self) -> None:
        """校验边缘条相关设置项。"""
        self.floating_capsule_enabled = bool(self.floating_capsule_enabled)
        if isinstance(self.floating_capsule_edge, str):
            edge = self.floating_capsule_edge.strip().lower()
            self.floating_capsule_edge = edge if edge in CAPSULE_EDGES else "right"
        else:
            self.floating_capsule_edge = "right"
        self.floating_capsule_y_ratio = _clamp_capsule_y_ratio(self.floating_capsule_y_ratio)

    def allows_window_capture(self, process_name: str) -> bool:
        """进程名无法确认时也跳过截图，避免误捕获隐私应用。"""
        name = process_name.strip().casefold()
        return (
            bool(name)
            and name not in DEFAULT_LOCAL_ONLY_APPS
            and all(name != app.strip().casefold() for app in self.local_only_apps)
        )

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: Any) -> Settings:
        """从字典构造；未知字段忽略，缺失字段用默认值。"""
        if not isinstance(data, dict):
            return cls().validate()
        known = {f.name for f in fields(cls)}
        kwargs = {k: v for k, v in data.items() if k in known}
        raw_hotkeys = kwargs.get("hotkeys", {})
        if not isinstance(raw_hotkeys, dict):
            kwargs.pop("hotkeys", None)
        elif "hotkey_migration_notice" not in data:
            # 仅老配置（尚未记录过迁移标记）才把旧反引号默认值自动迁到新默认
            migrated_hotkeys, migrated = _migrate_legacy_hotkeys(raw_hotkeys)
            if migrated:
                kwargs["hotkeys"] = migrated_hotkeys
                kwargs["hotkey_migration_notice"] = True
        return cls(**kwargs).validate()


def load_settings(path: Path | None = None) -> Settings:
    """读取设置；任何问题都退回默认值并记日志。"""
    target = path if path is not None else default_settings_path()
    try:
        raw = target.read_text(encoding="utf-8")
    except FileNotFoundError:
        return Settings()
    except OSError as exc:
        logger.warning("读取设置文件失败，使用默认设置: %s", exc)
        return Settings()
    try:
        return Settings.from_dict(json.loads(raw))
    except (json.JSONDecodeError, TypeError, ValueError) as exc:
        logger.warning("设置文件已损坏，使用默认设置: %s", exc)
        return Settings()


def save_settings(settings: Settings, path: Path | None = None) -> None:
    """原子写入设置（先写 ``.tmp`` 再 ``os.replace``）。"""
    target = path if path is not None else default_settings_path()
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_suffix(target.suffix + ".tmp")
    tmp.write_text(
        json.dumps(settings.validate().to_dict(), ensure_ascii=False, indent=2),
        encoding="utf-8",
    )
    os.replace(tmp, target)
