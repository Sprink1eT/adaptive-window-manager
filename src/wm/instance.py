"""单实例“激活”通道：第二次启动时唤醒已运行的实例。

为什么用 QLocalServer：它在 Windows 上就是命名管道，同用户内无需端口、
无需防火墙授权，且与 Qt 事件循环天然集成（信号槽，不用额外线程）。
"""

from __future__ import annotations

import getpass
import hashlib
import logging
from typing import Final

from PySide6.QtCore import QObject, Signal
from PySide6.QtNetwork import QLocalServer, QLocalSocket

logger = logging.getLogger(__name__)

MESSAGE_SHOW: Final[bytes] = b"show"
# 安装/卸载程序用它请求“优雅退出”，而不是直接强杀进程（强杀会跳过探测中的窗口还原）。
MESSAGE_QUIT: Final[bytes] = b"quit"


def _server_name() -> str:
    """服务名带用户名：同一台机器多用户（如快速切换用户）同时运行时互不冲突。"""
    try:
        user = getpass.getuser()
    except (OSError, KeyError):
        user = "unknown"
    # 用户名可能是中文，直接替换非法字符会让不同用户撞名，所以取哈希
    safe = hashlib.sha1(user.encode("utf-8")).hexdigest()[:12]
    return f"AdaptiveWM-activate-{safe}"


SERVER_NAME: Final[str] = _server_name()


class InstanceServer(QObject):
    """已运行实例一侧：监听请求，"show" 发出 ``activated``，"quit" 发出 ``quit_requested``。"""

    activated = Signal()
    quit_requested = Signal()

    def __init__(self, parent: QObject | None = None, name: str = SERVER_NAME) -> None:
        super().__init__(parent)
        self._name = name
        self._server = QLocalServer(self)
        self._server.newConnection.connect(self._on_new_connection)
        # 保存仍在读取中的 socket，避免被垃圾回收
        self._sockets: list[QLocalSocket] = []

    def listen(self) -> bool:
        """开始监听；先 removeServer 清掉上次崩溃遗留的同名文件（Unix 下会残留）。"""
        QLocalServer.removeServer(self._name)
        ok = self._server.listen(self._name)
        if not ok:
            logger.warning("单实例激活通道监听失败：%s", self._server.errorString())
        return ok

    def close(self) -> None:
        """停止监听并断开所有连接。"""
        self._server.close()
        for sock in list(self._sockets):
            sock.disconnectFromServer()
        self._sockets.clear()

    def _on_new_connection(self) -> None:
        while (sock := self._server.nextPendingConnection()) is not None:
            self._sockets.append(sock)
            sock.readyRead.connect(lambda s=sock: self._on_ready_read(s))
            sock.disconnected.connect(lambda s=sock: self._drop(s))
            # 客户端可能在连接建立前就已写入，主动读一次避免漏消息
            if sock.bytesAvailable() > 0:
                self._on_ready_read(sock)

    def _on_ready_read(self, sock: QLocalSocket) -> None:
        while sock.canReadLine():
            line = bytes(sock.readLine().data()).strip()
            if line == MESSAGE_SHOW:
                self.activated.emit()
            elif line == MESSAGE_QUIT:
                self.quit_requested.emit()

    def _drop(self, sock: QLocalSocket) -> None:
        if sock in self._sockets:
            self._sockets.remove(sock)
        sock.deleteLater()


def notify_running_instance(
    timeout_ms: int = 500, name: str = SERVER_NAME, message: bytes = MESSAGE_SHOW
) -> bool:
    """新进程一侧：连接已运行实例并发送 ``message``（默认 "show"）；成功返回 True。

    为什么用阻塞等待：此时新进程马上要退出，没有事件循环可用，
    且超时很短（默认 500 ms），不会造成可感知的卡顿。
    """
    sock = QLocalSocket()
    sock.connectToServer(name)
    if not sock.waitForConnected(timeout_ms):
        return False
    sock.write(message + b"\n")
    ok = sock.waitForBytesWritten(timeout_ms)
    sock.disconnectFromServer()
    if sock.state() != QLocalSocket.LocalSocketState.UnconnectedState:
        sock.waitForDisconnected(timeout_ms)
    return ok
