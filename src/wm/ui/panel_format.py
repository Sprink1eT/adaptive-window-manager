"""设置面板用的格式化纯函数：时长 / 时间 / 尺寸 / 状态文案 / 组合键互转。

为什么单独成模块：这些逻辑不需要任何窗口，拆出来后单元测试可以直接断言字符串，
面板代码里只剩“摆控件”，更容易读。组合键转换只用到 ``QKeySequence`` 这个值类型，
不需要 ``QApplication``，所以在 Linux offscreen 下也能直接测。
"""

from __future__ import annotations

import time
from typing import Final

from PySide6.QtGui import QKeySequence

# ProbeRecord.status → 中文（未知状态原样返回，避免新增状态时面板直接报错）
STATUS_TEXTS: Final[dict[str, str]] = {
    "ok": "已适配",
    "cancelled": "已取消",
    "no_feasible": "没有更小尺寸",
    "minimized": "窗口已最小化",
    "failed": "出错",
}

EMPTY_TEXT: Final[str] = "—"


def format_duration(seconds: float) -> str:
    """把秒数写成人话：``45 秒`` / ``3 分 5 秒`` / ``2 小时 3 分`` / ``1 天 4 小时``。

    只保留最高的两级，因为“已运行 1 天 4 小时 3 分 12 秒”没人会逐位读。
    """
    total = max(0, int(seconds))
    days, rest = divmod(total, 86400)
    hours, rest = divmod(rest, 3600)
    minutes, secs = divmod(rest, 60)
    if days:
        return f"{days} 天 {hours} 小时"
    if hours:
        return f"{hours} 小时 {minutes} 分"
    if minutes:
        return f"{minutes} 分 {secs} 秒"
    return f"{secs} 秒"


def format_elapsed(seconds: float) -> str:
    """探测耗时：不足 10 秒保留一位小数（``2.3 秒``），否则取整。"""
    if seconds < 0:
        return EMPTY_TEXT
    if seconds < 10:
        return f"{seconds:.1f} 秒"
    return format_duration(seconds)


def format_timestamp(ts: float, now: float | None = None) -> str:
    """时间戳 → 本地时间：当天只显示 ``14:03:21``，否则 ``07-21 14:03``，跨年带年份。"""
    if ts <= 0:
        return EMPTY_TEXT
    current = time.time() if now is None else now
    local = time.localtime(ts)
    today = time.localtime(current)
    if local.tm_year != today.tm_year:
        return time.strftime("%Y-%m-%d %H:%M", local)
    if (local.tm_mon, local.tm_mday) == (today.tm_mon, today.tm_mday):
        return time.strftime("%H:%M:%S", local)
    return time.strftime("%m-%d %H:%M", local)


def format_size(size: tuple[int, int] | None) -> str:
    """``(1280, 860)`` → ``1280×860``；没有则显示破折号。"""
    if size is None:
        return EMPTY_TEXT
    return f"{size[0]}×{size[1]}"


def format_size_change(original: tuple[int, int] | None, best: tuple[int, int] | None) -> str:
    """``原尺寸 → 新尺寸``；失败 / 取消时没有新尺寸，只显示原尺寸。"""
    if original is None and best is None:
        return EMPTY_TEXT
    if best is None:
        return format_size(original)
    return f"{format_size(original)} → {format_size(best)}"


def format_resolution_dpi(resolution: tuple[int, int], dpi: int) -> str:
    """``2560×1440 @144 DPI``：缓存键里同时有分辨率和 DPI，两者一起看才不会认错环境。"""
    return f"{format_size(resolution)} @{dpi} DPI"


def format_status(status: str) -> str:
    """探测结果代码 → 中文。"""
    return STATUS_TEXTS.get(status, status)


def format_source(source_value: str) -> str:
    """``ProfileSource.value`` → 中文（auto=自动，manual=手动）。"""
    return "手动" if source_value == "manual" else "自动"


# Anchor.value → 中文（配置库详情面板与屏幕占比预览共用）
ANCHOR_TEXTS: Final[dict[str, str]] = {
    "keep": "保持原位",
    "center": "居中",
    "left": "贴左",
}


def format_anchor(anchor_value: str) -> str:
    """``Anchor.value`` → 中文（未知值原样返回）。"""
    return ANCHOR_TEXTS.get(anchor_value, anchor_value)


def format_area_ratio(width: int, height: int, resolution: tuple[int, int]) -> str:
    """窗口占屏幕面积比，例如 ``占屏 29.8%``；分辨率异常时显示破折号。"""
    res_w, res_h = resolution
    area = res_w * res_h
    if area <= 0 or width <= 0 or height <= 0:
        return EMPTY_TEXT
    return f"占屏 {width * height / area * 100:.1f}%"


def format_dpi_scale(dpi: int) -> str:
    """DPI → 缩放百分比，例如 ``144 DPI`` → ``150%``（96 DPI 为 100%）。"""
    if dpi <= 0:
        return EMPTY_TEXT
    return f"{round(dpi / 96 * 100)}%"


def format_steps(steps: int) -> str:
    return str(steps) if steps > 0 else EMPTY_TEXT


def sequence_to_combo(sequence: QKeySequence) -> str:
    """``QKeySequence`` → ``Ctrl+Alt+F``。

    用 ``PortableText``（与系统语言、平台无关的英文名）：保存到 settings.json 的
    字符串必须能被 ``wm.hotkey.parse_hotkey`` 解析，不能是本地化文字。
    只取第一个组合：全局热键不支持“和弦”（Ctrl+K, Ctrl+C）。
    """
    if sequence.isEmpty():
        return ""
    text = sequence.toString(QKeySequence.SequenceFormat.PortableText)
    # 多个组合以 ", " 分隔，取第一个
    return text.split(",")[0].strip()


def combo_to_sequence(combo: str) -> QKeySequence:
    """``Ctrl+Alt+F`` → ``QKeySequence``；空字符串得到空序列。"""
    if not combo.strip():
        return QKeySequence()
    return QKeySequence(combo, QKeySequence.SequenceFormat.PortableText)


def normalize_combo(combo: str) -> str:
    """规范化组合键写法（``ctrl + alt + f`` → ``Ctrl+Alt+F``），无法识别时原样返回。"""
    seq = combo_to_sequence(combo)
    text = sequence_to_combo(seq)
    return text or combo.strip()
