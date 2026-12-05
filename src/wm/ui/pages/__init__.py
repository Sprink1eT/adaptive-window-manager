"""主控制台的四个页面：概览与状态 / 应用配置库 / 规则与策略 / 通用与快捷键。

每个页面只通过 ``wm.status.PanelBackend`` 与应用交互，不直接碰 winapi / store，
所以 Linux offscreen 下用假 backend 就能完整测试。
"""

from __future__ import annotations
