# 适窗 · 工作约定

Windows 托盘应用，当前工程是 Tauri 2、Rust 与 React。开工必读仅本文件、[工作流](docs/process/workflow.md)、[角色](docs/process/ai-roles.md)、[模型选择](docs/process/model-tiers.md)和当前 Issue。按需查[文档索引](docs/README.md)、现行契约、设计与相关产品 ADR。旧计划和交接稿只作背景。

## 范围与交付

- 先确认 Issue 的完成检查和期限。范围不清、需改他人接口或有产品取舍时先问。只改本任务，避免顺手重构。新缺陷另开单。独立专项 #217 不接手。
- 分支 `<类型>/<Issue号>-<模块>`，提交 `<模块>: <变更>`。开分支和 PR 已授权，开 PR 前以最新 main 为基线。只走 PR，保护状态查 GitHub Rules，勿假定已开启。按工作流分级合并。发布另需用户明确授权。
- PR 写明关联 Issue、改动、实际模型、验证命令与结果、未验项和风险。只铺测试或复现用 Refs，真正交付才用 Closes。同步相关文档和用户可见变化的 CHANGELOG。跨端契约与双端共享样例先单独提 L2 PR，合入后再接线。
- 修错先复现。纯逻辑补回归，真实窗口行为须按[工作流](docs/process/workflow.md#真机验收)选择 Windows 实测环境，专项验收遵守原清单。禁止把会启动真实窗口或 UIA 的测试混入离线检查。未跑的项目明确说明。

## 实现边界

- `app/src-tauri/` 是 Rust 工作区。`crates/wm-core` 只放纯逻辑，`crates/wm-win` 封装 Win32、DWM、UIA 和 WGC。入口先确保 Per Monitor V2，按物理像素和 DWM 可见框计算，核实边距后补偿。耗时任务不阻塞 UI 线程。
- 任何移动或缩放前先保存原矩形和 `showCmd` 到撤销栈。写入、恢复前复核身份、权限和交互，写后回读。探测异常也要安全还原。真机测量独占 `G:\Temp\awm-spike-measure.lock`，有占用按 `.wait` 排队，单次最多两分钟。只操作自建且已确认的目标，清理自己的靶窗后只释放自己的锁。
- 隐私应用和受保护窗口不截图、不上云。不采集窗口标题、内容或密钥。产品默认离线，云端视觉仅显式启用。日志在 `%LOCALAPPDATA%\AdaptiveWM\logs`，逐窗口记录匿名标识、目标、回读、结果和原因。允许的调试截图存本机 debug 目录。禁止提交截图、数据库、密钥、`.env`、依赖或构建产物。
- `app/ui/` 使用共享组件和设计令牌，颜色字号不写死。旧版 `src/wm/` 仅修严重问题，用 Python 3.12 和 uv，旧接口见[接口约定](docs/archive/v0.1-capability-a/tasks/00-interfaces.md)。
- 英文标识符，中文注释说明原因。核心逻辑和 IO 分开。超过 60 行的函数、600 行的文件拆分或在 PR 说明。新增依赖先说明必要性。临时文件放仓库外。

## 按改动选择检查

- 文档检查链接、表格、差异和 `git diff --check`。命令以工程清单和 CI 为准。
- 在 `app/` 依次运行 `npm ci`、`npm run lint`、`npm test`、`npm run build`。安装包检查用 `npm run tauri -- build --bundles nsis`。
- 在 `app/src-tauri/` 运行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`。离线只跑已确认不触窗的测试。
- 旧版用 `uv run ruff format --check .`、`uv run ruff check .` 和 `uv run pytest` 加指定测试路径。全量留给隔离 CI。
