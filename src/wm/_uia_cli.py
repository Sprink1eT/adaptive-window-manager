"""可选的 UIA 自测 CLI；保持 argparse 和 Win32 延迟导入。"""

from __future__ import annotations

import functools
import time
from collections.abc import Callable
from typing import Protocol

from wm._uia_signals import (
    _CT_SCROLLBAR,
    NodeInfo,
    _looks_truncated,
    _pick_main_area,
    _view_pct,
)
from wm._uia_worker import Walker, _Collector, _ReadResult
from wm.types import Rect


class _WalkerWithWake(Protocol):
    def __call__(
        self, hwnd: int, collector: _Collector, max_depth: int, *, wake_chromium: bool = True
    ) -> None: ...


_CONTROL_TYPE_NAMES = {
    50000: "Button",
    50002: "CheckBox",
    50003: "ComboBox",
    50004: "Edit",
    50005: "Hyperlink",
    50006: "Image",
    50007: "ListItem",
    50008: "List",
    50009: "Menu",
    50010: "MenuBar",
    50011: "MenuItem",
    50014: "ScrollBar",
    50018: "Tab",
    50019: "TabItem",
    50020: "Text",
    50021: "ToolBar",
    50023: "Tree",
    50024: "TreeItem",
    50025: "Custom",
    50026: "Group",
    50028: "DataGrid",
    50029: "DataItem",
    50030: "Document",
    50032: "Window",
    50033: "Pane",
    50036: "Table",
}


def _format_pct(value: float | None) -> str:
    return "None" if value is None else f"{value:.1f}%"


def _format_node(node: NodeInfo, *, is_main: bool) -> str:
    """把一个“值得关注”的控件格式化成一行，供 --dump 打印。"""
    tags = []
    if is_main:
        tags.append("MAIN")
    if node.has_scroll_pattern:
        tags.append("SCROLL")
    if node.control_type == _CT_SCROLLBAR:
        orient = {1: "H", 2: "V"}.get(node.orientation, "?")
        tags.append(f"SCROLLBAR-{orient}")
    if _looks_truncated(node):
        tags.append("TRUNC")
    ct = _CONTROL_TYPE_NAMES.get(node.control_type, str(node.control_type))
    r = node.rect
    rect = f"({r.x},{r.y} {r.width}x{r.height})" if r is not None else "(无边框)"
    line = f"[{'/'.join(tags)}] depth={node.depth} {ct} class={node.class_name!r} rect={rect}"
    if node.has_scroll_pattern:
        line += (
            f" H={'可滚' if node.h_scrollable else '不可滚'}"
            f" {_format_pct(_view_pct(node.h_scrollable, node.h_view_size))}"
            f" V={'可滚' if node.v_scrollable else '不可滚'}"
            f" {_format_pct(_view_pct(node.v_scrollable, node.v_view_size))}"
        )
    name = node.name.strip().replace("\n", " ")
    if name:
        line += f" name={name[:60]!r}"
    return line


def _is_interesting(node: NodeInfo) -> bool:
    return node.has_scroll_pattern or node.control_type == _CT_SCROLLBAR or _looks_truncated(node)


def _parse_hwnd_arg(text: str) -> int:
    """解析十进制或 0x 十六进制的窗口句柄；格式不对时返回 0（由调用方提示用户）。"""
    try:
        return int(text.strip(), 0)
    except ValueError:
        return 0


