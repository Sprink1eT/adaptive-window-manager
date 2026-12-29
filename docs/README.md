# 文档索引

先读仓库根目录的 [AGENTS.md](../AGENTS.md)。任务和排期看 GitHub Issues 与 Milestones，不在文档里维护。

先看[产品路线与验收](current/product.md)，再按当前 Issue 查相关实现。历史任务只供回查。

## 现行规则

| 文件 | 内容 |
| --- | --- |
| [process/workflow.md](process/workflow.md) | 从 Issue 到合并：时间盒、风险档、审查、合并与真机验收 |
| [process/decision-skills.md](process/decision-skills.md) | 决策技能、本地预检与匿名对照 |
| [process/ai-roles.md](process/ai-roles.md) | 角色与职责 |
| [process/model-tiers.md](process/model-tiers.md) | 选模型的通用原则 |
| [decisions/README.md](decisions/README.md) | 产品与架构决策（ADR）索引 |

## 现行设计与接口（新版 `app/`）

| 文件 | 内容 |
| --- | --- |
| [tasks/77-ipc-contract.md](tasks/77-ipc-contract.md) | 前后端 IPC 契约，改动须先提 L2 契约 PR |
| [current/plan-v0.4-tauri.md](current/plan-v0.4-tauri.md) | 迁移到 Tauri 2 的依据、栈约定与里程碑 |
| [decisions/0010-design-language.md](decisions/0010-design-language.md) · [0011](decisions/0011-design-language-amend.md) | 新版设计语言 |
| [decisions/0016-context-aware-window-placement.md](decisions/0016-context-aware-window-placement.md) | 结合桌面与习惯摆放新窗口，时效与预计算要求继续适用 |
| [decisions/0018-placement-priorities.md](decisions/0018-placement-priorities.md) | 保留编组与偏好目标，先后次序见 0019 |
| [decisions/0021-window-comfort.md](decisions/0021-window-comfort.md) | 单窗舒适范围与已有窗口稳定性，保留 [0020 两窗体验边界](decisions/0020-first-placement.md) |
| [decisions/0019-new-window-first.md](decisions/0019-new-window-first.md) | 周期 001 的新窗协同摆放和跨应用验收，已调整 0018 的交付顺序 |
| [design/app-icon/](design/app-icon/README.md) | 应用与托盘图标 |
| [design/v04/](design/v04/README.md) | v0.4 视觉方向的提案与原型（历史提案，以 ADR 为准） |

## 任务规格与验证记录

- [tasks/](tasks/)：v0.4 M0–M1 任务规格（70–84），已交付，保留作实现背景。新任务一律开 Issue。
- [spikes/](spikes/)：实测与验证记录，例如 [M2 重连补验](spikes/2026-12-14-m2-reconnect-stale-pull-validation.md)、[M2 收窄复验](spikes/2026-12-14-m2-narrow-validation.md)、[M2 原型安全验证](spikes/2026-12-14-stack-safety-validation.md)、[UIA 取样与路线实测](spikes/2026-12-12-route-evidence.md)、[M2 IPC 差异盘点](spikes/m2-ipc-gap.md)。
- [research/](research/)：调研资料，如窗口尺寸、液态玻璃、框架预研和能力 B 方案。
- [proposals/ux-ideas.md](proposals/ux-ideas.md)：未采纳的体验点子。

## 旧版 Python（已冻结）

旧版 `src/wm/` 只修严重问题，首个可用的 Rust 版发布后整体归档。

- [current/design-system.md](current/design-system.md)：旧版 Qt 界面设计系统（旧版测试仍读取，留在原处）。
- [archive/v0.3-python/](archive/v0.3-python/)：旧版计划书、能力 B 方案、设计语言选型、打包、隐私说明，以及 v0.3 任务 50–61 和 v0.4 历史待办。

## 归档（只供查阅）

| 目录 | 内容 |
| --- | --- |
| `archive/v0.1-capability-a/` | 能力 A：单窗口最优尺寸与缓存 |
| `archive/v0.2-capability-b/` | 能力 B：多窗口排布、学习、叠放 |
| `archive/v0.3-python/` | 旧版计划、设计与 v0.3 任务 |
| `archive/handoff/` | 早期交接稿和启动提示词（已过期） |
| `archive/reviews/` | 2026-12-12 路线复盘讨论稿（不是决定） |

归档文件里的路径、快捷键和分工是当时的写法，以现行文档和代码为准。

问卷原始数据不进 git，放在仓库外的 `窗口管理器-data\survey`。
