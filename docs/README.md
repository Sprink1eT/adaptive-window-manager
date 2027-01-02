# 文档索引

[产品路线与验收](current/product.md) · [工作约定](../AGENTS.md) · [离线检查](../scripts/check_offline.mjs)

[协作地图](../CONTRIBUTING.md) · [0023 信息获取任务书与记录](https://github.com/Sprink1eT/adaptive-window-manager/issues/696)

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

- [任务规格](tasks/)保留现行契约和引用依据。[已交付任务原文](https://github.com/Sprink1eT/adaptive-window-manager/tree/ebd16093f4bbc4d27c372c00343369ffc84bf05e/docs/tasks/)供历史回查。
- [spikes/](spikes/)：实测与验证记录，例如 [M2 重连补验](spikes/2026-12-14-m2-reconnect-stale-pull-validation.md)、[M2 收窄复验](spikes/2026-12-14-m2-narrow-validation.md)、[M2 原型安全验证](spikes/2026-12-14-stack-safety-validation.md)、[UIA 取样与路线实测](spikes/2026-12-12-route-evidence.md)、[M2 IPC 差异盘点](spikes/m2-ipc-gap.md)。
- [research/](research/)：调研资料，如窗口尺寸、液态玻璃、框架预研和能力 B 方案。
- [proposals/ux-ideas.md](proposals/ux-ideas.md)：未采纳的体验点子。

## 旧版 Python（已冻结）

旧版 `src/wm/` 只修严重问题，首个可用的 Rust 版发布后整体归档。

- [current/design-system.md](current/design-system.md)：旧版 Qt 界面设计系统（旧版测试仍读取，留在原处）。
- [旧版打包](archive/v0.3-python/packaging.md) · [隐私说明](archive/v0.3-python/privacy.md) · [历史任务与交接稿](https://github.com/Sprink1eT/adaptive-window-manager/tree/ebd16093f4bbc4d27c372c00343369ffc84bf05e/docs/archive/)

问卷原始数据留在仓库外。
