"""界面中文文案（纯函数 + 常量），集中放在一处方便统一修改措辞。"""

from __future__ import annotations

from wm.prober import area_reduction_pct
from wm.types import Rect

# 托盘气泡文案
MSG_PROBE_CANCELLED = "已取消探测，窗口已还原"
MSG_PROBE_NO_FEASIBLE = "没找到能装下内容的更小尺寸，窗口已还原"
MSG_PROBE_FAILED = "自动探测出错，窗口已还原，详情见日志"
MSG_PROBE_MINIMIZED = "窗口已最小化，请先还原再探测"
MSG_PROBE_PAUSED = "已暂停，恢复后才能自动探测"
MSG_PROBE_START_FAILED = "无法开始探测，请稍后重试"

# 微调卡片上的按键说明：方向键像拖动窗口右下角一样改尺寸
FINE_TUNE_HINT = (
    "← 变窄  → 变宽  ↑ 变矮  ↓ 变高（每次 10 px，按住 Shift 每次 1 px）\n"
    "Enter 保存为我的尺寸 · Esc 回到探测结果卡片"
)


def format_size(rect: Rect) -> str:
    """``1280×860``（物理像素，与 Ctrl+Alt+S 气泡的写法一致）。"""
    return f"{rect.width}×{rect.height}"


def format_change(original: Rect, new: Rect) -> str:
    """面积变化描述：``比原来小 23%`` / ``比原来大 5%`` / ``与原来大小相同``。"""
    pct = round(area_reduction_pct(original, new))
    if pct > 0:
        return f"比原来小 {pct}%"
    if pct < 0:
        return f"比原来大 {-pct}%"
    return "与原来大小相同"


def format_toast_text(original: Rect, new: Rect) -> str:
    """结果提示卡片主文案，例如 ``已适配 1280×860，比原来小 23%``。"""
    return f"已适配 {format_size(new)}，{format_change(original, new)}"


def format_progress_text(step: int, rect: Rect) -> str:
    """探测浮层小卡片文案，例如 ``正在测量 第 3 步 · 1280×860 · Esc 取消``。

    不显示总步数：探测常常提前结束（找到断点 / 时长上限），写“3/30”会让人以为还要很久。
    """
    if step <= 0:
        return f"准备测量 · {format_size(rect)} · Esc 取消"
    return f"正在测量 第 {step} 步 · {format_size(rect)} · Esc 取消"


def format_countdown(remaining_ms: int) -> str:
    """倒计时文案，例如 ``8 秒后自动保留``（向上取整，避免显示 0 秒）。"""
    seconds = max(0, (remaining_ms + 999) // 1000)
    return f"{seconds} 秒后自动保留"


def format_fine_tune_text(rect: Rect) -> str:
    """微调卡片主文案，例如 ``微调中 1280×860``。"""
    return f"微调中 {format_size(rect)}"
