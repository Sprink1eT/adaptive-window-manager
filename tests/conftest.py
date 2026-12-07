"""测试专用设置，避免依赖执行机器的 Windows 用户偏好。"""

import pytest


@pytest.fixture
def enable_animations(monkeypatch: pytest.MonkeyPatch) -> None:
    from wm.ui import motion

    # Windows CI 的默认辅助功能设置和本机可能不同。
    monkeypatch.setattr(motion, "animations_enabled", lambda: True)
