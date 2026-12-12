# 任务 72：框架对比预研 · C# + WinUI 3（.NET 10）

开始前读 `AGENTS.md`。本任务与任务 71（Tauri，另一位执行者并行做）用完全相同的 Demo 与测量口径，见下方“共同部分”。

- **分支**：`feat/72-winui-spike`
- **只允许新增**：`scripts/spikes/winui-stage/`（Demo 工程 + 测量脚本 + `.gitignore`）、`docs/research/framework-spike-winui.md`（报告）、`docs/tasks/72-winui-spike.md`（把本任务书原文存进去）。不要写 `docs/research/framework-spike.md`（主管汇总时写）。
- **技术选型**：.NET 10 SDK（本机已有 10.0.403）+ Windows App SDK 稳定版（NuGet，非打包 `WindowsPackageType=None`）；界面层可用 CommunityToolkit（Segmented、SettingsControls）与 WinUIEx；Win32 用 CsWin32 或 P/Invoke。**分别给出普通 JIT 与 Native AOT（若能构建成功）两组 M1/M2/M8 数据**，AOT 构建不了就如实写原因。
- **环境**：本机已有 VS 2022 Community、Windows SDK 22621、.NET 10 SDK。缺的工作负载/包请说明并安装，步骤写进报告。
- **WinUI 3 特别要测清楚的点**：WinUI 3 原生不支持透明窗口，舞台层的全屏透明穿透要选一条路实现并说明理由（例如：Win32 分层/无重定向窗口 + Windows.UI.Composition / DirectComposition 视觉树 + Win2D 或 Composition 形状绘制；或 WinUI 窗口 + 透明 SystemBackdrop 等），记录踩坑；透明窗口在 2560×1440 的帧率；设置窗口关闭后内存是否回落（必要时像 DeskBox 那样独立进程，若采用请把两种都测）。

- **与另一位执行者同机并行，必须遵守：**
  - **测量互斥**：正式测量（M1–M9）前，用 PowerShell 以独占方式创建锁文件 `G:\Temp\awm-spike-measure.lock`（`New-Item` 失败即说明对方在测）；被占用时在同一条命令里阻塞等待（脚本内 `Start-Sleep 30` 循环，最长 90 分钟），不要反复调用模型轮询；测完立即删除锁。开发调试期间不需要锁，但不要在对方测量时跑压力动画。
  - **快捷键覆盖共同部分**：本任务用 `Ctrl+Alt+F9` 排布、`Ctrl+Alt+F10` 撤销（共同部分写的 Ctrl+Alt+F11/F12 只是示例）。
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
- 提交信息格式 `spike: <做了什么>`.

## 第二轮 · 2026-12-12 · 四窗切换与只读结构分析

本轮按项目数据目录中的《2026-12-12-v0.4-开发路线选择与双原型开工报告》和第二轮派工执行。保留第一轮数据。PR #102 为预研，保持开放，不合并。起点 `1a4095e`，目标 `main`。正式程序、安装包、公共依赖均不变。

- 从 `spike-fixtures/v1/run/members.json` 取 A–D，按 `tokens.json` 实现右缘胶囊。先核对悬停、滚轮、前台、穿透和离开收起，再接预览、会话外观页和显式诊断。新入口不注册排布热键。
- 调试、验收、录屏均独占 `G:\Temp\awm-spike-measure.lock`，30 秒后仍占用则让出。只操作本轮核实过的夹具和原型。验证焦点、点击、滚轮、Tab 去向和关闭清理。遇到接管停止输入，保护成员只允许激活和显示图标。
- 先完成 JIT Release，再用 AOT 验证全流程。排名只取 JIT。真实应用样本由用户准备，诊断只输出结构信号，超时和无法判断分别标记。严禁保存文本、标题、URL 和完整树。
- `cases.json` 的真实用例和内部故障注入分别核对。收集五次启动、预热后各三十次展开和切换、正反滚动、设置反复开关、内存及 CPU。录像与原始日志仅保留在本地调试目录。结果及未测项见[报告第二轮](../research/framework-spike-winui.md)。

### 复现第二轮

