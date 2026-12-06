# AGENTS.md — 给所有 Agent 的规则

本仓库是一个 Windows 托盘小工具：**内容感知自适应窗口管理器**。所有在本仓库工作的 Agent（包括 Antigravity Swarm 中的每个子 Agent）开始前必须读完本文件和 `docs/plan.md`，再读自己领到的 `docs/tasks/*.md`。

## 项目一句话

按一个快捷键，当前窗口变成“内容刚好装下、面积尽量小”的尺寸，结果按应用缓存，下次 100 ms 内恢复。先做能力 A（单窗口），能力 B（多窗口 + 本地视觉模型排布）只做预研。

> 项目根目录的 `smart_window_layout_handoff.md` 是更早的一版规格，里面的工程坑点和撤销栈设计已吸收进本仓库的任务文件。两者冲突时（例如快捷键、目录结构、依赖选型），**以 `AGENTS.md`、`docs/plan.md` 和 `docs/tasks/` 为准**。

## 技术栈（已定，不要更换）

- Python 3.12，依赖管理用 **uv**（`uv sync`、`uv run`），不要用 pip/poetry/conda。
- GUI：**PySide6**。Windows 接口：`ctypes` 优先，必要时 `pywin32`。
- UI Automation：`uiautomation` 包（备选 `pywinauto`）。截图：`windows-capture`（Windows Graphics Capture），备选 `PrintWindow`。
- 图像：`numpy`、`opencv-python`（Windows，windows-capture 依赖）/ `opencv-python-headless`（其他平台）。存储：标准库 `sqlite3`。
- 视觉模型：只通过 OpenAI 兼容接口（`openai` 包）调用，`base_url` / `model` / `api_key` 来自配置，本地默认 Ollama。
- 代码风格 `ruff`（format + check），测试 `pytest`，类型标注必须写，`mypy --strict` 尽量通过。
- 仅支持 Windows 10/11。开发者硬件：RTX 4080 Laptop（12 GB），单屏 2560×1440。

## 目录

```
src/wm/            包根，模块名见下表
tests/             pytest，与模块同名：tests/test_store.py
docs/plan.md       计划书（产品意图，冲突时以它为准）
docs/tasks/        任务文件，一个文件一个任务，含验收标准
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
| `wm.ui` | 设计令牌 / 主题 / 组件库 / 界面（见 `docs/design-system.md`）：浮层、结果提示、配置库、设置页 | 2–3 |
| `wm.vlm` | 窗口截图打标签，可插拔后端 | 3（任务 33） |
| `wm.classify` / `wm.envelope` | 窗口理解、尺寸包络 | 3（#15） |
| `wm.arrange` | 排布求解、基准、应用、管线 | 3（#15、37、39） |
| `wm.learn` | 前台追踪、场景记忆、权重学习 | 3（任务 34） |

## 硬性规则

1. **只改自己任务范围内的文件。** 需要改 `wm.types` 或别人的模块接口时，不要直接改，在 PR 描述里写“接口变更请求”。
2. **接口先行。** 公共函数签名以 `docs/tasks/00-interfaces.md` 为准；实现可以加私有函数，不要改公共签名。
3. **DPI：** 程序入口最先调用 `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`；所有坐标都是物理像素。
4. **尺寸以可见边框为准：** 用 `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` 读，设置时补偿隐形阴影边。
5. **不阻塞 UI 线程：** 探测、截图、模型调用都放到工作线程，用 Qt 信号回到主线程。
6. **不联网，除非配置明确开启云端 VLM。** 截图不得写到仓库目录；调试截图写到 `%LOCALAPPDATA%\AdaptiveWM\debug\`。
7. **撤销安全网：** 任何移动或缩放窗口之前，先把原始矩形和 `showCmd` 压入撤销栈；探测中途出错也要在 `finally` 里还原。
8. **可测试：** 纯逻辑（`store`、`scorer`、`prober` 的搜索策略）必须有单元测试；依赖真实窗口的部分写进任务文件里的“手动测试清单”，并在 PR 里勾选。
9. **注释用中文，标识符用英文。** 开发者在借这个项目学习编程，关键函数写清“为什么这样做”。
10. 不要提交：虚拟环境、`dist/`、`build/`、`*.db`、截图、`.env`、任何 API Key。
11. 界面代码只用 `wm.ui.widgets` 组件和 `wm.ui.tokens` 令牌，禁止颜色字面量，详见 `docs/design-system.md`。

## Git 工作流

- 主分支 `main`，受保护：只通过 PR 合并。
- 一个任务一个分支：`feat/<任务编号>-<模块>`，例如 `feat/01-winapi`。
- 提交信息用中文或英文都行，格式 `<模块>: <做了什么>`，例如 `store: 支持导出 JSON`。
- PR 描述必须包含：做了什么、怎么测的（命令 + 手动清单勾选）、已知问题。
- 合并前本地通过：`uv run ruff format --check . && uv run ruff check . && uv run pytest`。

## 执行顺序

1. `00-interfaces` 单独完成并合并（串行，其余任务都依赖它）。
2. 阶段 1 并行：`01-winapi`、`02-store`、`03-hotkey-tray`；全部合并后做 `04-app-mvp`。
3. 阶段 2 并行：`10-capture`、`11-uia`、`12-scorer`；合并后做 `13-prober`，再做 `14-ui-probe`。
4. 阶段 3 = 能力 B，见 `docs/plan-b.md` 与 `docs/tasks/30-39-status.md`、`33`–`40`；日常化与打磨顺延为阶段 4（概要在 `20-later.md`）。
