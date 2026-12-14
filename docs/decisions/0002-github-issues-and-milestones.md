# 0002 任务改用 GitHub Issues 与 Milestones 管理

- 状态：提议（本 PR 合并即为已采纳）
- 日期：2026-12-14
- 取代：无
- 决定人：用户

## 背景

任务原先写成 `docs/tasks/NN-*.md`，编号靠手工分配，已出现多个分支重用同一编号（70、71、72、80）；进度散在 Orca 和聊天里，仓库里看不出哪些任务在做、哪些卡住。

## 决定

1. 新任务一律开 GitHub Issue，用 `.github/ISSUE_TEMPLATE/` 里的模板；Issue 编号即任务编号。
2. 每个 Issue 归入一个 Milestone，Milestone 写明过关条件。
3. 不再新建 `docs/tasks/*.md`，已有文件保留作历史，需要时在 Issue 里链接。
4. PR 用 `Closes #N` 关联 Issue。

## 依据

用户 2026-12-14 同意复盘提案第 2 条。

## 代价与风险

Orca 里的派工记录要改为引用 Issue 链接；主管需要维护 Milestone。

## 影响

`docs/tasks/README.md` 加说明；`AGENTS.md` 的任务流程改指 Issue。
