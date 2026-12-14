# AGENTS.md — 给所有 Agent 的规则

本仓库是一个 Windows 托盘小工具：**内容感知自适应窗口管理器**。所有 Agent 开始前读完本文件、[开发工作流](docs/process/workflow.md)、[多 AI 分工](docs/process/ai-roles.md)、[决策记录](docs/decisions/README.md)、`docs/current/plan.md` 和自己领到的 Issue（旧任务为 `docs/tasks/*.md`）。v0.4 另读 [迁移计划](docs/current/plan-v0.4-tauri.md) 和 [派工与验收](docs/handoff/v0.4-astra-supervisor.md)。产品意图沿用原计划，换栈、阶段和新工程以迁移计划为准。

## 项目一句话

按一个快捷键，当前窗口变成“内容刚好装下、面积尽量小”的尺寸，结果按应用缓存，下次 100 ms 内恢复。先做能力 A（单窗口），能力 B（多窗口 + 本地视觉模型排布）只做预研。

> `docs/archive/v0.1-capability-a/smart_window_layout_handoff.md` 是更早的一版规格，里面的工程坑点和撤销栈设计已吸收进本仓库的任务文件。两者冲突时（例如快捷键、目录结构、依赖选型），**以已合并的 ADR、`AGENTS.md` 和现行文档为准**。

## 最重要的 8 条（先看这里）

1. **需求不清先问，不要猜。** 信息不足或有多种合理理解时，先写明差异再确认；发现更简单或风险更低的做法，直接提出。
2. **一个 PR 只做一件事。** 每一行改动都要能对应到任务；不顺手重构、不改邻近代码的格式或注释、不混入无关变更。
3. **PR 目标分支一律 `main`，开 PR 前先 rebase 最新 `main`。** 开分支和 PR 视为已授权，不用等确认；合并由用户来做。
4. **动真实窗口的代码必须在用户的 Windows 上实测**，不能只靠单元测试；纯文档改动除外。
5. **界面不写死颜色和字号**，按对应工程使用令牌和组件（规则 11）。
6. **隐私应用（如微信）不截图、不上云**，只走本地模型或只用窗口元数据。
7. **不编造命令。** 按本文件、任务书、README 和工程清单核实命令，改完先跑相关检查，跑不了要说明原因。
8. **不提交密钥、截图、`.env`、数据库文件。** 发现敏感信息先提醒用户。

## v0.4 技术栈与目录

