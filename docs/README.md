# 文档索引

文档按“现行 / 归档（按版本号）/ 调研”分类。代码按功能分包，见 [AGENTS.md](../AGENTS.md) 的实现边界。

## 工作流与决策（先读这里）

| 文件 | 内容 |
| --- | --- |
| [process/workflow.md](process/workflow.md) | 时间盒、验收与合并 |
| [process/ai-roles.md](process/ai-roles.md) | 多个 AI 的分工与交接规则 |
| [decisions/README.md](decisions/README.md) | 产品与架构决策索引，开发流程见工作流 |

## 历史实测与验证

- [2026-12-14 M2 重连补验（跨订阅旧拉取，通过）](spikes/2026-12-14-m2-reconnect-stale-pull-validation.md)

- [2026-12-14 M2 收窄复验（未通过，旧拉取可解除新订阅遮蔽）](spikes/2026-12-14-m2-narrow-validation.md)

- [2026-12-14 M2 原型安全验证（未通过）](spikes/2026-12-14-stack-safety-validation.md)

- [2026-12-12 UIA 取样与路线实测](spikes/2026-12-12-route-evidence.md) · [历史主张与修订对照](spikes/2026-12-12-route-delta.md)

- [M2 临时组与舞台 IPC 差异盘点](spikes/m2-ipc-gap.md)

## 现行文档（`current/`）

| 文件 | 内容 |
| --- | --- |
| [plan.md](current/plan.md) | 产品计划书（早期产品意图，冲突按已合并 ADR 处理） |
| [plan-b.md](current/plan-b.md) | 能力 B（多窗口排布）方案 |
| [plan-v0.4-tauri.md](current/plan-v0.4-tauri.md) | v0.4 迁移计划：改用 Tauri 2 的依据、栈约定、里程碑与验收 |
| [design-system.md](current/design-system.md) | Fluent 2 设计系统：令牌、组件、动效 |
| [packaging.md](current/packaging.md) | Windows 无控制台启动、单文件打包与验证 |
| [design-language.md](current/design-language.md) | v0.3 设计语言选型（液态玻璃 vs M3 Expressive）、令牌增量、无障碍树规则 |
| [privacy.md](current/privacy.md) | 应用数据、保留期和清理行为 |

## 任务与交接（`tasks/`、`archive/handoff/`）

| 文件 | 内容 |
| --- | --- |
| [tasks/README.md](tasks/README.md) | v0.3 任务 50–61 的规格、收尾状态与验收（v0.3 已于 2026-12-11 收尾） |
| [tasks/v0.4-todo.md](tasks/v0.4-todo.md) | v0.4 历史待办（当前排期见 GitHub Milestones）：液态玻璃前端、推迟的动效与技术债 |
| [archive/handoff/v0.4-astra-supervisor.md](archive/handoff/v0.4-astra-supervisor.md) | v0.4 主管交接（历史记录，已归档） |
| [archive/handoff/assignment.md](archive/handoff/assignment.md) | v0.3 前的前后端分工（MiniMax / 哈基米）、接口约定、文件边界（已归档） |
| [archive/handoff/trae-minimax-kickoff.md](archive/handoff/trae-minimax-kickoff.md) | v0.3 前 Trae × MiniMax M4（前端）启动提示词（已过期） |
| [archive/handoff/agy-kickoff.md](archive/handoff/agy-kickoff.md) | v0.3 前哈基米（后端）启动提示词（已过期） |

## 归档（`archive/`，已完成阶段，仅供查阅）

| 版本 | 功能 | 内容 |
| --- | --- | --- |
| v0.1 | 能力 A：单窗口最优尺寸与缓存 | `archive/v0.1-capability-a/tasks/`（任务 00–04 阶段 1、10–14 阶段 2、20 后续概要）、`SWARM_KICKOFF.md`、早期交接稿 `smart_window_layout_handoff.md` |
| 讨论稿 | 2026-12-12 路线复盘（脱敏，历史讨论稿，不是决定） | `archive/reviews/` |
| v0.2 | 能力 B：多窗口排布、学习、叠放、视频适配 | `archive/v0.2-capability-b/tasks/`（任务 30–39 状态与各任务、45 叠放打磨）、`review/38-preview/`（排布预览评审截图） |

> 归档文件里的相对路径和快捷键等是当时的写法，可能与现状不同；以 `current/` 和代码为准。

## 调研（`research/`）

| 文件 | 内容 |
| --- | --- |
| [window-size-research.md](research/window-size-research.md) | 窗口最优尺寸：设计规范、排版学与主流网站实测 |
| [capability-b-plan.md](research/capability-b-plan.md) | 能力 B：多窗口自动排布方案 |
| [liquid-glass.md](research/liquid-glass.md) | 液态玻璃组件库调研与 v0.4 前端方向 |
| [project-briefing.md](research/project-briefing.md) | v0.4 复盘用项目报告书：功能清单、预研数据、同类软件、外部意见 |
| [framework-spike.md](research/framework-spike.md) | 第一轮框架预研（WinUI 3 / Tauri 2）对比摘要 |

问卷原始数据不进 git，放在仓库外的 `窗口管理器-data\survey`。
