# 任务 70：Qt Quick / QML 技术预研（v0.4 第一个任务）

开始前读完 `AGENTS.md`、`docs/current/design-system.md`、`docs/research/liquid-glass.md`、`docs/tasks/v0.4-todo.md`。

- **分支**：`feat/70-qtquick-spike`，PR 目标 `main`，开 PR 前 rebase 最新 `main`。
- **性质**：预研，**不接入产品代码**。交付“结论 + 可复现原型 + 数据”，让主管和用户据此决定 v0.4 前端是否采用 Qt Quick。
- **只允许新增/修改**：
  - `scripts/spikes/qtquick/`（原型：一个 `.py` 入口 + `.qml` 文件 + 测量脚本）
  - `docs/research/qt-quick-spike.md`（结论报告）
  - `docs/tasks/70-qtquick-spike.md`（把本任务书原文存进去，方便以后查）
  - 不改 `src/`、`pyproject.toml`、`uv.lock`、`scripts/AdaptiveWM.spec`（要试打包就在草稿目录复制一份 spec 改）。PySide6 自带 QtQuick，**不新增依赖**。

## 背景与已定方向（不要推翻，只验证可行性）

用户 2026-12-11 拍板：v0.4 前端 = **Windows 官方 Fluent 材质为底 + Linear/Raycast 式极简排版**。不在 Windows 上硬做液态玻璃折射；液态感最多是焦点元素的高光/弹性动效点缀。参考样本是 Electron 项目 token-monitor 的“额度面板”：

- 深色半透明玻璃（alpha≈0.5，不是白毛玻璃），磨砂来自 `DWMWA_SYSTEMBACKDROP_TYPE`（Acrylic / Mica / Mica Alt）；
- 单一主角大数字 + 小号大写加字距标签；界面灰阶，只让数据带色；
- 1 px 浅描边 + 大圆角；胶囊分段控件；
- 无边框窗口 + 自绘标题栏按钮（圆角方形玻璃小按钮）。

磨砂实现参考：`DWMWA_SYSTEMBACKDROP_TYPE` + 圆角偏好（`DWMWA_WINDOW_CORNER_PREFERENCE`=33）+ 去边框色（`DWMWA_BORDER_COLOR`=34）；旧系统回退 `SetWindowCompositionAttribute` 的 `ACCENT_ENABLE_ACRYLICBLURBEHIND`。用 `ctypes`。仓库里 `src/wm/ui/effects.py`（Mica）和 `src/wm/ui/dwm_ghost.py` 是现成的 ctypes 参考，只读不改。

## 要回答的问题

1. **Acrylic + QQuickWindow 能不能干净地共存？** 无边框、透明清屏色、圆角、Acrylic/Mica/Mica Alt 三种材质切换，是否有黑底、白边、圆角漏底、拖动卡顿、DPI（2560×1440，缩放 100%/150% 各试）问题？Windows 10 回退路径能走通吗（没有 Win10 机器就如实写“未验证”）。
2. **能否用 QML 复刻“额度面板”一屏？** 内容：标题栏（自绘最小化/关闭按钮）、胶囊分段控件（例如“今日 / 本周 / 本月”，点击有弹簧滑块动画）、一个大数字 + 小号大写标签、两三行灰阶指标带一个有色数据条、1 px 描边大圆角卡片。数据用假数据，**颜色/字号全部来自一个 `Tokens.qml`（单例），不在其他 QML 里写字面量**，以便将来对接 `wm.ui.tokens`。
3. **性能**：2560×1440 下 60 fps 是否稳。分别测：静止、胶囊滑块动画期间、窗口拖动期间、持续弹簧动画（用 `QQuickWindow.frameSwapped` 计帧间隔，输出 p50/p95/p99 与掉帧数；同时记录进程 CPU% 与 GPU 占用的粗略值）。静止时渲染循环是否真的停下（`frameSwapped` 不再触发）。
4. **安装包体积增量**：对比“现状基线”与“引入 QtQuick 后”的 PyInstaller 单文件 exe 体积。做法：在草稿目录复制 `scripts/AdaptiveWM.spec`，分别构建（构建命令见 `docs/current/packaging.md`，PyInstaller 版本固定 6.22.3），记录两个 exe 的字节数、差值、QtQuick 带进来的主要 DLL/QML 插件目录大小；列出能裁掉的（例如只带 QtQuick + QtQuick.Controls 的 Basic 样式，不带 Qt Quick 3D/WebEngine/Multimedia）。**构建产物不得提交、不得写进仓库目录**。
5. **与现有 Widgets 界面共存**：同一进程里 QApplication + QQmlApplicationEngine 能否并存；QML 窗口里能否通过信号槽/`QObject` 属性读写 Python 数据（做一个最小的 Python 对象暴露给 QML，按钮点击回调到 Python 并更新界面）；无障碍（UIA）是否能看到 QML 控件的 `Accessible.name`（用 `scripts/ui_a11y_dump.py` 或同类方式验证，结果如实写）。
6. **结论与建议**：给出明确推荐（采用 / 部分采用 / 不采用 Qt Quick），以及不采用的话替代方案（继续 Widgets + QPainter + 同样的 DWM 材质）。如果推荐“部分采用”，说明哪些窗口适合上 QML（例如浮层/通知/设置页）、哪些保持 Widgets。

