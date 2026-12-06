"""设置面板各页共用的小工具：响应式断点、表格、网格重排。

**响应式断点**（按设置窗口的宽度，单位逻辑像素）：

========  ===========  ============================================================
档位      窗口宽度     布局
========  ===========  ============================================================
wide      ≥ 1000       导航展开（220）、KPI 3 列、配置库主从左右双栏
medium    760 – 999    导航收起为图标（56）、KPI 2 列、配置库主从上下排
narrow    < 760        同 medium，KPI 1 列，次要表格列隐藏
========  ===========  ============================================================

为什么按“窗口宽度”而不是“内容宽度”：导航栏收起本身会改变内容宽度，按内容宽度判断会在临界点
来回抖动（收起 → 内容变宽 → 展开 → 内容变窄……）。窗口宽度只由用户拖动决定，判定是稳定的。
"""

from __future__ import annotations

from collections.abc import Sequence
from typing import Any, Final

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QAbstractItemView,
    QGridLayout,
    QHeaderView,
    QTableWidget,
    QTableWidgetItem,
    QWidget,
)

from wm.ui.tokens import SIZE, SPACE

TIER_WIDE: Final = "wide"
TIER_MEDIUM: Final = "medium"
TIER_NARROW: Final = "narrow"

# 断点：窗口宽度 ≥ BREAK_WIDE 为 wide；≥ BREAK_MEDIUM 为 medium；否则 narrow
BREAK_WIDE: Final = 1000
BREAK_MEDIUM: Final = 760

# 表格行高：控件高度 + 上下各 4 px，落在 4 px 栅格上（40）
TABLE_ROW_H: Final = SIZE["control_h"] + SPACE["sm"]

SORT_ROLE: Final = Qt.ItemDataRole.UserRole + 1
INDEX_ROLE: Final = Qt.ItemDataRole.UserRole


def layout_tier(width: int) -> str:
    """窗口宽度 → 布局档位 ``"wide"`` / ``"medium"`` / ``"narrow"``（纯函数，便于单测）。"""
    if width >= BREAK_WIDE:
        return TIER_WIDE
    if width >= BREAK_MEDIUM:
        return TIER_MEDIUM
    return TIER_NARROW


def grid_columns(tier: str, *, wide: int = 3, medium: int = 2, narrow: int = 1) -> int:
    """某个卡片网格在该档位下的列数（默认 KPI 卡的 3 / 2 / 1）。"""
    return {TIER_WIDE: wide, TIER_MEDIUM: medium}.get(tier, narrow)


def nav_compact(tier: str) -> bool:
    """导航栏是否收起为仅图标。"""
    return tier != TIER_WIDE


def master_detail_side_by_side(tier: str) -> bool:
    """配置库的主从视图是否左右并排（否则上下排）。"""
    return tier == TIER_WIDE


def reflow_grid(grid: QGridLayout, widgets: Sequence[QWidget], columns: int) -> None:
    """把 ``widgets`` 按 ``columns`` 列重新摆进 ``grid``（每列等宽）。

    只移动控件、不重建，所以控件状态（选中、输入）不受影响。
    """
    columns = max(1, columns)
    for widget in widgets:
        grid.removeWidget(widget)
    for col in range(grid.columnCount()):
        grid.setColumnStretch(col, 0)
    for i, widget in enumerate(widgets):
        grid.addWidget(widget, i // columns, i % columns)
    for col in range(columns):
        grid.setColumnStretch(col, 1)


class SortItem(QTableWidgetItem):
    """按 ``SORT_ROLE`` 里的值排序的表格项（默认按文字排序会把 "900" 排在 "1200" 后面）。"""

    def __lt__(self, other: QTableWidgetItem) -> bool:
        mine = self.data(SORT_ROLE)
        theirs = other.data(SORT_ROLE)
        if mine is not None and theirs is not None:
            try:
                return bool(mine < theirs)
            except TypeError:
                pass
        return super().__lt__(other)


def table_item(text: str, sort_key: Any = None, tooltip: str = "") -> QTableWidgetItem:
    """只读表格项；``tooltip`` 缺省时用文字本身（列被压窄出现省略号时仍能看到全文）。"""
    item = SortItem(text)
    if sort_key is not None:
        item.setData(SORT_ROLE, sort_key)
    item.setToolTip(tooltip or text)
    return item


def make_table(headers: list[str], *, stretch_column: int = 0) -> QTableWidget:
    """统一风格的只读表格。

    列宽策略：主列 ``Stretch`` 吃掉剩余空间，其他列 ``ResizeToContents`` 按内容定宽，
    这样任何宽度下数字列都完整显示；真的放不下时只有主列出现省略号（且有 tooltip）。
    """
    table = QTableWidget(0, len(headers))
    table.setHorizontalHeaderLabels(headers)
    table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
    table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
    table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
    table.setShowGrid(False)
    table.setWordWrap(False)
    table.setTextElideMode(Qt.TextElideMode.ElideRight)
    table.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
    table.setVerticalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
    # 鼠标点击不留焦点虚线框（键盘 Tab 仍可进入）
    table.setFocusPolicy(Qt.FocusPolicy.TabFocus)
    vheader = table.verticalHeader()
    vheader.setVisible(False)
    vheader.setSectionResizeMode(QHeaderView.ResizeMode.Fixed)
    vheader.setDefaultSectionSize(TABLE_ROW_H)
    header = table.horizontalHeader()
    header.setHighlightSections(False)
    header.setStretchLastSection(False)
    header.setDefaultAlignment(Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter)
    header.setSectionResizeMode(QHeaderView.ResizeMode.ResizeToContents)
    header.setSectionResizeMode(stretch_column, QHeaderView.ResizeMode.Stretch)
    return table


def table_height_for_rows(table: QTableWidget, rows: int) -> int:
    """恰好显示 ``rows`` 行（加表头）所需的高度，用于“不滚动、整体随页面滚动”的短表格。"""
    header_h = table.horizontalHeader().sizeHint().height()
    return header_h + TABLE_ROW_H * max(rows, 0) + 2 * table.frameWidth()


__all__ = [
    "BREAK_MEDIUM",
    "BREAK_WIDE",
    "INDEX_ROLE",
    "SORT_ROLE",
    "TABLE_ROW_H",
    "TIER_MEDIUM",
    "TIER_NARROW",
    "TIER_WIDE",
    "SortItem",
    "grid_columns",
    "layout_tier",
    "make_table",
    "master_detail_side_by_side",
    "nav_compact",
    "reflow_grid",
    "table_height_for_rows",
    "table_item",
]
