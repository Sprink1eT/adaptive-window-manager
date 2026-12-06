# 任务 00：共享类型与模块接口（串行，最先做）

- **分支：** `feat/00-interfaces`
- **依赖：** 无
- **阻塞：** 其余所有任务

## 目标

建立项目骨架和所有模块的公共接口，用空实现（`raise NotImplementedError`）占位，让后续任务可以并行开发而不互相等待。

## 要做的事

1. 完善 `pyproject.toml` 依赖（见 AGENTS.md 技术栈），`uv sync` 能成功。
2. 写 `src/wm/types.py`，至少包含：

```python
from dataclasses import dataclass
from enum import Enum

@dataclass(frozen=True)
class Rect:
    x: int; y: int; width: int; height: int      # 物理像素，可见边框

@dataclass(frozen=True)
class MonitorInfo:
    handle: int
    work_area: Rect          # 去掉任务栏后的区域
    dpi: int                 # 96 = 100%
    resolution: tuple[int, int]

@dataclass(frozen=True)
class WindowInfo:
    hwnd: int
    process_name: str        # 例如 "msedge.exe"
    class_name: str
    title: str
    rect: Rect
    monitor: MonitorInfo
    min_size: tuple[int, int] | None

class ProfileSource(Enum):
    AUTO = "auto"
    MANUAL = "manual"

class Anchor(Enum):
    KEEP = "keep"            # 保持左上角原位
    CENTER = "center"
    LEFT = "left"

@dataclass(frozen=True)
class ProfileKey:
    process_name: str
    class_name: str
    title_rule: str | None   # 例如浏览器按域名，None 表示不区分
    resolution: tuple[int, int]
    dpi: int

@dataclass
class Profile:
    key: ProfileKey
    width: int
    height: int
    anchor: Anchor
    source: ProfileSource
    score: float | None
    updated_at: float        # Unix 时间戳
```

3. 为每个模块写接口文件，签名如下（可补充文档字符串，不要改签名）：

```python
# wm/winapi.py
def enable_dpi_awareness() -> None: ...
def get_foreground_window() -> WindowInfo | None: ...
def get_window_info(hwnd: int) -> WindowInfo: ...
def list_visible_windows() -> list[WindowInfo]: ...
def set_window_rect(hwnd: int, rect: Rect) -> None: ...   # rect 为可见边框
def get_monitor_for_window(hwnd: int) -> MonitorInfo: ...

class UndoStack:   # 每次操作前 push 受影响窗口的原始矩形与 showCmd
    def push(self, windows: list[WindowInfo]) -> None: ...
    def pop_and_restore(self) -> bool: ...                  # 栈空返回 False

# wm/store.py
class ProfileStore:
    def __init__(self, db_path: str) -> None: ...
    def get(self, key: ProfileKey) -> Profile | None: ...   # MANUAL 优先于 AUTO
    def put(self, profile: Profile) -> None: ...
    def delete(self, key: ProfileKey, source: ProfileSource | None = None) -> None: ...
    def list_all(self) -> list[Profile]: ...
    def export_json(self, path: str) -> None: ...
    def import_json(self, path: str) -> int: ...            # 返回导入条数

def make_key(win: WindowInfo) -> ProfileKey: ...

# wm/hotkey.py
class HotkeyManager:   # 基于 RegisterHotKey，在 Qt 事件循环中工作
    def register(self, name: str, combo: str, callback: Callable[[], None]) -> bool: ...
    def unregister_all(self) -> None: ...

# wm/capture.py
def capture_window(hwnd: int) -> "np.ndarray": ...          # BGR，可见边框区域

# wm/uia.py
@dataclass
class UiaSignals:
    has_h_scrollbar: bool
    h_view_pct: float | None      # 0–100，ScrollPattern.HorizontalViewSize
    v_view_pct: float | None
    truncated_text_count: int
    element_count: int
def read_signals(hwnd: int, timeout_s: float = 0.5) -> UiaSignals: ...

# wm/scorer.py
@dataclass
class ScoreInput:
    rect: Rect
    uia: UiaSignals | None
    image: "np.ndarray | None"
    prev_image: "np.ndarray | None"     # 上一个候选的截图，用于判断布局突变
def score(inp: ScoreInput) -> tuple[float, dict[str, float]]: ...   # 总分 + 各项明细；被判为“裁掉了”时总分为 -inf

# wm/prober.py
class Prober:
    def probe(self, win: WindowInfo, cancel: "threading.Event") -> Profile | None: ...
```

4. `tests/test_types.py`：最小测试，保证包可导入。

## 验收标准

- [ ] `uv sync && uv run pytest` 通过
- [ ] `uv run ruff check .` 无错误
- [ ] 每个接口函数都有中文文档字符串，说明参数、返回值和单位
