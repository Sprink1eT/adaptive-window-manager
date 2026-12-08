# 能力 B：多窗口自动排布设计（仓库副本，2026-12-06）

> 在线完整版（含调研、示意图、指标表）：https://claude.ai/artifact/18FrhJwjP4WQ5wikoRauCc 。本文件是 Agent 开工所需的最小集合；两者冲突以在线版较新者为准，并同步本文件。

## 一句话

把能力 A 测出的“每个应用不塌缩的宽度档位”当作硬约束，用确定性的**切分树求解器**在工作区里摆放 3–5 个窗口；VLM 和使用习惯只提供“角色标签与权重”，**绝不输出坐标**。

## 八条原则

1. 几何归算法，理解归模型；求解器是纯函数，同输入同输出，不 import Windows / Qt。
2. 能力 A 的最小档位是硬约束（多栏应用不降栏、终端 ≥120 列、浏览器不低于 compact）。放不下就进“叠放格”，不挤塌。
3. 不超过饱和宽度；多余空间留白并聚成整块（`SlackStrategy.COMPACT_CENTER`，可切 `FILL`）。
4. 稳定优先：窗口集合没变就不动；用户 30 s 内手动动过的窗口不碰；新增窗口优先只动自己和空闲区。
5. 先预览再应用，随时整组撤销；自动触发默认关闭。
6. 可解释：每个候选带一句“为什么这样排”和各代价项。
7. 逐层降级：规则 → VLM → 用户覆盖；任何一层缺失管线仍可用。
8. 隐私默认本地：微信等 `PrivacyLevel.LOCAL_ONLY` 应用不截图、不上云、标题不写日志。

## 数据流

`枚举窗口(winapi)` → `WindowClassifier`（用户覆盖→内置规则→VLM 缓存→兜底）→ `EnvelopeProvider`（档位+高度规则）→ 角色修正与权重 → `solve(ArrangeRequest)` → `ArrangePlan`（Top-3 `LayoutCandidate`）→ 预览浮层（幽灵框，Tab 切换/Enter 应用/Esc 取消）→ `apply`（整组压撤销栈、先缩后放、`DeferWindowPos` 批量、回读校验、最多 2 轮重解）→ 场景记忆/偏好学习。

共享类型都在 `wm.types`（`WindowTraits`、`SizeEnvelope`、`ArrangeRequest`、`LayoutCandidate`、`ArrangePlan` 等），管线与插槽协议在 `wm.arrange.pipeline`。

## 求解器要点（已在 PR #15 实现）

候选结构 = 切分树（n≤5 全枚举，更多用束搜索，>8 进叠放格）；自底向上用 Pareto 形状曲线判可行，自顶向下“倒水”分配剩余空间并吸附到工作区高度的 1/2、2/3、1/3；代价 = shortfall、growth、role_order、aspect、eccentricity、adjacency、free_space、edge_dock、alignment、stability、preference（权重见 `ArrangeWeights`）；无解时松弛阶梯：0 偏好档 → 1 放宽软门槛 → 2 最低权重窗口并入叠放格 → 3 原位不动并提示。

## 评估指标（初始目标，`python -m wm.arrange.bench`）

M1 硬约束违例 = 0；M2 偏好档满足率 ≥85%；M3 空间利用率 ≥60%（≥4 窗口）；M4 空白连续度 ≥0.7；M5 主角面积占比 ≥0.35；M6 长宽比偏差 ≤0.15；M7 对齐率 ≥90%；**M8 无关变化位移 ≤8 px**；M9 确定性 100%；M10 求解 p95 ≤100 ms（n≤5）；M11 热键→预览 ≤300 ms；M12 回读重解成功率 ≥95%；M13 角色标签准确率 ≥90%；M14 本地 VLM ≤3 s 且与云端差 ≤15 个百分点；M15 仅本地应用上云次数 = 0；M16 学习收敛 ≥80%；M17 重置正确；M18 一周接受率 ≥70%；M19 撤销率 ≤15%。

## 当前进度

- 核心求解与基准在 [#15](https://github.com/Sprink1eT/adaptive-window-manager/pull/15) 实现。早期 M8 稳定性与黄金用例校准由任务 40 处理，经 [#21](https://github.com/Sprink1eT/adaptive-window-manager/pull/21) 进入主分支。
- 批量应用与撤销、视觉标签、偏好学习、主程序接入和排布预览均已合并，分别见 [#17](https://github.com/Sprink1eT/adaptive-window-manager/pull/17)、[#20](https://github.com/Sprink1eT/adaptive-window-manager/pull/20)、[#19](https://github.com/Sprink1eT/adaptive-window-manager/pull/19)、[#27](https://github.com/Sprink1eT/adaptive-window-manager/pull/27)、[#28](https://github.com/Sprink1eT/adaptive-window-manager/pull/28)。
- 叠放切换过渡、悬停预览和阶梯几何已合并，见 [#42](https://github.com/Sprink1eT/adaptive-window-manager/pull/42) 与 [#40](https://github.com/Sprink1eT/adaptive-window-manager/pull/40)。现阶段的排布预览升级和真机验收见 [v0.3 任务索引](../tasks/README.md)。
- 在 Windows 对 `6429e15` 运行 `uv run python -m wm.arrange.bench`，21/21 场景通过，M1 为 0、M8 为 0.0 px、总体 M2 为 95%。田字黄金用例的 M2 为 58%，受该场景的工作区和终端最小尺寸限制，见 [用例说明](../../src/wm/arrange/scenarios/01_golden_tianzi.json)。
