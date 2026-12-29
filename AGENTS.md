# 适窗 · 工作约定

适窗（Adaptive Window Manager）是 Windows 托盘应用。当前先验证单窗舒适尺寸与位置，见[产品路线与验收](docs/current/product.md)和 [ADR 0021](docs/decisions/0021-window-comfort.md)。主工程在 `app/`（Tauri 2 + Rust + React/TS），目录与本地/CI 检查命令见 [app/README.md](app/README.md) 与 [tauri-ci.yml](.github/workflows/tauri-ci.yml)。旧版 Python（`src/wm/`）已冻结，仅修严重问题。

任务与进度以 GitHub Issues/Milestones 为准，未合并进 `main` 的决定不算数。流程与角色分工按需查 [工作流](docs/process/workflow.md)、[角色](docs/process/ai-roles.md)、[模型选择](docs/process/model-tiers.md) 与 [文档索引](docs/README.md)。

## 交付与风险底线

- 单 Issue 单分支单写入者，单 PR 一件事：分支 `<类型>/<Issue号>-<模块>`，提交 `<模块>: <变更>`；以最新 `main` 为基线且只走 PR。
- 开工先核对 Issue 完成检查与时间盒；范围不清、改动他人接口或涉及产品取舍时先问。只改本任务，不顺手重构，新问题另开 Issue。
- 风险分档：L0（错字/常规补测）、L1（普通改动/流程文档）、L2（权限/隐私/真实写窗/焦点/热键/IPC 契约）。所有档位、契约变更和决策 ADR 都须非作者独立审核验收。通过[合并前核对](docs/process/workflow.md#完成的定义)后，总管交接 PR 和已审完整 SHA，**由用户逐单决定是否合并**。不自动合并、不排队。换头重验并重问。发布另需用户明确授权。
- **契约先行**：改前后端数据须先单独提 L2 PR（标题注明“契约变更”），只改 [IPC 契约](docs/tasks/77-ipc-contract.md) 与 `app/ui/src/ipc/fixtures/`，合并后再接线。
- PR 按 [模板](.github/pull_request_template.md) 写明关联 Issue（部分交付用 `Refs`，全完用 `Closes`）、风险档、改动、实际模型、验证结果与未验项；用户可见变化记入 [CHANGELOG](CHANGELOG.md)“未发布”段。
- 修错先复现并补纯逻辑回归测试；真机实测与验收清单见 [工作流](docs/process/workflow.md#真机验收)。

新 L0/L1 任务按[工作流](docs/process/workflow.md)试用[证据清单](docs/process/evidence.md)，在 Issue 和 PR 沿用完成检查与审查问题编号。

按[交付指南](docs/process/delivery.md)选择验证方法，交接前核冲突、未决审查和 CI。用户要求执行离线 Loop 时按[原生技能](.agents/skills/awm-offline-loop/SKILL.md)和[运行说明](docs/process/offline-loop.md)核对授权，遵守工作流，禁止在循环内联网跟踪。

用户明确要求在活跃会话中执行云端 L0/L1 连续开发批次并交付草稿 PR 时，使用 [awm-cloud-batch](.agents/skills/awm-cloud-batch/SKILL.md)。

## 按需判断与讲解

取舍用 `design-principles`，明确验收用 `project-goals`，查证或比较方案用 `empirical-research`。选所需的部分，沿用当前任务范围和[验证方法](docs/process/delivery.md)，不串行跑三套流程。改指令时见[本地预检与盲评](docs/process/decision-skills.md)。

已授权且范围清楚就自主完成与验证。重要交付先讲用户能做什么、实测和未验项，再指向真实函数或检查，用一组输入讲清一个分支和能抓住错误的测试。中文解释新术语，必要时对照 C。简单修改或只要结果时省略教学。

## 按需触发红线

- 涉及写窗、撤销、DPI/DWM、真机锁或隐私日志前，必读 [安全与真机底线](docs/process/safety-guardrails.md)（离线检查绝不触碰真实窗口或 UIA）。
- 禁止提交截图，临时文件放仓库外；字号与颜色优先复用 `app/ui/tokens.ts`（颜色字面量由 `app/ui/src/theme.test.ts` 随 `npm test` 自动拦截）。
- 其余结构门禁（文件行数上限、`wm-core` 零运行与构建依赖、三处版本一致、禁止跟踪产物、受版本控制的 Markdown 相对链接与锚点）已由 CI 与 `node scripts/check_repo_invariants.mjs` 自动执行。

## 写法（人工判断部分）

- 英文标识符，中文注释说明“为什么”；核心逻辑与 IO 分离；新增依赖须在 PR 说明必要性。
