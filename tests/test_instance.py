"""wm.instance 的测试：进程内同时起 server 和 client，用 QTest 等待信号。"""

from __future__ import annotations

import os
import threading
import time
import uuid
from collections.abc import Iterator

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PySide6.QtCore import QCoreApplication  # noqa: E402
from PySide6.QtTest import QSignalSpy  # noqa: E402
from PySide6.QtWidgets import QApplication  # noqa: E402

from wm import instance  # noqa: E402


@pytest.fixture(scope="module")
def qapp() -> Iterator[QCoreApplication]:
    app = QApplication.instance() or QApplication([])
    yield app  # type: ignore[misc]


def test_server_name_contains_user() -> None:
    assert instance.SERVER_NAME.startswith("AdaptiveWM-")


def test_notify_without_server_returns_false(qapp: QCoreApplication) -> None:
    assert instance.notify_running_instance(100, name=f"awm-none-{uuid.uuid4().hex}") is False


def test_notify_triggers_activated(qapp: QCoreApplication) -> None:
    name = f"awm-test-{uuid.uuid4().hex}"
    server = instance.InstanceServer(name=name)
    assert server.listen() is True
    spy = QSignalSpy(server.activated)
    try:
        # Windows 命名管道要求服务端事件循环在跑才能完成连接，所以客户端放到子线程，
        # 主线程负责处理服务端事件（真实使用时它们本来就是两个进程）
        result: list[bool] = []
        worker = threading.Thread(
            target=lambda: result.append(instance.notify_running_instance(2000, name=name))
        )
        worker.start()
        deadline = time.monotonic() + 5
        while worker.is_alive() and time.monotonic() < deadline:
            QCoreApplication.processEvents()
            time.sleep(0.01)
        worker.join(1)
        spy.wait(500) if spy.count() == 0 else None
        assert result == [True]
        assert spy.count() == 1
    finally:
        server.close()


def test_listen_twice_cleans_stale(qapp: QCoreApplication) -> None:
    name = f"awm-test-{uuid.uuid4().hex}"
    first = instance.InstanceServer(name=name)
    assert first.listen() is True
    first.close()
    second = instance.InstanceServer(name=name)
    try:
        assert second.listen() is True
    finally:
        second.close()
