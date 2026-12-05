"""表格辅助：统一风格的只读表格、按数值排序的单元格。

为什么需要 ``SortItem``：默认按文字排序会把 ``900×700`` 排在 ``1280×860`` 后面，
所以把“面积 / 时间戳”这类数值塞进 ``SORT_ROLE``，排序时优先比数值。
"""

from __future__ import annotations

from typing import Any

from PySide6.QtCore import Qt
from PySide6.QtGui import QColor, QFont
from PySide6.QtWidgets import QAbstractItemView, QHeaderView, QTableWidget, QTableWidgetItem

SORT_ROLE = Qt.ItemDataRole.UserRole + 1
INDEX_ROLE = Qt.ItemDataRole.UserRole


class SortItem(QTableWidgetItem):
    """按 ``SORT_ROLE`` 里的数值排序的单元格。"""

    def __lt__(self, other: QTableWidgetItem) -> bool:
        mine = self.data(SORT_ROLE)
        theirs = other.data(SORT_ROLE)
        if mine is not None and theirs is not None:
            try:
                return bool(mine < theirs)
            except TypeError:
                pass
        return super().__lt__(other)


def make_table(headers: list[str], *, row_height: int = 34) -> QTableWidget:
    """统一风格的只读表格：行分隔线、无网格、单选整行。"""
    table = QTableWidget(0, len(headers))
    table.setHorizontalHeaderLabels(headers)
    table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
    table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
    table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
    table.setAlternatingRowColors(False)
    table.setShowGrid(False)
    table.setWordWrap(False)
    table.verticalHeader().setVisible(False)
    table.verticalHeader().setDefaultSectionSize(row_height)
    table.horizontalHeader().setHighlightSections(False)
    return table


def table_item(
    text: str,
    sort_key: Any = None,
    tooltip: str = "",
    *,
    font: QFont | None = None,
    color: str | None = None,
) -> SortItem:
    """带排序键 / 提示 / 字体 / 颜色的单元格（颜色传 Token 值，不写死色值）。"""
    item = SortItem(text)
    if sort_key is not None:
        item.setData(SORT_ROLE, sort_key)
    if tooltip:
        item.setToolTip(tooltip)
    if font is not None:
        item.setFont(font)
    if color is not None:
        item.setForeground(QColor(color))
    return item


def read_only_table(table: QTableWidget) -> QTableWidget:
    """把表格变成纯展示（不可选、不抢焦点），用于状态类表格。"""
    table.setSelectionMode(QAbstractItemView.SelectionMode.NoSelection)
    table.setFocusPolicy(Qt.FocusPolicy.NoFocus)
    table.verticalHeader().setSectionResizeMode(QHeaderView.ResizeMode.Fixed)
    return table
