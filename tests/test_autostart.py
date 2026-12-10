"""wm.autostart 的单元测试：用内存假注册表，Linux 上也能跑。"""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

from wm import autostart


class FakeRegistry:
    """内存版注册表；``fail`` 为 True 时所有操作抛 OSError。"""

    def __init__(self, fail: bool = False) -> None:
        self.values: dict[str, str] = {}
        self.fail = fail

    def get(self, name: str) -> str | None:
        if self.fail:
            raise OSError("boom")
        return self.values.get(name)

    def set(self, name: str, value: str) -> None:
        if self.fail:
            raise OSError("boom")
        self.values[name] = value

    def delete(self, name: str) -> None:
        if self.fail:
            raise OSError("boom")
        self.values.pop(name, None)


def test_build_command_quotes_path_and_uses_module() -> None:
    cmd = autostart.build_command(r"C:\Program Files\py\pythonw.exe")
    assert cmd == r'"C:\Program Files\py\pythonw.exe" -m wm.app --autostart'


def test_build_command_default_ends_with_module() -> None:
    cmd = autostart.build_command()
    assert cmd.startswith('"')
    assert cmd.endswith('" -m wm.app --autostart')


def test_installer_writes_autostart_argument() -> None:
    """安装包写入的 Run 值也必须带 --autostart，否则装完直接重启会被当成手动启动。"""
    iss = (Path(__file__).resolve().parents[1] / "scripts" / "installer.iss").read_text(
        encoding="utf-8"
    )
    entries = [
        line
        for line in iss.splitlines()
        if "ValueData:" in line and f'ValueName: "{autostart.VALUE_NAME}"' in line
    ]
    assert len(entries) == 1
    assert autostart.AUTOSTART_ARGUMENT in entries[0]


def test_enable_packaged_app_writes_exe_without_module_args(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    exe = r"C:\Program Files\AdaptiveWM\AdaptiveWM.exe"
    monkeypatch.setattr(sys, "executable", exe)
    monkeypatch.setattr(sys, "frozen", True, raising=False)
    reg = FakeRegistry()

    assert autostart.set_enabled(True, reg) is True
    assert reg.values[autostart.VALUE_NAME] == f'"{exe}" --autostart'
    assert autostart.is_enabled(reg, exists=lambda path: path == exe) is True


def test_enable_then_disable() -> None:
    reg = FakeRegistry()
    assert autostart.set_enabled(True, reg) is True
    assert autostart.VALUE_NAME in reg.values
    assert autostart.is_enabled(reg, exists=lambda _p: True) is True
    assert autostart.set_enabled(False, reg) is True
    assert autostart.is_enabled(reg, exists=lambda _p: True) is False


def test_disable_when_missing_is_ok() -> None:
    assert autostart.set_enabled(False, FakeRegistry()) is True


def test_is_enabled_false_when_exe_missing() -> None:
    reg = FakeRegistry()
    reg.values[autostart.VALUE_NAME] = r'"C:\gone\pythonw.exe" -m wm.app'
    assert autostart.is_enabled(reg, exists=lambda _p: False) is False


def test_is_enabled_true_for_different_command() -> None:
    reg = FakeRegistry()
    reg.values[autostart.VALUE_NAME] = r'"D:\other\pythonw.exe" -m wm.app'
    seen: list[str] = []

    def exists(path: str) -> bool:
        seen.append(path)
        return True

    assert autostart.is_enabled(reg, exists=exists) is True
    assert seen == [r"D:\other\pythonw.exe"]


def test_is_enabled_unquoted_command() -> None:
    reg = FakeRegistry()
    reg.values[autostart.VALUE_NAME] = r"C:\py\pythonw.exe -m wm.app"
    seen: list[str] = []
    autostart.is_enabled(reg, exists=lambda p: seen.append(p) or True)
    assert seen == [r"C:\py\pythonw.exe"]


def test_failures_return_false() -> None:
    reg = FakeRegistry(fail=True)
    assert autostart.set_enabled(True, reg) is False
    assert autostart.set_enabled(False, reg) is False
    assert autostart.is_enabled(reg) is False


def test_default_backend_on_non_windows_fails_gracefully() -> None:
    if sys.platform == "win32":
        return
    assert autostart.set_enabled(True) is False
    assert autostart.is_enabled() is False


def test_migrate_legacy_current_exe_only(monkeypatch: pytest.MonkeyPatch) -> None:
    exe = r"C:\Program Files\AdaptiveWM\app.exe"
    monkeypatch.setattr(sys, "executable", exe)
    monkeypatch.setattr(sys, "frozen", True, raising=False)
    reg = FakeRegistry()
    reg.values[autostart.VALUE_NAME] = f'"{exe}"'
    autostart.migrate_legacy_command(reg)
    assert reg.values[autostart.VALUE_NAME] == f'"{exe}" --autostart'
    autostart.migrate_legacy_command(reg)
    assert reg.values[autostart.VALUE_NAME] == f'"{exe}" --autostart'
    reg.values[autostart.VALUE_NAME] = r'"C:\other.exe"'
    autostart.migrate_legacy_command(reg)
    assert reg.values[autostart.VALUE_NAME] == r'"C:\other.exe"'
    autostart.migrate_legacy_command(FakeRegistry(fail=True))


def test_migrate_legacy_module_command_with_spaces(monkeypatch: pytest.MonkeyPatch) -> None:
    exe = r"C:\Program Files\Python\pythonw.exe"
    monkeypatch.setattr(autostart, "_default_python_exe", lambda: exe)
    monkeypatch.delattr(sys, "frozen", raising=False)
    registry = FakeRegistry()
    original = f'"{exe}" -m wm.app'
    registry.values[autostart.VALUE_NAME] = original
    autostart.migrate_legacy_command(registry)
    assert registry.values[autostart.VALUE_NAME] == original + " --autostart"
    autostart.migrate_legacy_command(registry)
    assert registry.values[autostart.VALUE_NAME] == original + " --autostart"