- `app/src-tauri/` 为 Rust stable workspace。Tauri 2 + WebView2，`src/` 负责命令、事件、会话与托盘。契约先在任务书约定，跨模块改签名先上报。
- `crates/wm-core` 纯逻辑，不依赖平台。单测移植使用与 Python 相同的输入和期望。`crates/wm-win` 用 windows crate 封装 Win32、DWM、UIA、WGC。入口先确保 Per Monitor V2，平台调用保留规则 3–8，后台任务用 Tauri 事件或命令返回。
- `app/ui/` 为 React + TypeScript + Vite。存储按阶段用 rusqlite，只读导入旧库。视觉后端用 reqwest，默认仅本机 Ollama，云端须显式开启。
- 本地日志放 `%LOCALAPPDATA%\AdaptiveWM\logs\`，记录操作、匿名窗口标识、目标与回读、结果和原因，禁止标题、内容和密钥。调试图见规则 6。

## v0.3 技术栈（Python 仅修严重问题）

- Python 3.12，依赖管理用 **uv**（`uv sync`、`uv run`），不要用 pip/poetry/conda。
- GUI：**PySide6**。Windows 接口：`ctypes` 优先，必要时 `pywin32`。
- UI Automation：`uiautomation` 包（备选 `pywinauto`）。截图：`windows-capture`（Windows Graphics Capture），备选 `PrintWindow`。
- 图像：`numpy`、`opencv-python`（Windows，windows-capture 依赖）/ `opencv-python-headless`（其他平台）。存储：标准库 `sqlite3`。
- 视觉模型：只通过 OpenAI 兼容接口（`openai` 包）调用，`base_url` / `model` / `api_key` 来自配置，本地默认 Ollama。
- 代码风格 `ruff`（format + check），测试 `pytest`，类型标注必须写，`mypy --strict` 尽量通过。
- 仅支持 Windows 10/11。开发者硬件：RTX 4080 Laptop（12 GB），单屏 2560×1440。

## 旧版目录与共享文档

```
src/wm/            包根，模块名见下表
tests/             pytest，与模块同名：tests/test_store.py
docs/current/      现行文档：plan.md 计划书（产品意图，冲突时以它为准）、plan-b.md、design-system.md
docs/process/      开发工作流与多 AI 分工
docs/decisions/    决策记录（ADR），冲突时以它为准
docs/tasks/        旧任务规格（新任务改用 GitHub Issues），docs/handoff/ 为交接材料
docs/archive/      已完成阶段的任务文件与交接稿，按版本号分档（v0.1 能力 A、v0.2 能力 B），索引见 docs/README.md
docs/research/     调研报告
```

| 模块 | 职责 | 阶段 |
| --- | --- | --- |
| `wm.types` | 共享数据结构（Rect、WindowInfo、Profile 等），所有模块只从这里拿类型 | 0 |
| `wm.winapi` | 枚举窗口、读写位置尺寸、显示器与 DPI、最小尺寸 | 1 |
| `wm.store` | Profile 缓存读写、导入导出 | 1 |
| `wm.hotkey` / `wm.tray` | 全局快捷键、托盘图标与菜单 | 1 |
| `wm.app` | 程序入口，把各模块接起来 | 1 |
| `wm.capture` | 单窗口截图 | 2 |
| `wm.uia` | 控件树、滚动条状态、文字截断 | 2 |
| `wm.scorer` | 信号合成分数（纯函数） | 2 |
| `wm.prober` | 候选尺寸搜索、等待重绘、取消 | 2 |
| `wm.ui` | 设计令牌 / 主题 / 组件库 / 界面（见 `docs/current/design-system.md`）：浮层、结果提示、配置库、设置页 | 2–3 |
| `wm.vlm` | 窗口截图打标签，可插拔后端 | 3（任务 33） |
| `wm.classify` / `wm.envelope` | 窗口理解、尺寸包络 | 3（#15） |
| `wm.arrange` | 排布求解、基准、应用、管线 | 3（#15、37、39） |
| `wm.learn` | 前台追踪、场景记忆、权重学习 | 3（任务 34） |

## 硬性规则

1. **只改自己任务范围内的文件。** 需要改 `wm.types` 或别人的模块接口时，不要直接改，在 PR 描述里写“接口变更请求”。
2. **接口先行。** 旧版公共函数签名以 `docs/archive/v0.1-capability-a/tasks/00-interfaces.md` 为准；实现可以加私有函数，不要改公共签名。
3. **DPI：** 程序入口最先调用 `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`；所有坐标都是物理像素。
4. **尺寸以可见边框为准：** 用 `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` 读，设置时补偿隐形阴影边。
5. **不阻塞 UI 线程：** 探测、截图、模型调用都放到工作线程，旧版用 Qt 信号回到主线程，新版使用 Tauri 通道。
6. **不联网，除非配置明确开启云端 VLM。** 截图不得写到仓库目录；调试截图写到 `%LOCALAPPDATA%\AdaptiveWM\debug\`。
7. **撤销安全网：** 任何移动或缩放窗口之前，先把原始矩形和 `showCmd` 压入撤销栈；探测中途出错也要在 `finally` 里还原。
8. **可测试：** 纯逻辑（`store`、`scorer`、`prober` 的搜索策略）必须有单元测试；依赖真实窗口的部分写进任务文件里的“手动测试清单”，并在 PR 里勾选。手动清单要写明用哪个窗口才能走到目标分支（例如被排除的系统窗口走不到拒绝路径）；移动或缩放真实窗口的代码要在日志里逐窗口记录结果（窗口、目标矩形、成功 / 拒绝 / 跳过及原因），真机验收时用户说不清现象也能从日志定位。
9. **注释用中文，标识符用英文。** 开发者在借这个项目学习编程，关键函数写清“为什么这样做”。
10. 不要提交：虚拟环境、`dist/`、`build/`、`*.db`、截图、`.env`、任何 API Key。
11. 新版用共享组件与 `app/ui/tokens.ts`，旧版用 `wm.ui.widgets` 和 `wm.ui.tokens`。禁止在组件里写颜色和字号字面量，详见 `docs/current/design-system.md`。

## 代码质量

- 先想清楚数据结构、错误约定和不变量，再写流程代码；同一层的函数命名、返回值、报错方式保持一致。
- 多分支判断优先用表驱动、策略映射或状态机，少写长 `if/elif`。
- 核心逻辑（纯函数）与 IO、副作用分开；一个函数只做一件事。
- 函数主体尽量不超过 40 行，超过 60 行必须拆分或在 PR 里说明；单文件尽量不超过 400 行，超过 600 行必须拆分模块或说明。
- 避免深层嵌套、魔法数字、含糊缩写；常量集中命名。
- 报错要能定位问题；用类型和断言保护不变量，不为不可能发生的情况堆防御代码。
- 不做需求之外的功能、配置项、单次使用的抽象；新增依赖前先说明必要性，优先标准库和已有依赖。
- 清理自己改动留下的无用 import、变量、函数；不删别人遗留的死代码，除非用户要求。
- 注释写“为什么”，不复述代码做了什么。界面文案面向最终用户，不写开发说明。
- 修 bug 先复现；新增或修复关键逻辑时补最小必要测试。
- 文件放置：测试放 `tests/`，文档放 `docs/`，临时文件放明确的临时目录；不在仓库根目录新建测试、临时或多余的 md 文件。重要行为变化要同步更新 `docs/`，没有对应文档先问用户是否新增。
- 文档里的日期用 `date` 命令取真实日期，不凭印象写。

### 常见边界与交叉审核必查项

- **热键迁移与批量重绑**：键位迁移或批量重绑前先检查目标组合是否已被其他动作占用（规范化对比），避免制造内部重复绑定；批量重置（如 `reset_hotkeys`）前先统一解绑需变更的旧键再逐个注册，防止互换键位时相互占坑失败。
- **反射判定回调参数**：通过 `inspect.signature` 判定回调是否接受参数时，必须兼容带默认值的可选位置参数（`POSITIONAL_ONLY` / `POSITIONAL_OR_KEYWORD` / `VAR_POSITIONAL`），不能只认无默认值参数。
- **浮层几何与避让区**：限制浮层或卡片最大尺寸时，必须同时扣除底部或边缘避让区（如 `avoid_bottom`），防止坐标夹紧后底边越界压入禁区。

## Git 工作流

- 主分支 `main`，受保护：只通过 PR 合并。
- 一个任务一个分支：`feat/<任务编号>-<模块>`，例如 `feat/01-winapi`。
- 提交信息用中文或英文都行，格式 `<模块>: <做了什么>`，例如 `store: 支持导出 JSON`。
- 发版仅限用户明确要求。业务与修复先分别提交、审核和测试，再走 `release/vX.Y.Z` PR。新版统一 `app/package.json`、`app/src-tauri/Cargo.toml` 的应用包与 `app/src-tauri/tauri.conf.json` 三处版本，同步锁文件。旧版仍统一 `pyproject.toml`、`src/wm/__init__.py`、`uv.lock`。只改目标工程，未指定版本只递增补丁位，合并后在合并提交上打同版本 tag 并推送。
- 改打包配置（`scripts/` 下的 spec、iss、构建脚本，`assets/`）的 PR 会自动跑“打包检查”工作流，只构建不发布；它没过不要合并。
- PR 描述必须包含：做了什么、怎么测的（命令 + 手动清单勾选）、已知问题。
- 合并前本地通过：`uv run ruff format --check . && uv run ruff check . && uv run pytest`。
- 71 建立工程后，新版改动另在 `app/` 依次运行 `npm ci`、`npm run lint`、`npm test`、`npm run build`，再在 `app/src-tauri/` 运行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`。打包验证回到 `app/` 运行 `npm run tauri -- build --bundles nsis`，72 接入 CI 后核对实际作业。
- **直接开 PR（不用 Draft 省额度）**：本地检查与交叉审核通过后直接开 PR，不用刻意用 Draft PR 省额度，也不用等打磨到完美才提 PR。
- **Codex PR 审核（参考，不阻塞）**：执行者提 PR 后即可结束任务，不要等待或轮询 Bot；由主管稍后查看 `chatgpt-codex-connector[bot]` 的审查结果（`gh pr view <n> --json comments,reviews` 与 `gh api repos/<owner>/<repo>/pulls/<n>/comments`）：
  - 若有 finding，直接在对应分支修复、补回归测试，通过本地交叉审核与检查后 `git push` 更新 PR（必要时评论 `@codex review` 触发复检）；
  - 若提示额度耗尽（`status == "failed"`），在总结中诚实标注即可，不阻塞交付。
