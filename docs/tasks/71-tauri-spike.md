# 任务 71：框架对比预研 · Tauri 2（Rust + React/TypeScript）

开始前读 `AGENTS.md`。本任务与任务 72（C# + WinUI 3，另一位执行者并行做）用完全相同的 Demo 与测量口径，见下方“共同部分”。

- **分支**：`feat/71-tauri-spike`
- **只允许新增**：`scripts/spikes/tauri-stage/`（Demo 工程 + 测量脚本 + `.gitignore`）、`docs/research/framework-spike-tauri.md`（报告）、`docs/tasks/71-tauri-spike.md`（把本任务书原文存进去）。不要写 `docs/research/framework-spike.md`（主管汇总时写）。
- **技术选型**：Tauri 2 稳定版；前端 React + TypeScript + Vite（样式用 Tailwind 或 CSS 变量均可，令牌集中一处）；舞台层用 Canvas2D 或 WebGL（可用 PixiJS，选型理由写进报告）；材质用 `window-vibrancy` 或直接 DWM API；Win32 用官方 `windows` crate。托盘、全局快捷键用 Tauri 官方插件或 `windows` crate，择优并说明。
- **环境**：本机没有 Rust。请用 `winget install Rustlang.Rustup --scope user`（或官方 rustup-init）安装 stable `x86_64-pc-windows-msvc` 工具链；本机已有 VS 2022 Community、Windows SDK 22621、Node 24、WebView2 158。安装步骤与耗时写进报告。
- **Tauri 特别要测清楚的点**：WebView2 的进程树内存（M2 要含所有 msedgewebview2 子进程）；舞台层隐藏时 WebView2 是否能降内存（如 `MemoryUsageTargetLevel` 低档）以及这对 M3 首帧的影响——给出“预热常驻”与“按需创建”两种策略的 M2/M3 对照；透明窗口在 2560×1440 的帧率；设置窗口关闭后内存是否回落。
- **与另一位执行者同机并行，必须遵守：**
  - **测量互斥**：正式测量（M1–M9）前，用 PowerShell 以独占方式创建锁文件 `G:\Temp\awm-spike-measure.lock`（`New-Item` 失败即说明对方在测）；被占用时在同一条命令里阻塞等待（脚本内 `Start-Sleep 30` 循环，最长 90 分钟），不要反复调用模型轮询；测完立即删除锁。开发调试期间不需要锁，但不要在对方测量时跑压力动画。
  - **快捷键覆盖共同部分**：本任务用 `Ctrl+Alt+F11` 排布、`Ctrl+Alt+F12` 撤销（共同部分写的 Ctrl+Alt+F11/F12 只是示例）。

## 共同部分（任务 71 Tauri 与任务 72 WinUI 3 完全相同，两份 Demo 必须做同样的事、用同样的口径测，结果才可比）

### 背景

用户在评估是否把整个软件（现为 Python + PySide6）重写。候选：① Tauri 2（Rust 后端 + React/TypeScript 前端）；② C# + WinUI 3 + .NET 10（Native AOT 可选）。用户的三条标准：**性能（启动快、执行快、内存低）**、**前端美观与自由度**、**后端易维护**。本任务是做一个极简 Demo 拿数据，**不是**开始重写，不碰 `src/`。

产品愿景（必须遵守）：界面层 = Windows Fluent 材质 + Linear 式极简（克制灰阶、1 px 细描边、大圆角）；舞台层 = 用户执行排布时全屏出现的“工程制图工作台”线稿动画（不写实）。

参考：上一轮 Qt Quick 预研在分支 `feat/70-qtquick-spike`（PR #101），`scripts/spikes/qtquick/Stage.qml` 与 `stage_common.py` 有舞台层时间轴，`docs/research/qt-quick-spike.md` 有 Qt Quick / QPainter 的帧时间数据，用 `git show origin/feat/70-qtquick-spike:<path>` 读，**沿用它的时间轴与统计口径**，便于三方对比。

**授权：** DeskBox（GPL-3.0）、Folia（AGPL-3.0）等只能看思路，不得复制代码。

### Demo 功能（最小集合，不多做）

1. **托盘常驻**：启动后只有托盘图标（菜单：设置 / 退出）。
2. **全局快捷键 `Ctrl+Alt+F11`**（避开本仓库现有程序的热键）：
   - 取前台窗口；排除桌面、任务栏、自己的窗口、最小化窗口（排除时只写日志不动）。
   - **先把原始矩形和 showCmd 压入撤销栈**，再按 DPI 正确（Per-Monitor V2，物理像素，`DWMWA_EXTENDED_FRAME_BOUNDS` 补偿隐形边框）把它放到所在显示器工作区的**左 ⅓**，`SetWindowPos` 只调用一次，在动画开始时立即完成（动画只是叠在上面的演示层，不推迟落位）。
   - 同时在舞台层播放制图动画。
   - `Ctrl+Alt+F12` 撤销：还原上一次的矩形和 showCmd。
   - 每次操作写一行日志：时间、hwnd、进程名、原矩形、目标矩形、结果（成功 / 跳过 / 失败及原因）。
