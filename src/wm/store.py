"""窗口尺寸配置（Profile）的本地持久化缓存接口。

底层使用标准库 sqlite3 存储，支持按应用与显示环境读写、手动偏好覆盖自动探测，
以及 JSON 格式的导入导出。具体实现位于任务 02。
"""

from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from wm.types import Profile, ProfileKey, ProfileSource, WindowInfo


class ProfileStore:
    """基于本地 SQLite 的窗口尺寸配置存储库。"""

    def __init__(self, db_path: str) -> None:
        """初始化配置存储库并准备数据库表结构。

        Args:
            db_path: SQLite 数据库文件路径；传入 ``":memory:"`` 可用于单元测试。

        Returns:
            None。
        """
        raise NotImplementedError

    def get(self, key: ProfileKey) -> Profile | None:
        """按缓存键查询最匹配的窗口尺寸配置。

        当同一键同时存在手动保存（``MANUAL``）和自动探测（``AUTO``）记录时，
        必须优先返回手动偏好。

        Args:
            key: 包含进程名、类名、标题规则、分辨率（物理像素）与 DPI 的缓存键。

        Returns:
            命中的 ``Profile``；若无匹配记录则返回 ``None``。
        """
        raise NotImplementedError

    def put(self, profile: Profile) -> None:
        """写入或更新一条窗口尺寸配置记录。

        同一 ``(key, source)`` 组合存在旧记录时执行覆盖更新，不会互相覆盖不同来源
        （如 ``AUTO`` 不会覆盖已有的 ``MANUAL``）。

        Args:
            profile: 待保存的配置对象（宽高单位为物理像素，``updated_at`` 为 Unix 秒级时间戳）。

        Returns:
            None。
        """
        raise NotImplementedError

    def delete(self, key: ProfileKey, source: ProfileSource | None = None) -> None:
        """删除指定缓存键对应的配置记录。

        Args:
            key: 目标缓存键。
            source: 指定仅删除某来源（``AUTO`` 或 ``MANUAL``）的记录；
                为 ``None`` 时删除该键下所有来源的记录。

        Returns:
            None。
        """
        raise NotImplementedError

    def list_all(self) -> list[Profile]:
        """列出数据库中保存的全部窗口尺寸配置。

        Returns:
            全部 ``Profile`` 记录组成的列表。
        """
        raise NotImplementedError

    def export_json(self, path: str) -> None:
        """将全部配置记录导出为可读的 UTF-8 JSON 文件。

        Args:
            path: 目标 JSON 文件路径。

        Returns:
            None。
        """
        raise NotImplementedError

    def import_json(self, path: str) -> int:
        """从 JSON 文件导入配置记录并合并写入当前数据库。

        Args:
            path: 源 JSON 文件路径。

        Returns:
            本次成功导入的配置条数（单位：条）。
        """
        raise NotImplementedError


def make_key(win: WindowInfo) -> ProfileKey:
    """根据窗口信息生成规范化的配置缓存键。

    负责提取规范化进程名、窗口类名、可选标题规则（如浏览器站点区分），并绑定
    所在显示器的物理分辨率与 DPI。

    Args:
        win: 目标窗口快照信息。

    Returns:
        生成的不可变 ``ProfileKey`` 对象。
    """
    raise NotImplementedError
