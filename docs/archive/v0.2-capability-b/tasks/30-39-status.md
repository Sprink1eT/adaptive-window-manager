# 任务 30–36：已完成（PR #15，Agy）

| 任务 | 内容 | 状态 |
| --- | --- | --- |
| 30 接口 | `wm.types` 增补类型、`wm.arrange.geom`、`wm.arrange.pipeline` 空操作管线 | 完成 |
| 31 包络 | `wm.envelope`、`TierProber` 导出档位、`store.py` 增表 | 完成 |
| 32 分类 | `wm.classify` 四级查找、角色修正、权重 | 完成 |
| 35 求解器 | `wm.arrange.search` + `wm.arrange.cost` | 完成，**待修 M8** |
| 36 基准 | `wm.arrange.metrics`、`bench`、17 个场景 JSON、SVG 导出 | 完成 |

## 合并 #15 前后要补的缺陷（由任务 40 处理）

1. 场景 `12_stability_add_ambient`：新增一个背景窗口后其余窗口平均位移 449.8 px，远超 M8 ≤ 8 px。原则 4（稳定优先）没有真正生效：`previous_rects` 的 stability 代价需要压过无关的结构变化，并且新窗口应优先只占空闲区。
2. 黄金用例 `01_golden_tianzi` 的 M2 只有 58%，核对是 shortfall 计算还是场景期望的问题。
3. 全量 `pytest` 在没有 libEGL 的 Linux 上会因 PySide6 导入失败而中断收集（`main` 上同样如此，不是 #15 引入）；CI 若在 Linux 跑，需要 `QT_QPA_PLATFORM=offscreen` 并安装 libegl1，或把 Qt 测试标记为 Windows 专用。

# 任务 40：修复求解器稳定性与黄金用例

- **分支：** `fix/40-solver-stability`　**依赖：** #15 合并
- **允许修改：** `src/wm/arrange/search.py`、`src/wm/arrange/cost.py`、`src/wm/arrange/scenarios/`、对应测试
- **验收：** bench 汇总 17/17 PASS 且 M8 ≤ 8 px；M2 ≥ 85%（或在场景里写明为何不可达）；其余场景指标不退化；新增“集合不变重复求解结果相同”“增删一个背景窗口只动该窗口与空闲区”两个测试。
