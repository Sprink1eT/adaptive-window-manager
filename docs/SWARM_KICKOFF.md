# 给 Antigravity Swarm 的启动指令（复制粘贴用）

把下面整段贴给 Antigravity 的主 Agent：

---

你在 `adaptive-window-manager` 仓库工作。先完整阅读 `AGENTS.md`、`docs/plan.md` 和 `docs/tasks/` 下所有文件，然后按 AGENTS.md 中“执行顺序”推进：

1. 先由一个 Agent 完成 `docs/tasks/00-interfaces.md`，开 PR 等我合并，其他 Agent 在此之前不要开始写实现。
2. 00 合并后，并行派出 3 个子 Agent 分别做 01-winapi、02-store、03-hotkey-tray，每个任务一个分支一个 PR。
3. 三个都合并后，再做 04-app-mvp。阶段 2（10–14）等我确认阶段 1 能日常使用后再开始。

规则：只改任务范围内的文件；接口变更写进 PR 描述而不是直接改；每个 PR 都要写“做了什么、怎么测的、已知问题”，并勾选任务文件里的手动测试清单；PR 由我审阅合并，不要自己合并到 main。

---