## 验收（用例与期望，逐条在报告里打勾并附数据）

| # | 用例 | 期望 |
| --- | --- | --- |
| 1 | `uv run python scripts/spikes/qtquick/main.py` | 弹出无边框 Acrylic 圆角窗口，显示额度面板一屏；控制台无 QML 报错/警告（有则逐条列在报告里） |
| 2 | 按键 1/2/3（或原型里的切换器）切 Acrylic / Mica / Mica Alt | 三种材质下无黑底、无圆角漏底；窗口失焦时材质表现如实记录（Win11 失焦后 Mica 会变纯色，属预期，写明） |
| 3 | `uv run python scripts/spikes/qtquick/measure.py --seconds 10 --scenario idle/slider/drag/spring` | 每个场景输出一行 JSON：`{"scenario":..,"frames":..,"p50_ms":..,"p95_ms":..,"p99_ms":..,"dropped":..,"cpu_pct":..}`；idle 场景 `frames` 在前 1 s 之后应为 0（渲染循环已停）；拖动场景因需要人手，可改为脚本用 `SetWindowPos` 逐帧移动窗口来模拟 |
| 4 | 点击 QML 里的“写入 Python”按钮 | Python 端日志输出 `[spike] clicked: <值>`，QML 里的数字随 Python 属性更新 |
| 5 | 体积对比 | 报告里有表：基线 exe 字节数 / 引入 QtQuick 后字节数 / 差值 / 占比；写明构建命令与 spec 改动 |
| 6 | UIA | 报告里贴 `Accessible.name` 在 UIA 树里是否可见的实测结果 |

- 测量在**本机真实 Windows 机器**上做（开发者硬件 RTX 4080 Laptop，2560×1440），报告里写明显卡、分辨率、缩放比例、Qt/PySide6 版本、渲染后端（RHI backend：D3D11/OpenGL/Software，用 `QSG_RHI_BACKEND` 环境变量对比至少 D3D11 与 OpenGL 两种）。
- 做不到的项（例如没有 Win10）写“未验证”，不要编造数据。
- 动真实窗口的代码只动原型自己的窗口；拖动模拟只移动原型窗口。原型逐帧/逐场景在日志里写结果（场景名、窗口矩形、结果、失败原因）。
- 截图（原型界面）只放在 `%LOCALAPPDATA%\AdaptiveWM\debug\`，**不提交到仓库**；报告里用文字描述视觉问题。

## 约束

- 注释中文，标识符英文；代码风格 `ruff`；PR 前跑 `uv run ruff format --check . && uv run ruff check . && uv run pytest -q`（原型放 `scripts/`，若 ruff 对其报问题要修）。
- 开发期只跑与自己改动相关的检查，**不要反复跑全量 pytest**；push 前跑一次即可。
- 不阻塞 UI 线程；测量脚本自己的窗口自己关闭，退出时不留进程。
- 单个 `.py`/`.qml` ≤ 400 行；函数 ≤ 40 行。
- 需求不清先 `ask` 我，不要猜。

## 交付

- 提 PR（目标 `main`，描述含“做了什么 / 怎么测（命令 + 上表勾选）/ 已知问题”），**提 PR 后立即 `worker_done`，不要等 CI 或 Codex Bot**。
- `worker_done` 摘要里给出：推荐结论一句话 + 关键数据（p95 帧时间、体积增量）+ 未验证项。
- PR 描述末尾加“移交本地 Windows Agent 验收提示词”章节（分支名、检查命令、真机必测项、文件边界）。
- 提交信息格式 `spike: <做了什么>`；提交信息结尾加 `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`，PR 描述结尾加 `🤖 Generated with [Claude Code](https://claude.com/claude-code)`。

## 方向修正（主管，2026-12-11，用户已拍板）

取消“额度面板”（参考样本内容，与本产品无关）。验证内容改为：

- **A 界面层样例**：设置页“排布动画”分区（胶囊分段控件“关闭 / 简洁网格 / 制图拟物”、速度档“快速 / 适中 / 华丽”、开关行、自绘标题栏按钮、1 px 描边大圆角），颜色字号仍只来自 `Tokens.qml`；先查 Qt Quick Controls 是否自带 `FluentWinUI3`，能直接用就不自绘。
- **B 舞台层压力测试（最重要）**：2560×1440 全屏、透明、置顶、鼠标穿透浮层上的制图动画（网格逐条绘入、丁字尺滑入、铅笔逐段描出矩形、2000–5000 字符粒子）；同一段动画 ① Qt Quick ② QWidget + QPainter 各做一份，对比帧间隔、CPU/GPU、创建到首帧延迟、鼠标穿透、对 DWM 的影响；静止时渲染循环必须能停。
- 验收用例 3 的场景改为 `idle / stage-qquick / stage-qpainter / slider`；结论必须回答舞台层选哪个、界面层是否值得上 Qt Quick；数据显示 QPainter 足够就明确建议“不引入 Qt Quick”。
