---
name: awm-cloud-batch
description: 在活跃 Codex 会话内执行用户明确授权的适窗云端 L0/L1 连续开发批次，逐项提交、独审、交付单一 Draft PR，并跟踪和有限修复 CI。用户明确要求这类批次时使用。
---

# 云端连续批次

主会话负责执行、独审协调和 CI 跟踪，遵守仓库根的 AGENTS.md 与现行工作流。本技能与 `awm-offline-loop` 各自按授权触发，纯离线 Loop 的联网和写入限制继续适用。所有操作留在活跃会话内，禁止启动后台或定时任务。

## 开始与逐项提交

1. 只接用户已明确授权、能够确定性验收的 L0/L1 子任务。核对同一交付目标、执行顺序、逐项验收和截止时间，保留单写入者及原时间盒。按 `app/README.md` 云端预检执行 `source /workspace/adaptive-window-manager-cloud/activate.sh`，激活后硬核对 Node 为 `24.15.0`，预检失败即停。拉取最新远端 `main`，从该 SHA 新建干净独立工作树和 `batch/<批次名>` 分支。
2. 串行执行清单。每项修改完成即离线跑对应测试、`node scripts/check_repo_invariants.mjs`、`cargo fmt --all -- --check` 和适用的 Clippy，零失败后建立一条 Conventional Commit。记录提交 SHA 和验证结果，直接进入下一项。
3. 遇到同一报错连续两次修复后仍失败、任何 L2（含 IPC 契约变更）、需产品交互取舍或肉眼评估 UI/动画、合并冲突、清单外模块改动、授权撤回或时间到期，立即停。停止在途执行，保存工作树、最近通过的 SHA、未提交差异、失败日志和已用次数，向用户交接。已开 PR 时把脱敏证据和阻塞记入原草稿。

## 全量验证与单一草稿

1. 整批提交后，在锁定依赖下全量离线验证，要求零失败。
   - 从仓库根运行 `node --test scripts/*.test.mjs`。默认临时目录命中 `.git` 时，按 `docs/process/offline-loop.md` 的云端合成脚本说明设置 `AWM_TEST_TMPDIR`。
   - 在 `app/` 运行 `npm run lint`、`npm test`、`npm run build`。依赖安装需要时用 `npm ci --offline`。
   - 在 `app/src-tauri/` 运行 `cargo test --locked --offline -p wm-core -p wm-store --no-fail-fast`、`cargo clippy --locked --offline -p wm-core -p wm-store --all-targets -- -D warnings` 和 `cargo fmt --all -- --check`。从仓库根跑不变量和 Git 差异检查。
2. 派发未参与编写的独立子 Agent，只读审查基线至最终 SHA 的逐提交、完整差异与实际日志。审查通过且阻塞清零后，只推该批次分支，并对 `main` 创建唯一 Draft PR。按最高风险贴类型、模块、风险标签。严禁直接推送或合并到 `main`，严禁强推。
3. 远端分支和原 Draft PR 是持久断点。PR 记录批次清单、基线、已审 SHA、验收证据、截止时间和 CI 修复次数。首次推送前的进度留在当前工作树。经用户授权跨会话接手时，先确认原写入者已停止，从原 PR 和分支核对状态与剩余次数。R2 持久化目录无需准备。

## 跟踪 CI 与有界修复

1. 参照 `scripts/pr-follow.mjs` 的只读查询，每次先核对同一开放草稿、目标 `main` 和当前已审 SHA，再查 `mergeable`、`mergeStateStatus`、`reviewDecision` 和完整审查线程。发现冲突、基线落后、合并状态不明、未决审查或证据不全，先停机交接。
2. 通过上述核对后，读取当前 SHA 的 `statusCheckRollup`。按原时间盒约每分钟查一次，每个 SHA 最多 30 次。两项全局必需检查 `Windows npm and Cargo checks`、`Windows NSIS package check` 必须各有且仅有一条，均来自 `Tauri Windows CI` 且完成并成功。必需检查尚未出现、排队或运行时，在预算内继续等待。重复、来源不符、取消、状态不可核实或达到上限时，按停机规则交接。冻结版 Python 的 `CI` / `test` 照常运行并报告结果，不设为全局必需。
3. 只有日志确认是本批范围内、云端能复现或验证的编译或测试错误，才可自动修复。每轮开始前在草稿记账，整批最多两轮且沿用原时间盒。修复后重跑对应检查与全量离线门禁，通过后追加一条修复提交。交给非作者对新 SHA 复审，通过后推送同一分支、更新同一 Draft PR，并从新 SHA 重新核对 CI。第二轮后仍失败、需要 Windows 真机判断或无法归因于可修问题，立即停机交接。相同报错连续两次修复未过的熔断同时适用。

## 交接

交接前核对未决审查。用简明中文说明完成项、PR 链接和最终 SHA、离线检查和 CI 结果、独审回执与是否需要本地 Windows 真机实测。批次交付止于草稿。总管在批次外按[现行工作流](../../../docs/process/workflow.md#完成的定义)核实独立验收和用户留置，符合条件后转可评审、重查并提交已审完整 SHA 给用户决定。批次不授权合并。
