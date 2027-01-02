# 决策记录（ADR）

产品和架构上有取舍的决定都记在这里。规则见 [开发工作流](../process/workflow.md#决策怎么记)。

- 新建：复制 [0000-template.md](0000-template.md)，编号取下一个，开以“决策:”开头的 PR。
- 生效：用户确定重大取舍，决策 PR 按[工作流](../process/workflow.md#完成的定义)合入主线后生效。没合并的、只在聊天或外部文件里的结论不算数。
- 优先级：已合并的 ADR > 现行文档（`docs/current/`、`docs/process/`、IPC 契约）> 任务 > 聊天与讨论稿。

流程变更用小 PR，现行分工、时间盒、合并与自动化权限见[工作流](../process/workflow.md)。早期记录中的“用户合并”等合并人条款只作历史记录。0012 的批次已暂停。

## 索引

| 编号 | 标题 | 状态 |
| --- | --- | --- |
| [0001](0001-repo-single-source-of-truth.md) | 仓库是唯一事实来源，决定以合并为准 | 已采纳 |
| [0002](0002-github-issues-and-milestones.md) | 任务改用 GitHub Issues 与 Milestones 管理 | 已采纳 |
| [0003](0003-validate-before-contract.md) | 先验证会改变接口的风险，再锁定契约 | 已采纳 |
| [0004](0004-m2-switching-scope.md) | M2 验证临时组安全切换，入口贴在组旁 | 已采纳 |
| [0005](0005-protected-group-members.md) | M2 用快捷键逐窗加选，受保护窗口可主动切换 | 已采纳（隐私判定边界见 0024） |
| [0006](0006-agent-roles.md) | 多代理分工、独立实施对话与工作树归档 | 已被[工作流](../process/workflow.md)取代 |
| [0007](0007-risk-tiers-and-trunk-dev.md) | 按风险分级审查，验证尽量在主线里做 | 已采纳，合并规则以[工作流](../process/workflow.md)为准 |
| [0008](0008-delivery-order.md) | 提前交付新窗口适配，拆分多窗排布，每片配最小界面 | 已采纳 |
| [0009](0009-cloud-review-and-merge.md) | 云端复核与分级合并授权 | 已被[工作流](../process/workflow.md)取代 |
| [0010](0010-design-language.md) | v0.4 设计语言：色块为底，量的时候给读数 | 已采纳（通知见 0017，外壳与应用辨识见 0022） |
| [0011](0011-design-language-amend.md) | 修订 0010 组标签字色与提示叠放 | 已采纳（提示叠放条款已由 0017 取代） |
| [0012](0012-unattended-batch.md) | 按批次授权无人值守工作与有限代合 | 暂停，见[工作流](../process/workflow.md#真机验收) |
| [0013](0013-selection-mode.md) | M2 临时组改为选择模式 | 已采纳 |
| [0014](0014-static-app-icons.md) | 统一成员与适配提示的静态应用图标来源、取图与撤回 | 已采纳 |
| [0016](0016-context-aware-window-placement.md) | 收窄 M3a，转向结合桌面与习惯的新窗口摆放 | 已采纳 |
| [0017](0017-native-windows-toast-notifications.md) | 自动适配提示改用 Windows 官方通知渠道，废止自定义透明提示窗 | 已采纳，实施后置 |
| [0018](0018-placement-priorities.md) | M3a 内部收尾，成组与基础偏好并行 | 交付顺序已由 0019 调整 |
| [0019](0019-new-window-first.md) | 周期 001 先验证同屏新窗自动摆放，调整 0018 的交付顺序 | 已合入 [#340](https://github.com/Sprink1eT/adaptive-window-manager/pull/340) 生效 |
| [0020](0020-first-placement.md) | 默认取舍、单独授权的空间体验与初步应用理解 | 已合入 [#354](https://github.com/Sprink1eT/adaptive-window-manager/pull/354)，补充 0019 第 2、3 条 |
| [0021](0021-window-comfort.md) | 优先验证单窗舒适尺寸，保留多窗选择和已有窗口稳定性 | 已采纳，保留 0020 操作边界 |
| [0022](0022-windows-visual-language.md) | 系统底色、应用色块和简短反馈，取消液态玻璃要求 | 已采纳 |
| [0024](0024-window-privacy-protection.md) | 按窗口保护信号自动判底，允许用户手动增减隐私名单 | 提议（用户合入 main 后生效） |
