# 任务 33：`wm.vlm` 窗口标签器（可选插槽）

- **分支：** `feat/33-vlm`　**依赖：** #15（任务 30、32）
- **允许修改：** 新增 `src/wm/vlm.py`、`tests/test_vlm.py`；只读使用 `wm.classify`、`wm.types`

## 目标

只在内置规则无法判断时，对单窗口截图打标签，产出 `WindowTraits`。VLM 永远不输出坐标。

## 接口

```python
@dataclass(frozen=True)
class VlmConfig:
    base_url: str = "http://localhost:11434/v1"   # 本地 Ollama，OpenAI 兼容
    model: str = "qwen3.5:9b"
    api_key: str = "ollama"
    timeout_s: float = 8.0
    allow_cloud: bool = False                       # 云端总开关，默认关

def parse_label(text: str, *, source: str) -> WindowTraits | None: ...   # 纯函数，JSON 不合法返回 None
def downscale(image: "np.ndarray", max_side: int = 1024) -> "np.ndarray": ...
class VlmLabeler:
    def __init__(self, config: VlmConfig, cache_path: str | None = None, *, client: object | None = None) -> None: ...
    def label(self, win: WindowInfo, image: "np.ndarray", layout_sig: str) -> WindowTraits | None: ...
    def as_cache_lookup(self) -> Callable[[str, str], VlmCacheEntry | None]: ...   # 给 WindowClassifier 的 vlm_cache_lookup
```

- 输出契约（JSON Schema 约束）：`{"role_hint","shape","interaction","pane_count","confidence"}`，枚举值对应 `wm.types`；不匹配视为失败返回 `None`。
- 输入只含缩放到长边 ≤1024 的截图和进程名，**不含窗口标题**。
- **隐私闸门（代码强制）：** `is_local_only_process(win.process_name)` 为真时在截图前就拒绝，不调用任何后端；云端后端只有 `allow_cloud=True` 且窗口非仅本地时才可用；每次云端调用只记录时间与截图哈希。
- 缓存：按 `(app_id, layout_sig)`，有效期 7 天，SQLite 文件，写入前不含标题。
- 后端链：本地 Ollama → 云端百炼 Qwen → DeepSeek，同一个 `openai` 客户端换 `base_url/model/api_key`；超时或解析失败顺位降级，全部失败返回 `None`（管线用兜底特征继续）。关闭思考模式的参数因后端而异，需在设备上实测后写进注释。

## 测试（必须）

- [ ] `parse_label` 合法、缺字段、枚举越界、非 JSON 各一例
- [ ] 注入假 `client`：本地成功、本地超时转云端、全部失败返回 `None`
- [ ] **隐私：** 仅本地应用不触发截图与任何 `client` 调用（M15）；`allow_cloud=False` 时云端从不被调用
- [ ] 缓存命中不再调用 `client`，过期重新调用
- [ ] 手动（设备）：20 张真实截图的 role_hint 准确率、单张耗时、显存增量，写进 PR（M13、M14）

## 验收

- [ ] M13 ≥ 90%（规则命中的应用 100%）；M14 本地单张 ≤ 3 s；M15 = 0 次违规调用
