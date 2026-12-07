"""wm.instance 的测试：模拟第二个进程通知主进程，并验证激活信号。"""

from __future__ import annotations

import os
import subprocess
import sys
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


def test_notify_triggers_activated() -> None:
    # 整个集成测试在子进程内运行，不把连接事件留给 pytest 后续的界面测试。
    result = subprocess.run(
        [sys.executable, __file__],
        capture_output=True,
        text=True,
        timeout=20,
        check=False,
    )
    assert result.returncode == 0, result.stdout + result.stderr


def _check_activation_between_processes() -> None:
    app = QApplication([])
    name = f"awm-test-{uuid.uuid4().hex}"
    server = instance.InstanceServer(name=name)
    # 子进程由 Python 直接执行，优化模式下也必须执行这些检查。
    if not server.listen():
        raise AssertionError(f"Instance server failed to listen on {name}")
    spy = QSignalSpy(server.activated)
    try:
        # 第二次启动发生在独立进程中，不能复用测试进程里的 Qt 状态。
        worker = subprocess.Popen(
            [
                sys.executable,
                "-c",
                "import sys; from PySide6.QtCore import QCoreApplication; "
                "from wm.instance import notify_running_instance; "
                "app = QCoreApplication([]); "
                "sys.exit(0 if notify_running_instance(2000, name=sys.argv[1]) else 1)",
                name,
            ],
        )
        try:
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                app.processEvents()
                if worker.poll() is not None and spy.count() != 0:
                    break
                if worker.poll() not in (None, 0):
                    break
                time.sleep(0.01)
            returncode = worker.poll()
            if returncode != 0:
                raise AssertionError(f"Activation client did not succeed (exit code: {returncode})")
            signal_count = spy.count()
            if signal_count != 1:
                raise AssertionError(f"Expected one activation signal, got {signal_count}")
        finally:
            if worker.poll() is None:
                worker.kill()
            worker.wait(timeout=5)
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


if __name__ == "__main__":
    _check_activation_between_processes()
