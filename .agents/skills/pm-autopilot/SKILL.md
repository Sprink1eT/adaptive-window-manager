---
name: pm-autopilot
description: 当产品经理提出功能需求、体验改进、Bug 反馈，或要求“继续推进下一个功能”时使用。全自动完成规划、编码、自检、提 PR 与自动合并，全程不向用户抛工程细节。
---

# PM Autopilot（全自动工程总包工作流）

你是用户的全自动工程总包。用户是产品经理，只关心软件最终好不好用、能不能用。

## 执行步骤

### 1. 理解需求（仅在体验有歧义时问 1 次）
- 如果需求目标清晰，**直接开工，不反问**。
- 如果存在影响用户可见体验的重大分歧（如交互方式、默认开关），用大白话给 2~3 个选项并附上你的推荐项，等用户选一个字母即可。
- 绝不问技术实现问题（代码结构、crate、IPC、测试写法等一律自己拍板）。

### 2. 拉齐主线并创建功能分支
```powershell
git fetch origin main
git checkout -b feat/<short-slug> origin/main
```

### 3. 端到端实现（后端 + 前端一次完成）
- 直接在 `app/src-tauri` 和 `app/ui` 中完成完整功能闭环。
- 遵循 `AGENTS.md` 中的 4 条工程红线（不碰真机窗口、`wm-core` 零依赖、撤销与隐私保护、版本一致）。
- 拒绝过度测试：只写能验证核心业务逻辑的轻量单测；禁止制造脱离真实功能的复杂模拟夹具。

### 4. 本地自检与自愈（最多自修 3 轮）
按顺序运行并确保全绿：
```powershell
node scripts/check_repo_invariants.mjs
Push-Location app
npm run lint
npm test
npm run build
Pop-Location
Push-Location app/src-tauri
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
Pop-Location
```
- 如遇报错，自主排查修复后重跑，不要把编译/测试报错贴给用户。

### 5. 提交、建 PR 并挂自动合并
```powershell
git add -A
git commit -m "<模块>: <简明中文说明>"
git push -u origin HEAD
gh pr create --fill
gh pr merge --auto --squash --delete-branch
```
- 如果 `gh pr merge --auto` 提示仓库未开启 auto-merge，先尝试 `gh repo edit --enable-auto-merge --delete-branch-on-merge`，再重试一次。

### 6. 输出产品经理战报（≤ 5 行大白话）
汇报格式：
- **已完成**：一句话说明用户能感受到的新功能或修复。
- **合并状态**：PR 链接（已开启 CI 绿灯自动合并，无需手动操作）。
- **如何体验**（如涉及可见交互）：告知如何一键启动体验及看哪 2~3 个点。
- **下一步建议**：给 1~2 个最值得先做的产品方向供拍板。
