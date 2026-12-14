# 决策记录（ADR）

产品和架构上有取舍的决定都记在这里。规则见 [开发工作流](../process/workflow.md#决策怎么记)。

流程顺序见 [0003 先验证会改变接口的风险，再锁定契约](0003-validate-before-contract.md)（已采纳）。

- 新建：复制 [0000-template.md](0000-template.md)，编号取下一个，开以“决策:”开头的 PR。
- 生效：用户合并 PR 即生效。没合并的、只在聊天或外部文件里的结论不算数。
- 优先级：已合并的 ADR > 现行文档（`docs/current/`、`docs/product/`）> 任务 > 聊天与讨论稿。

## 索引

### 产品范围

- [0004 M2 验证临时组安全切换，入口贴在组旁](0004-m2-switching-scope.md)（已采纳）

### 基础规则

| 编号 | 标题 | 状态 |
| --- | --- | --- |
| [0001](0001-repo-single-source-of-truth.md) | 仓库是唯一事实来源，决定以合并为准 | 已采纳 |
| [0002](0002-github-issues-and-milestones.md) | 任务改用 GitHub Issues 与 Milestones 管理 | 已采纳 |
