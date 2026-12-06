"""设置面板的各个页面（概览 / 配置库 / 规则与策略 / 通用与快捷键）及其共用部件。

窗口外壳在 ``wm.ui.settings_window``；页面只负责“摆控件 + 渲染数据”，
对后端的调用（删除、重新探测、保存设置）由窗口通过回调完成，页面本身不持有 ``PanelBackend``。
响应式断点见 ``wm.ui.pages.common``。
"""

from wm.ui.pages.common import layout_tier
from wm.ui.pages.general import GeneralPage
from wm.ui.pages.overview import OverviewPage
from wm.ui.pages.profiles import ProfilesPage
from wm.ui.pages.rules import RulesPage

__all__ = ["GeneralPage", "OverviewPage", "ProfilesPage", "RulesPage", "layout_tier"]