def _cli_main(
    argv: list[str] | None,
    *,
    max_depth: int,
    available: Callable[[], bool],
    read: Callable[[int, float, int, Walker, Rect | None], _ReadResult],
    walk: _WalkerWithWake,
) -> int:
    """命令行自测：读取指定窗口（默认前台窗口）的 UIA 信号并打印。"""
    import argparse

    parser = argparse.ArgumentParser(
        prog="python -m wm.uia",
        description="UI Automation 结构信号自测工具（坐标单位：物理像素）",
    )
    parser.add_argument("--hwnd", help="目标窗口句柄（十进制或 0x 十六进制）；省略则读取前台窗口")
    parser.add_argument(
        "--delay", type=float, default=3.0, help="省略 --hwnd 时，等待几秒再读前台窗口（默认 3）"
    )
    parser.add_argument("--timeout", type=float, default=0.5, help="单次读取超时，秒（默认 0.5）")
    parser.add_argument("--max-depth", type=int, default=max_depth, help="遍历深度上限（默认 12）")
    parser.add_argument(
        "--repeat",
        type=int,
        default=2,
        help="连续读取次数（默认 2：Chromium/Electron 首次唤醒往往第二次才生效）",
    )
    parser.add_argument("--gap", type=float, default=1.0, help="两次读取之间的间隔，秒（默认 1）")
    parser.add_argument(
        "--dump", type=int, default=0, metavar="N", help="打印最后一次读取中前 N 个值得关注的控件"
    )
    parser.add_argument("--no-wake", action="store_true", help="不发送 Chromium 无障碍唤醒消息")
    args = parser.parse_args(argv)

    # 先校验参数再导入 wm.winapi：参数写错时给出友好提示，而不是一大段异常堆栈
    hwnd = 0
    if args.hwnd:
        hwnd = _parse_hwnd_arg(args.hwnd)
        if hwnd <= 0:
            print(
                f"--hwnd 参数无效：{args.hwnd!r}，应为大于 0 的十进制或 0x 十六进制整数"
                "（示例：--hwnd 0x1A2B3C 或 --hwnd 1715004）"
            )
            return 2

    from wm.winapi import enable_dpi_awareness, get_foreground_window, get_window_info

    # 必须在导入 uiautomation 之前启用 Per-Monitor V2，否则坐标可能被系统缩放
    enable_dpi_awareness()

    if not hwnd:
        print(f"请在 {args.delay:g} 秒内切换到要测试的窗口……", flush=True)
        time.sleep(max(0.0, args.delay))
        fg = get_foreground_window()
        if fg is None:
            print("没有找到可用的前台窗口。")
            return 1
        hwnd = fg.hwnd

    try:
        info = get_window_info(hwnd)
    except (OSError, ValueError) as exc:
        print(
            f"无法读取窗口 0x{hwnd:X}：{exc}"
            "（窗口可能已关闭，可用 python -m wm.winapi --list 查看）"
        )
        return 1
    r = info.rect
    print(
        f"hwnd=0x{hwnd:08X} | process={info.process_name or '<unknown>'} | "
        f"class={info.class_name} | visible=({r.x}, {r.y}, {r.width}x{r.height}) | "
        f"dpi={info.monitor.dpi} | title={info.title}"
    )

    if not available():
        print("UI Automation 不可用（需要 Windows 并安装 uiautomation 包）。")
        return 1

    walker: Walker = functools.partial(walk, wake_chromium=not args.no_wake)
    result: _ReadResult | None = None
    for i in range(max(1, args.repeat)):
        if i > 0:
            time.sleep(max(0.0, args.gap))
        started = time.perf_counter()
        result = read(hwnd, args.timeout, args.max_depth, walker, info.rect)
        elapsed_ms = (time.perf_counter() - started) * 1000
        s = result.signals
        wake = result.info.get("chromium_wake", "-")
        print(
            f"第 {i + 1} 次: has_h_scrollbar={s.has_h_scrollbar} | "
            f"h_view_pct={_format_pct(s.h_view_pct)} | v_view_pct={_format_pct(s.v_view_pct)} | "
            f"truncated_text_count={s.truncated_text_count} | element_count={s.element_count} | "
            f"timed_out={s.timed_out} | 耗时={elapsed_ms:.0f} ms | chromium_wake={wake}"
        )

    if args.dump > 0 and result is not None:
        main = _pick_main_area([n for n in result.nodes if not n.is_offscreen], info.rect)
        interesting = [n for n in result.nodes if _is_interesting(n)]
        shown = min(args.dump, len(interesting))
        print(f"值得关注的控件共 {len(interesting)} 个，显示前 {shown} 个：")
        for node in interesting[: args.dump]:
            print("  " + _format_node(node, is_main=node is main))
        if main is None:
            print("  （没有找到带 ScrollPattern 的可见控件：h_view_pct / v_view_pct 为 None）")
    return 0
