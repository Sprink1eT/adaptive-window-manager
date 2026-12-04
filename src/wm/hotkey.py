"""全局热键管理接口。

基于 Win32 ``RegisterHotKey`` 并接入 Qt 主事件循环分发回调，避免轮询和阻塞 UI 线程。
具体实现位于任务 03。
"""

from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from collections.abc import Callable


class HotkeyManager:
    """Windows 全局快捷键注册与分发管理器。

    基于 Win32 ``RegisterHotKey`` 在 Qt 事件循环中接收 ``WM_HOTKEY`` 消息并调用回调。
    """

    def register(self, name: str, combo: str, callback: Callable[[], None]) -> bool:
        """注册一个全局快捷键并绑定触发回调。

        Args:
            name: 热键的唯一逻辑名称（例如 ``"fit"``、``"reprobe"``、``"save"``、``"undo"``）。
            combo: 组合键字符串（例如 ``"Ctrl+Alt+F"``、``"Ctrl+Alt+Shift+F"``）。
            callback: 按下该快捷键时在主线程触发的无参回调函数。

        Returns:
            注册成功返回 ``True``；若热键已被系统或其他应用占用或格式非法返回 ``False``。
        """
        raise NotImplementedError

    def unregister_all(self) -> None:
        """注销当前已注册的全部全局快捷键并释放系统热键 ID。

        应在应用退出或重新加载快捷键配置前调用，避免残留热键占用。

        Returns:
            None。
        """
        raise NotImplementedError
