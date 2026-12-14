# 多个 AI 的分工与交接

## 谁负责什么

| 角色 | 由谁担任 | 负责 | 不负责 |
| --- | --- | --- | --- |
| 决定者 | 用户 | 合并 PR、拍板 ADR、真机实测 | — |
| 主管 | Orca 里的 GPT | 拆 Issue、派工、复核实施 PR、维护 Milestone | 不自己拍板产品取舍 |
| 实施者 | 主管派出的 Agent（Claude Code、Codex、Antigravity 等） | 按 Issue 写代码与测试，开 PR | 不改 Issue 范围外的东西 |
| 设计与前端 | Claude（本频道） | 设计语言、`app/ui/` 前端、文档与 ADR 草稿 | 不动 `app/src-tauri/` |
| 讨论伙伴 | Gemini 等 | 头脑风暴、方案对比 | 产出只是讨论稿 |

派工字段、选模型、Orca 的使用细节仍见 [v0.4 主管交接](../handoff/v0.4-astra-supervisor.md)；它和本文件冲突时以本文件为准。

## 交接规则

1. **交接只交链接。** 派工时给 Issue 链接，不转述需求。Issue 里缺的信息，先补进 Issue 再派。
2. **讨论结论要落盘。** 在任何 AI 那里讨论出的结论，由讨论方起草 ADR 或 Issue 更新；没落盘之前，别的 Agent 不得据此改代码。
3. **开工先对齐。** 每个 Agent 开工前读 `AGENTS.md`、本目录、相关 ADR 和自己的 Issue；发现 Issue 与已合并 ADR 矛盾，先停下来在 Issue 里提出。
4. **一个任务一位写入者。** 同一 Issue 不同时派给两个 Agent；需要换人时在 Issue 里写交接说明。
5. **实测结果进仓库。** 真机实测、基准数据、spike 结论写进 `docs/spikes/` 或 PR 描述，不留在本机文件夹或聊天里。仓库外的资料目录只放原始素材。
6. **定期查漂移。** 每个里程碑结束时，主管核对一次：现行文档是否仍与已合并 ADR 一致，过时的移进 `docs/archive/`。
