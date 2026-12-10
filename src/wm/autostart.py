"""开机自启：在当前用户的 Run 注册表项下写入 / 删除一个值。

为什么用 HKCU 而不是 HKLM：写 HKCU 不需要管理员权限，也只影响当前用户，
符合托盘小工具“装在用户目录、随用户登录启动”的定位。

为什么注册表读写要抽成小接口：``winreg`` 只存在于 Windows，抽成
``RegistryBackend`` 后，Linux 上的单测可以注入内存假实现，而本模块
在任何平台都能 import（``winreg`` 只在真正读写时才导入）。
"""

from __future__ import annotations

import logging
import os
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Final, Protocol

logger = logging.getLogger(__name__)

RUN_KEY: Final[str] = r"Software\Microsoft\Windows\CurrentVersion\Run"
VALUE_NAME: Final[str] = "AdaptiveWM"
AUTOSTART_ARGUMENT: Final[str] = "--autostart"


class RegistryBackend(Protocol):
    """Run 项读写所需的最小接口。"""

    def get(self, name: str) -> str | None:
        """读取字符串值；不存在返回 None。"""
        ...

    def set(self, name: str, value: str) -> None:
        """写入字符串值。"""
        ...

    def delete(self, name: str) -> None:
        """删除值；值不存在时必须静默返回。"""
        ...


class WinregBackend:
    """基于标准库 ``winreg`` 的真实实现；非 Windows 上每个操作都抛 OSError。"""

    @staticmethod
    def _winreg() -> object:
        if sys.platform != "win32":
            raise OSError("开机自启仅支持 Windows")
        import winreg

        return winreg

    def get(self, name: str) -> str | None:
        winreg = self._winreg()
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY) as key:  # type: ignore[attr-defined]
                value, _ = winreg.QueryValueEx(key, name)  # type: ignore[attr-defined]
        except FileNotFoundError:
            return None
        return value if isinstance(value, str) else None

    def set(self, name: str, value: str) -> None:
        winreg = self._winreg()
        # CreateKey 在键已存在时直接打开，避免干净系统上 Run 键缺失的边缘情况
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, RUN_KEY) as key:  # type: ignore[attr-defined]
            winreg.SetValueEx(key, name, 0, winreg.REG_SZ, value)  # type: ignore[attr-defined]

    def delete(self, name: str) -> None:
        winreg = self._winreg()
        try:
            with winreg.OpenKey(  # type: ignore[attr-defined]
                winreg.HKEY_CURRENT_USER,  # type: ignore[attr-defined]
                RUN_KEY,
                0,
                winreg.KEY_SET_VALUE,  # type: ignore[attr-defined]
            ) as key:
                winreg.DeleteValue(key, name)  # type: ignore[attr-defined]
        except FileNotFoundError:
            # 值或键本来就不存在：目标状态已达成，不算错误
            return


def _default_python_exe() -> str:
    """优先用同目录的 pythonw.exe：它不带控制台窗口，开机时不会闪黑框。"""
    pythonw = Path(sys.executable).with_name("pythonw.exe")
    return str(pythonw) if pythonw.is_file() else sys.executable


def build_command(python_exe: str | None = None) -> str:
    """生成写入注册表的命令行：打包版只需 exe，源码版使用 ``"<pythonw>" -m wm.app``。

    路径必须加引号，否则安装在带空格目录（如 ``C:\\Users\\Some One``）时 Run 项会解析失败。
    """
    if python_exe is None and getattr(sys, "frozen", False):
        return f'"{sys.executable}" {AUTOSTART_ARGUMENT}'
    exe = python_exe if python_exe is not None else _default_python_exe()
    return f'"{exe}" -m wm.app {AUTOSTART_ARGUMENT}'


def _extract_exe(command: str) -> str:
    """从命令行里取出可执行文件路径（支持带引号和不带引号两种写法）。"""
    command = command.strip()
    if command.startswith('"'):
        end = command.find('"', 1)
        return command[1:end] if end > 0 else command[1:]
    return command.split(" ", 1)[0]


def is_enabled(
    backend: RegistryBackend | None = None,
    exists: Callable[[str], bool] = os.path.isfile,
) -> bool:
    """值存在且指向的 exe 真实存在才算已启用。

    为什么检查 exe：用户移动或删除了虚拟环境后，注册表里会留下失效的值，
    此时设置页应显示“未启用”，让用户重新勾选来修复。
    命令与当前不同（例如仓库换了位置但旧路径仍在）也算启用，不擅自改写。
    """
    reg = backend if backend is not None else WinregBackend()
    try:
        command = reg.get(VALUE_NAME)
    except OSError:
        logger.exception("读取开机自启注册表值失败")
        return False
    if not command:
        return False
    return exists(_extract_exe(command))


def set_enabled(enabled: bool, backend: RegistryBackend | None = None) -> bool:
    """开启或关闭开机自启；成功返回 True，失败记日志并返回 False。"""
    reg = backend if backend is not None else WinregBackend()
    try:
        if enabled:
            reg.set(VALUE_NAME, build_command())
        else:
            reg.delete(VALUE_NAME)
    except OSError:
        logger.exception("设置开机自启失败（enabled=%s）", enabled)
        return False
    return True


def migrate_legacy_command(backend: RegistryBackend | None = None) -> None:
    """只迁移当前程序创建的旧路径，保留其他安装的自启配置。"""
    reg = backend if backend is not None else WinregBackend()
    try:
        command = reg.get(VALUE_NAME)
        current = _extract_exe(build_command())
        if (
            command
            and AUTOSTART_ARGUMENT not in command.split()
            and os.path.normcase(os.path.abspath(_extract_exe(command)))
            == os.path.normcase(os.path.abspath(current))
        ):
            reg.set(VALUE_NAME, f"{command} {AUTOSTART_ARGUMENT}")
    except OSError:
        logger.warning("迁移开机自启命令失败", exc_info=True)
