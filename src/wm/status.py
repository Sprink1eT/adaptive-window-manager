"""设置面板需要的“运行状态”数据结构与接口（纯 Python，不依赖 Qt / Windows）。

面板（``wm.ui.settings_window``）只通过 ``PanelBackend`` 协议和应用交互，
这样面板能脱离真实窗口单独测试，应用侧（``wm.app``）负责提供真实实现。
"""

from __future__ import annotations

from collections import deque
from collections.abc import Callable, Collection, Mapping
from dataclasses import dataclass
from typing import Any, Protocol

from wm._hotkey_probe import HotkeyProbe
from wm.settings import Settings
from wm.types import Profile


@dataclass(frozen=True)
class ProbeRecord:
    """一次探测（成功或失败）的摘要，用于“最近探测记录”列表。

    Attributes:
        timestamp: Unix 时间戳（秒）。
        app_name: 友好应用名（如“微信”）。
        status: ``ok`` / ``cancelled`` / ``no_feasible`` / ``minimized`` / ``failed``。
        original_size / best_size: ``(宽, 高)``，没有则为 ``None``。
        elapsed_s: 探测耗时（秒）。
        steps: 试过的候选数。
    """

    timestamp: float
    app_name: str
    status: str
    original_size: tuple[int, int] | None
    best_size: tuple[int, int] | None
    elapsed_s: float
    steps: int


class ProbeHistory:
    """内存里保留最近 N 条探测记录（重启后清空，足够查看运行状态）。"""

    def __init__(self, limit: int = 50) -> None:
        self._items: deque[ProbeRecord] = deque(maxlen=limit)

    def add(self, record: ProbeRecord) -> None:
        self._items.appendleft(record)

    def recent(self) -> list[ProbeRecord]:
        """最新的在前。"""
        return list(self._items)


@dataclass(frozen=True)
class HotkeyStatus:
    """一个快捷键的当前状态。"""

    action: str
    combo: str
    registered: bool


@dataclass(frozen=True)
class RuntimeStatus:
    """面板“运行状态”页的快照。"""

    paused: bool
    probing: bool
    hotkeys: list[HotkeyStatus]
    profile_count: int
    uptime_s: float
    db_path: str
    log_path: str
    autostart_enabled: bool


class PanelBackend(Protocol):
    """设置面板与应用之间的接口；``wm.app`` 提供真实实现，测试里用假对象。"""

    def runtime_status(self) -> RuntimeStatus: ...

    def recent_records(self) -> list[ProbeRecord]: ...

    def set_paused(self, paused: bool) -> None: ...

    def list_profiles(self) -> list[Profile]: ...

    def delete_profile(self, profile: Profile) -> None: ...

    def reprobe_profile(self, profile: Profile) -> bool:
        """对该配置对应的、当前已打开的窗口重新探测；找不到窗口返回 ``False``。"""
        ...

    def get_settings(self) -> Settings: ...

    def apply_settings(self, settings: Settings) -> list[str]:
        """保存并生效；返回注册失败的快捷键动作名（全部成功时为空）。"""
        ...

    def describe_danger(self, action: Any) -> Any: ...

    def execute_danger(self, action: Any) -> None: ...

    def privacy_inventory(self) -> list[Any]: ...

    def set_autostart(self, enabled: bool) -> bool: ...

    def open_log(self) -> None: ...

    def open_data_dir(self) -> None: ...

    def probe_combo(
        self,
        combo: str,
        *,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> HotkeyProbe:
        """实时探测组合键可用性（格式、内部冲突、外部占用与系统错误）。"""
        ...

    def suggest_alternatives(
        self,
        combo: str,
        limit: int = 3,
        *,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> list[str]:
        """返回至多 ``limit`` 个就近且 75% 键盘安全的可用替代组合。"""
        ...

    def suspend_for_recording(self) -> None:
        """进入快捷键录制时暂挂持久热键，避免本程序截走按下的键。"""
        ...

    def resume_after_recording(self) -> list[str]:
        """退出录制后恢复此前暂挂的持久热键，返回恢复失败的动作名列表。"""
        ...

    def reset_hotkeys(self, names: Collection[str] | None = None) -> list[str]:
        """将指定或全部快捷键恢复默认并生效，返回注册失败的动作名列表。"""
        ...


class LearningBackend(Protocol):
    """“偏好学习”页用的可选接口；后端不实现时该页只读且按钮置灰。"""

    def learning_summary(self) -> dict[str, Any]:
        """``Learner.recent_summary()`` 的结果（只含应用名与数字）。"""
        ...

    def pause_learning(self, seconds: float) -> None: ...

    def clear_learning(self) -> None: ...

    def import_survey(self, path: str) -> int:
        """导入问卷结果，返回导入的样本数。"""
        ...


# 面板用的回调类型别名
Callback = Callable[[], None]

__all__ = [
    "Callback",
    "HotkeyProbe",
    "HotkeyStatus",
    "LearningBackend",
    "PanelBackend",
    "ProbeHistory",
    "ProbeRecord",
    "RuntimeStatus",
]