- **移交本地 Agent 真机验收**：云端完成每批或每项交付时，在汇总产物与工作总结末尾固定新增“移交本地 Windows Agent 验收提示词”章节，给出可直接复制给本地 Windows Agent 的检查与修正提示词（至少包含：分支名、本地检查命令、Windows 真机必测项、前后端文件边界）。

## 执行顺序

v0.4 从 [70](docs/tasks/70-v04-rules.md)、[71](docs/tasks/71-tauri-shell.md)、[72](docs/tasks/72-tauri-ci.md) 开始，M0 验收后再进 M1。下列为旧版顺序。

1. `00-interfaces` 单独完成并合并（串行，其余任务都依赖它）。
2. 阶段 1 并行：`01-winapi`、`02-store`、`03-hotkey-tray`；全部合并后做 `04-app-mvp`。
3. 阶段 2 并行：`10-capture`、`11-uia`、`12-scorer`；合并后做 `13-prober`，再做 `14-ui-probe`。
4. 阶段 3 = 能力 B，见 `docs/current/plan-b.md` 与 `docs/archive/v0.2-capability-b/tasks/30-39-status.md`、`33`–`40`；日常化与打磨顺延为阶段 4（概要在 `docs/archive/v0.1-capability-a/tasks/20-later.md`）。