在当前工作区根目录的 PowerShell 7 下执行。先验证仓库外夹具 v1.2 的 SHA256SUMS.txt。自动验收将创建和关闭靶窗并短暂接管光标，请在无人使用桌面的时段按顺序运行。

```powershell
$spike = 'scripts/spikes/winui-stage'
$fixture = (Resolve-Path '../../spike-fixtures/v1').Path
$env:Path += ";${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer"
$env:PYTHONUTF8 = '1'
$env:PYTHONDONTWRITEBYTECODE = '1'
dotnet publish "$spike/WinUIStage.csproj" -c Release --artifacts-path "$spike/obj/jit-release" -o "$spike/out/jit"
$p = Start-Process "$spike/out/jit/WinUIStage.exe" -ArgumentList "--stack-tests `"$fixture`"" -WindowStyle Hidden -Wait -PassThru
if ($p.ExitCode) { throw '核心测试失败' }
uv run python "$spike/dock_check.py" jit flow
uv run python "$spike/dock_check.py" jit measure
uv run python "$spike/dock_check.py" jit resources
uv run python "$spike/dock_check.py" jit clip
dotnet publish "$spike/WinUIStage.csproj" -c Release -p:PublishAot=true --artifacts-path "$spike/obj/aot-release" -o "$spike/out/aot"
$p = Start-Process "$spike/out/aot/WinUIStage.exe" -ArgumentList "--stack-tests `"$fixture`"" -WindowStyle Hidden -Wait -PassThru
if ($p.ExitCode) { throw 'AOT 核心测试失败' }
uv run python "$spike/dock_check.py" aot flow
```

手动体验时由主管持锁运行夹具 targets.py start，之后执行 `& "$spike/out/jit/WinUIStage.exe" --dock $fixture`。右键胶囊进入设置。用夹具 targets.py stop 关闭全部靶窗后原型自动退出。确认进程退出后释放本次锁。请勿无参数运行第一轮热键入口。

单窗诊断命令在工作区根目录运行。30 秒内左键点击用户明确选择的非隐私窗口。两次样本各一行，左至右为时戳、动作、匿名 ID、轮次、栏数或未知、毫秒、节点数、类型/深度/可见/物理矩形样例和时间。进程白名单限 Antigravity、WindowsTerminal、msedge 和原型自身，并检查用户本地保护名单。未知、被保护或未选定时跳过。

```powershell
$p = Start-Process 'scripts/spikes/winui-stage/out/jit/WinUIStage.exe' -ArgumentList '--pick' -WindowStyle Hidden -Wait -PassThru; Get-Content "$env:LOCALAPPDATA\AdaptiveWM\debug\winui-stage\run-$($p.Id).tsv"
```

### 验收清单

- [x] JIT 与 AOT 的核心状态、过期回报、同句柄换进程、拒绝、预览不可用和 UIA 超时注入。
- [x] v1.1 两种构建均通过六例。v1.2 JIT 复验通过。A 靶两种状态圆角点击穿透、坞外滚轮、悬停不抢焦点、B 收 Tab、D 可激活但不建缩略图和 UIA 任务。
- [x] 实点设置、两次打开保持滚轮开关、预览期间 B 变为保护、B 关闭后切 C、剩一窗隐藏、退出并恢复。
- [x] JIT 五次启动、30 次展开、慢速和突发各 100 步、设置 10 轮、30 秒 CPU 和关窗后 30 秒。见报告及 [CSV](../../scripts/spikes/winui-stage/results.csv)。
- [ ] 五分钟常驻、GPU 归属、125%/150% 真机、多屏、Windows 10、真实应用人工标注与盲评。
- [ ] 仓库全量检查仍有一项失败。Ruff format（232 文件）和 check 通过。pytest 仅运行一次，1673 passed、1 failed、2 skipped、1 xfailed，3 条 Qt 弃用警告，332.92 秒。tests/test_arrange_search.py:583 的 test_m10_latency_budget_n5_and_n8 实测八窗求解最快 397.37 ms，要求小于 300 ms。该求解器与测试均未修改，不归因于原型，也未越界修复或重跑。
