"""用户设置：保存在 ``%LOCALAPPDATA%\\AdaptiveWM\\settings.json`` 的一个小 JSON 文件。

为什么用 JSON 而不是 SQLite：设置只有十几个字段，人也能直接用记事本看和改；
尺寸缓存（``profiles.db``）才是需要查询的数据。

读取原则是“宽进”：文件不存在、损坏、字段缺失或类型不对，都退回默认值，
绝不能因为设置文件坏了而让程序起不来。写入用“先写临时文件再替换”，防止写到一半断电留下坏文件。
"""

from __future__ import annotations

import json
import logging
import os
from dataclasses import asdict, dataclass, field, fields
from pathlib import Path
from typing import Any, Final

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

# 与 wm.hotkey.DEFAULT_HOTKEYS 保持一致（这里不导入 hotkey，避免 settings 依赖 Qt）
DEFAULT_HOTKEYS: Final[dict[str, str]] = {
    "fit": "Ctrl+Alt+F",
    "reprobe": "Ctrl+Alt+Shift+F",
    "save": "Ctrl+Alt+S",
    "undo": "Ctrl+Alt+Z",
    "cycle_stack": "Ctrl+Alt+`",
    "cycle_stack_back": "Ctrl+Alt+Shift+`",
    "arrange": "Ctrl+Alt+L",
    "video_fit": "Ctrl+Alt+V",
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
}


def default_settings_path() -> Path:
    """默认设置文件路径 ``%LOCALAPPDATA%\\AdaptiveWM\\settings.json``。"""
    local = os.environ.get("LOCALAPPDATA")
    base = Path(local) if local else Path.home() / "AppData" / "Local"
    return base / _APP_DIR_NAME / SETTINGS_FILENAME


@dataclass
class Settings:
    """全部用户可调选项。

    Attributes:
        hotkeys: 动作名 → 组合键字符串（键同 ``DEFAULT_HOTKEYS``）。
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
    """

    hotkeys: dict[str, str] = field(default_factory=lambda: dict(DEFAULT_HOTKEYS))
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

    def validate(self) -> Settings:
        """把非法值纠正为默认值 / 合法范围，返回自己（方便链式调用）。"""
        merged = dict(DEFAULT_HOTKEYS)
        for name, combo in self.hotkeys.items():
            if name in merged and isinstance(combo, str) and combo.strip():
                merged[name] = combo.strip()
        self.hotkeys = merged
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
        return self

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
        if not isinstance(kwargs.get("hotkeys", {}), dict):
            kwargs.pop("hotkeys", None)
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