3. **舞台层**：全屏（2560×1440）、透明、置顶、鼠标穿透、不抢焦点、不在任务栏的窗口，**预热常驻（隐藏）**，快捷键时显示并播放：方格绘图垫淡入 → 丁字尺从屏幕边缘滑入对齐目标线 → 铅笔沿尺边逐段画出目标矩形（笔迹渐显、轻微抖动）→ 窗口幻影落入框内 → 工具撤出、整体淡出。时长按 #101 的时间轴。动画结束后隐藏窗口且**渲染循环必须停**。另加启动参数 `--particles N`（默认 0）叠加 N 个小线段/字符粒子做压力测试。
4. **设置窗口（界面层样例）**：从托盘打开；无边框 + 自绘标题栏按钮（关闭按钮无障碍名“关闭窗口”）+ Mica 背景（可切 Acrylic）；内容同 #101：分区“排布动画”，分段控件“关闭 / 简洁网格 / 制图拟物”、“快速 / 适中 / 华丽”，三个开关行（中文文案）。颜色字号集中在一个令牌文件里，不在组件里写字面量。**关闭设置窗口要真正销毁它并释放内存**（不是隐藏）。

### 测量（必须全部给出数据，做不到写“未验证”及原因，不编造）

用 Release 构建测。写一个测量脚本（PowerShell 或 `uv run python`，放在 Demo 目录），**自动化**：自己生成一个测试靶窗口（不要动用户正在用的窗口），置前台，用 `SendInput` 发快捷键，再撤销，循环。

| # | 指标 | 口径 |
| --- | --- | --- |
| M1 | 冷启动到托盘就绪 | 进程启动到托盘图标创建，ms，5 次取中位数 |
| M2 | 常驻内存（空闲） | 启动 30 s 后、舞台层已预热、设置未开。**整个进程树**（含 WebView2 子进程 / 所有辅助进程）的 Private Working Set 之和，MB；同时列出各进程明细 |
| M3 | 快捷键 → 舞台层首帧 | 从收到 WM_HOTKEY 到第一帧呈现（Web：`requestAnimationFrame` 首次回调；WinUI：`CompositionTarget.Rendering` 首次或等效），10 次 p50/p95；另测“未预热”的首次 |
| M4 | 快捷键 → SetWindowPos 完成 | ms，10 次 p50/p95 |
| M5 | 动画帧间隔 | 默认（无粒子）与 `--particles 4000` 各 3 次：p50/p95/p99、掉帧数（> 1.5 × 刷新周期）；写明显示器刷新率 |
| M6 | 动画期间 CPU% / GPU% | 进程树合计，CPU 单核 = 100% 口径（与 #101 一致） |
| M7 | 设置窗口 | 首次打开到可见首帧 ms、第二次打开 ms、打开时进程树内存、关闭 10 s 后内存（看是否回落） |
| M8 | 分发体积 | Release 产物需要分发的文件总大小（不含系统自带的 WebView2 / .NET 若框架依赖则写明需要的运行时及其大小）；若做了单文件或安装包也列出 |
| M9 | 材质 | Mica / Acrylic 在本机（Win11 build 26300）的实际表现，拖动是否卡顿；文字描述，截图只放 `%LOCALAPPDATA%\AdaptiveWM\debug\`，不提交 |
| M10 | 开发体验 | 代码行数（按语言）、首次构建与增量构建耗时、遇到的坑、哪些地方需要写底层互操作代码、你对“后续加功能是否顺手”的判断 |

另外手动验收（写进报告，用户真机复核）：用记事本做真实目标窗口，快捷键后落在左 ⅓、撤销后还原；舞台层期间鼠标点击能穿透到下面的窗口；动画期间焦点不变。

### 约束

- 动真实窗口必须有撤销栈与逐窗口日志；Demo 退出时不留进程。
- 构建产物（`target/`、`node_modules/`、`bin/`、`obj/`、安装包）不得提交，在 Demo 目录放 `.gitignore`。
- 不改 `src/`、`pyproject.toml`、`uv.lock`、`scripts/AdaptiveWM.spec`、CI 配置。
- 注释中文、标识符英文。单文件 ≤ 400 行、函数 ≤ 40 行（超出在报告说明）。
- 不要反复跑仓库的全量 pytest；push 前跑一次 `uv run ruff format --check . && uv run ruff check . && uv run pytest -q`（只要你的改动没有引入 Python 问题即可）。
- 需求不清先 `ask` 我，不要猜。

### 交付

- 分支见各自任务；PR 目标 `main`，开 PR 前 rebase 最新 `main`。PR 描述：做了什么 / 怎么测（命令 + 上表）/ 已知问题，末尾加“移交本地 Windows Agent 验收提示词”章节。
- **提 PR 后立即 `worker_done`，不等 CI 或 Codex Bot。** `worker_done` 摘要给出 M1–M8 的关键数字一行一项 + 你的一句话判断 + 未验证项。
- 提交信息格式 `spike: <做了什么>`。
