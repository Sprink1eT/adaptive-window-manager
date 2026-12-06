# 任务 34：`wm.learn` 前台追踪、场景记忆与权重学习（可选插槽）

- **分支：** `feat/34-learn`　**依赖：** #15
- **允许修改：** 新增 `src/wm/learn.py`、`tests/test_learn.py`；可在 `src/wm/store.py` 之外另开 sqlite 文件 `learn.db`

## 目标

实现 `wm.arrange.pipeline.LearnerSlot`：`get_weights / get_associations / get_preferred_sides / get_scene_rects`，外加记录接口。全部可解释、可关闭、可一键清除。

## 接口

```python
class FocusTracker:                      # 纯逻辑核心，时间由参数传入
    def record_focus(self, app_id: str, now: float) -> None: ...
    def focus_share(self, now: float) -> dict[str, float]: ...        # 近 30 分钟停留占比（指数滑动平均）
    def association(self, a: str, b: str) -> float: ...              # 60 s 内互相切换，0–1
class WinEventFocusSource:               # Win32 薄封装，SetWinEventHook(EVENT_SYSTEM_FOREGROUND)，失败退回 500 ms 轮询
    def start(self, on_focus: Callable[[int], None]) -> None: ...
    def stop(self) -> None: ...
def scene_key(app_ids: Sequence[str], resolution: tuple[int, int], dpi: int) -> str: ...
class SceneMemory:                       # 存归一化（工作区比例）矩形 + 所选档位
    def put(self, key: str, rects: dict[str, tuple[float, float, float, float]]) -> None: ...
    def get(self, key: str) -> dict[str, tuple[float, float, float, float]] | None: ...
class WeightLearner:
    def update(self, chosen: LayoutCandidate, skipped: Sequence[LayoutCandidate]) -> ArrangeWeights: ...
    def reset(self) -> None: ...
class Learner(LearnerSlot): ...         # 组合以上，路径 %LOCALAPPDATA%\AdaptiveWM\learn.db
```

- 权重更新：`w ← w + η·(φ_skipped − φ_chosen)`，φ 取 `cost_breakdown`；每项裁剪到 `ArrangeWeights()` 默认值的 0.5–2 倍，并向默认值衰减。
- 应用先验：同一应用某侧边被确认 ≥5 次才生效，每天指数衰减。
- 信号优先级：显式操作（设为主角/锁定/排除）> 预览中选候选 > 应用后手动微调 > 默认接受（不计为正信号）。
- 只存 `app_id`、归一化矩形、计数、权重；**不存标题和截图**。提供 `clear_all()`。

## 测试（必须）

- [ ] 前台追踪：占比与关联度的数值用例（注入时间）
- [ ] 场景键与归一化往返；分辨率不同不命中
- [ ] **模拟用户（M16）：** 隐藏一组真实权重，用求解器产生候选，模拟用户 30 次选择，第一候选与用户一致率 ≥80% 且比初始高 ≥20 个百分点
- [ ] 重置后权重恢复默认（M17）；`clear_all()` 清空所有表
- [ ] 手动（设备）：`WinEventFocusSource` 切换窗口时有记录

## 验收

- [ ] M16、M17 通过；无标题或截图写入磁盘
