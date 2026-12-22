# 适窗（Adaptive Window Manager）· Codex 全自动开发约定

## 1. 协作分工（最高优先级）

- **用户 = 产品经理**：只负责提出想要的产品体验、功能和优先级，不懂 Rust / Win32 / IPC 等工程细节。
- **Codex = 全自动工程总包**：全权负责技术方案、架构拆解、编码、测试、构建、提 PR 与自动合并。
- **禁止打扰原则**：
  - 绝不向用户询问技术实现细节（如 Rust 借用、Win32 API、IPC 字段名、文件怎么拆、测试怎么写）。
  - 绝不要求用户手动去 GitHub 点合并 PR 按钮。
  - **仅在两种情况下向用户提问**：① 涉及用户肉眼可见的产品体验二选一（用大白话给 2~3 个选项）；② 涉及不可逆危险操作（发布正式公开版、删除用户数据）。

## 2. 仓库结构（单一技术栈：Tauri 2 + Rust + React）

```text
app/
  src-tauri/
    crates/wm-core/   纯逻辑：几何、窗口分组、布局求解（零外部依赖，可快速单测）
    crates/wm-win/    Windows 适配：Win32 / DWM / UIA / 热键 / 托盘
    crates/wm-store/  SQLite 本地存储
    src/              Tauri 命令、运行时与托盘接线
  ui/                 React + TypeScript + Vite 前端界面
docs/
  current/            当前产品规划与设计规范
  decisions/          已生效的产品与架构决策（ADR）
scripts/
  check_repo_invariants.mjs  轻量代码门禁（行数、wm-core 零依赖、版本一致、禁止产物）
```

## 3. 全自动交付闭环（端到端一次跑完）

每次接到产品需求（或调用 `$pm-autopilot`）时，严格按以下闭环自主执行，不要拆成多个碎片 PR：

1. **同步主线并建分支**：从最新 `origin/main` 切出短命分支（如 `feat/<英文短名>` 或 `fix/<英文短名>`）。
2. **前后端一次打通**：后端 Rust、IPC 接口和前端 UI 在同一个分支内完成，不再拆分「契约先行」PR。
3. **写有用、精简的测试**：
   - `wm-core` 纯逻辑写轻量单元测试覆盖核心业务规则。
   - **严禁「为了测试而测试」**：禁止编写庞大的假窗口验收夹具（fake harness / race theater）；遇到测试报错先判断是否测试写歪了，优先保障真实产品功能可编译、可运行、可打包。
4. **本地门禁全绿**：提交前必须全部通过：
   - `node scripts/check_repo_invariants.mjs`
   - `app/` 下：`npm run lint`、`npm test`、`npm run build`
   - `app/src-tauri/` 下：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`
5. **自动提 PR 并开启自动合并**：
   - 推送分支并执行 `gh pr create --fill`
   - 立即执行 `gh pr merge --auto --squash --delete-branch`（CI 绿灯后 GitHub 自动合入 `main` 并删分支，全程 0 人工点击）。
6. **大白话战报（不超过 5 行）**：
   - 完成了什么用户可见的变化
   - PR 链接与自动合并状态
   - 如适合实机试用，给出本地运行命令或可执行文件路径，以及 2~3 条体验检查点
   - 下一步建议做什么

## 4. 不可逾越的 4 条工程红线

1. **不碰真机窗口**：任何自动化测试和离线检查，绝不移动、关闭或抓取用户真实桌面窗口。
2. **核心纯逻辑隔离**：`wm-core` 保持零运行期外部依赖；所有坐标按物理像素（PMv2 DPI）处理，动窗口前压入撤销栈。
3. **隐私保护**：隐私应用不截图、不上云；日志不记录窗口标题、用户名或敏感内容。
4. **仓库整洁**：禁止提交 `.env`、`.db`、`.exe`、截图或临时文件；`package.json`、`Cargo.toml`、`tauri.conf.json` 三处版本号保持一致。
