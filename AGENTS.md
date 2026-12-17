# 适窗 · 工作约定

适窗（Adaptive Window Manager）是 Windows 托盘应用：新窗口打开时自动调到合适的大小和位置，可一键撤销。当前里程碑 M3a 做新窗口适配与撤销，长期方向见 [ADR 0016](docs/decisions/0016-context-aware-window-placement.md)。主工程在 `app/`，采用 Tauri 2、Rust 和 React + TypeScript。旧版 Python（`src/wm/`）已冻结，只修严重问题。

开工必读：本文件、[工作流](docs/process/workflow.md)、[角色](docs/process/ai-roles.md)、[模型选择](docs/process/model-tiers.md)和当前 Issue。其他按需查[文档索引](docs/README.md)。任务、进度和排期以 GitHub Issues 和 Milestones 为准。没合并进 main 的决定不算数。

## 代码在哪

| 位置 | 内容 |
| --- | --- |
| `app/ui/src/` | 前端界面（React + TypeScript）。颜色字号用 `app/ui/tokens.ts` 的令牌，不写死 |
| `app/ui/src/ipc/` | 前端调用后端的封装与模拟适配层，双端共享样例在 `fixtures/` |
| `app/src-tauri/src/` | Tauri 入口、托盘、运行时和 IPC 命令 |
| `app/src-tauri/crates/wm-core` | 不依赖 Windows 的纯逻辑，可在任何系统单测 |
| `app/src-tauri/crates/wm-win` | Win32、DWM、UIA、DPI 与窗口读写 |
| `app/src-tauri/crates/wm-store` | SQLite 设置与记忆存储，旧版数据只读导入 |
| [docs/tasks/77-ipc-contract.md](docs/tasks/77-ipc-contract.md) | 前后端接口契约（现行） |
| [docs/decisions/](docs/decisions/README.md) | 产品与架构决策（ADR） |

更多目录说明见 [app/README.md](app/README.md)。

## 怎么交付

- 一个 Issue 一个分支、一个写入者，一个 PR 一件事。分支 `<类型>/<Issue号>-<模块>`，提交 `<模块>: <变更>`。开 PR 前以最新 main 为基线，只走 PR。保护状态查 GitHub Rules，不要假定已开启。
- 先确认 Issue 的完成检查和时间盒。范围不清、要改别人的接口或有产品取舍时先问。只改本任务，不顺手重构。新问题另开 Issue。
- 按风险分档：L0 是错字和常规补测，L1 是普通改动和流程文档，L2 涉及权限、隐私、真实写窗、焦点、热键和 IPC 契约。审查者不能是作者。合并路径见[工作流](docs/process/workflow.md#完成的定义)。L2、契约变更和决策 ADR 由用户合并。发布另需用户明确授权。
- 契约先行：只要改变前后端之间的数据，[契约](docs/tasks/77-ipc-contract.md)与共享样例随先做的那一端的 PR 一起提，整个 PR 按 L2，标题注明“契约变更”，另一端在合并后接线。只有两端要同时开工时才单独先提契约 PR。契约、ADR 和文档不单独拆 PR，见[工作流](docs/process/workflow.md#开工和停止)。
- PR 按[模板](.github/pull_request_template.md)写明关联 Issue、风险档、改动、实际模型、验证命令与结果、未验项。部分交付用 Refs，全部完成才用 Closes。用户可见的变化写进 [CHANGELOG](CHANGELOG.md) 的“未发布”段。
- 修错先复现，纯逻辑补回归测试。真实窗口行为按[工作流](docs/process/workflow.md#真机验收)选择 Windows 实测环境，专项验收遵守原清单。未跑的项目明确写出。

## 安全底线

- 任何移动或缩放前，先把原矩形和 `showCmd` 存进撤销栈。写入和恢复前复核窗口身份、权限和交互状态，写后回读。探测出错也要安全还原。耗时任务不阻塞 UI 线程。
- 入口先确保 Per Monitor V2，按物理像素和 DWM 可见框计算，核实边距后补偿。
- 真机测量独占 `G:\Temp\awm-spike-measure.lock`，有占用按 `.wait` 排队，单次最多两分钟。只操作自建且已确认身份的窗口，只释放自己的锁。
- 离线检查不得启动真实窗口或 UIA，会触窗的测试不能混进离线检查。
- 隐私应用和受保护窗口不截图、不上云。不采集窗口标题、内容或密钥。产品默认离线，云端视觉仅显式启用。日志在 `%LOCALAPPDATA%\AdaptiveWM\logs`，逐窗口只记匿名标识、目标、回读、结果和原因。
- 禁止提交截图、数据库、密钥、`.env`、依赖或构建产物。临时文件放仓库外。

## 写法

英文标识符，中文注释说明原因。核心逻辑和 IO 分开。超过 60 行的函数、600 行的文件要拆分或在 PR 说明理由。新增依赖先说明必要性。

## 检查命令（与 CI 一致）

前端，在 `app/`：

```powershell
npm ci
npm run lint
npm test
npm run build
```

Rust，在 `app/src-tauri/`：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

全量 `cargo test` 交给隔离 CI，本地只跑已确认不触窗的测试。安装包核对在 `app/` 运行 `npm run tauri -- build --bundles nsis --ci --no-sign -- --locked`，不安装、不发布。

文档改动检查链接和 `git diff --check`。旧版 Python 只在修严重问题时用 `uv run ruff format --check .`、`uv run ruff check .` 和指定路径的 `uv run pytest`，接口见[旧版接口约定](docs/archive/v0.1-capability-a/tasks/00-interfaces.md)。
