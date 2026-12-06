# SmartWindowLayout — Windows 内容感知自适应窗口管理器交接文档（MVP 规格书）

> **交接对象**：AI 编程助手（Antigravity / Claude Code）
> **目标平台**：Windows 10 / Windows 11（x64，支持高 DPI 缩放）
> **开发目标**：搭建可运行的最小可行原型（MVP），验证“单窗口最优比例探测”与“桌面多窗口内容感知自动排布”两大核心能力。

## 1. 背景与产品愿景

Windows 桌面在日常多任务使用中存在两个核心痛点：

1. **单窗口变形难恢复**：窗口被手动拖拽缩放后，容易进入过窄或过宽的尴尬比例（文字挤压、出现横向滚动条、工具栏折叠或大片无效留白），且系统重启后软件通常会通过 [`GetWindowPlacement`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowplacement) 等机制记住变形后的尺寸，没有“一键恢复最优比例”的通用按键。
2. **多窗口排布缺语义**：现有工具要么只做固定像素预设（如 [Sizer 4.0](https://www.brianapps.net/sizer4/)）、人工快照（如 [PowerToys Workspaces](https://learn.microsoft.com/zh-tw/windows/powertoys/workspaces)），要么只做不看内容的几何平铺（如 [GlazeWM](https://github.com/glzr-io/glazewm)），无法理解窗口里**正在显示什么内容**。

本项目旨在构建一款**内容感知型自适应窗口管理器（Content-Aware Adaptive Window Manager）**，聚焦两大核心能力：

* **能力 A（单体优化）**：针对当前单个活动窗口，通过外部结构探测与视觉评估，寻找“有效内容显示尽量多、占用桌面面积尽量小”的最优长宽比与尺寸，并缓存结果以供后续一键毫秒级恢复。
* **能力 B（整体排布）**：针对当前桌面上已打开的若干可见窗口，通过窗口元数据 + 截屏/多模态模型（VLM）理解各软件类型与当前内容形态，将其自动组合为最方便查看与操作的桌面布局。

## 2. MVP 范围与交互设计

### 核心交互（全局快捷键驱动）

| 快捷键（可配置） | 功能 | 行为说明 |
| :--- | :--- | :--- |
| `Ctrl + Alt + O` | **单窗口最优比例适配（Optimize Active）** | 优先读取本地缓存比例；若无缓存则执行探测算法，将当前活动窗口缩放到最优紧凑尺寸并居中/靠边归位 |
| `Ctrl + Alt + L` | **桌面整体智能排布（Layout Desktop）** | 采集当前显示器上所有正常可见顶层窗口的信息与截图，经 VLM 分类与布局求解器计算后，一次性完成所有窗口排布 |
| `Ctrl + Alt + Z` | **一键撤销（Undo Layout）** | 从内存撤销栈恢复上一次操作前的所有窗口坐标与尺寸，确保实验安全 |

### MVP 明确不做（Non-Goals）

* 不接管 Windows 原生窗口管理器（不做常驻 Hook 拦截所有拖拽事件）。
* 不处理全屏独占游戏、无边框覆盖层（Overlay）或自绘 DirectX 特殊窗口（自动过滤跳过）。
* 不做持续后台轮询截屏（仅在用户按下快捷键或命令行触发时按需执行，兼顾隐私与性能）。

## 3. 推荐技术栈与工程结构

建议优先使用 **Python 3.11+** 搭建原型，生态完整、便于快速迭代调试；核心模块均保持解耦，后续可按需用 Rust/C# 重写底层。

### 核心依赖

* **窗口控制（Win32）**：`pywin32` + `ctypes`（调用 `EnumWindows`、`SetWindowPos`、`GetWindowPlacement`、`DwmGetWindowAttribute`、`GetMonitorInfo`）。
* **结构探测（UIA）**：[`uiautomation`](https://github.com/yinkaisheng/Python-UIAutomation-for-Windows)（封装 Microsoft UI Automation，用于读取控件树与滚动条状态）。
* **高速截屏与视觉评估**：`mss` + `Pillow` + `numpy` / `opencv-python`（窗口区域截图、留白率与边缘信息密度计算）。
* **多模态模型接口**：统一封装 OpenAI-compatible / Gemini API 客户端（API Key 与模型名通过 `.env` 注入，不硬编码）。
* **交互与配置**：`pydantic`（强类型数据结构与 VLM JSON 校验）、`pynput` 或 `keyboard`（全局热键）、`pystray`（可选系统托盘）。

### 建议目录结构

```text
smart_window_layout/
├── .env.example              # VLM API_KEY / BASE_URL / MODEL 配置示例
├── pyproject.toml            # 依赖声明
├── config.yaml               # 快捷键、忽略进程白名单、探测步长等配置
├── profiles.json             # 本地缓存：各应用已测出的最优比例与断点
└── src/
    ├── main.py               # 入口：CLI（支持 --dry-run）与全局热键监听
    ├── schemas.py            # Pydantic 模型：WindowInfo, LayoutPlan, AppProfile
    ├── window_ops.py         # Win32 窗口枚举、DPI 适配、隐形边框补偿、移动与撤销栈
    ├── inspector.py          # 窗口元数据 + UIA 滚动条检测 + 窗口精准截屏
    ├── single_optimizer.py   # 能力 A：单窗口最优比例探测与评分算法
    ├── vlm_classifier.py     # 多模态调用：识别窗口内容形态、主次权重与推荐比例
    ├── desktop_planner.py    # 能力 B：2D 约束布局求解器（坐标计算与防重叠）
    └── profile_store.py      # 本地规则缓存读写
```

## 4. 核心算法设计

### 4.1 能力 A：单窗口最优长宽比探测（`single_optimizer.py`）

单窗口优化遵循 **“缓存优先 → 结构探测 → 视觉兜底”** 三级策略，尽量减少窗口动态缩放带来的视觉闪烁：

1. **第一级：缓存命中（< 50ms）**
   * 按 `(exe_name, monitor_width, monitor_height, dpi_scale)` 查询 `profiles.json`。若命中且用户未强制重新探测，直接应用已保存的最优宽高。
2. **第二级：UIA 结构探测（无 VLM 成本，适用于标准 Win32 / WPF / 支持 UIA 的应用）**
   * 获取窗口最小尺寸下限（参考 Win32 [`WM_GETMINMAXINFO`](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-getminmaxinfo) 或探测最小可收缩边界）。
   * 读取主内容区的 UIA [`ScrollPattern`](https://learn.microsoft.com/en-us/dotnet/api/system.windows.automation.scrollpattern?view=windowsdesktop-10.0)，重点检查 [`HorizontalViewSize`](https://learn.microsoft.com/zh-tw/DOTNET/api/system.windows.automation.scrollpattern.scrollpatterninformation.horizontalviewsize?view=netframework-4.8)（当前可视宽度占内容总宽度的百分比，100.0 表示无横向截断）。
   * **二分搜索紧凑宽度**：在 `[min_w, work_area_w * 0.85]` 范围内做有限次（建议最多 5–6 次）二分探测，寻找满足 `HorizontalViewSize >= 99.5` 的最小宽度 `W*`，并结合常见阅读/工作长宽比或内容高度确定 `H*`。
3. **第三级：视觉信息密度评估 / VLM 兜底（适用于 Electron、网页或无 UIA 滚动条的应用）**
   * 在少量候选宽高比（例如 `4:3`、`16:10`、`1:1`、`3:4` 竖屏参考比例，结合工作区尺寸）中采样截图。
   * 使用轻量图像指标计算**有效信息密度得分**：
     * 统计非纯色背景像素占比（惩罚大面积空白留白）。
     * 统计边缘/文字梯度密度（Canny / Sobel 边缘密度反映信息承载量）。
     * 结合惩罚项（过大面积惩罚、超出工作区惩罚），取“信息承载量 / 占用面积”的拐点（Pareto 最优尺寸）。
   * 可选：将当前窗口截图发给 VLM，直接询问其内容类型与推荐比例范围（如“宽屏代码编辑器”“竖版文档阅读”“窄栏聊天窗口”），作为先验约束缩小探测空间。
4. **写回缓存**：将最终尺寸写入 `profiles.json`，并支持用户微调后手动锁定。

### 4.2 能力 B：桌面整体智能排布（`desktop_planner.py`）

为保证稳定性，采用 **“VLM 负责语义理解与优先级，确定性算法负责精确像素排版”** 的混合架构（不要让大模型直接输出绝对像素坐标，避免重叠或越界）：

1. **采集桌面上下文**
   * 枚举当前目标显示器上所有可见、未最小化、非系统悬浮窗的顶层窗口，记录 `hwnd`、`exe_name`、`title`、当前矩形、最小尺寸，并截取缩略图（缩放至长边 ≤ 768px 以降低延迟与 Token 消耗）。
2. **VLM 语义分类（严格 JSON 输出）**
   * 将窗口列表与缩略图（或带编号标注的拼图）发给 VLM，要求返回每个窗口的语义角色与布局偏好：

```json
{
  "workspace_intent": "coding_with_reference",
  "windows": [
    {
      "id": 1,
      "app": "Code.exe",
      "content_type": "code_editor",
      "role": "primary",
      "preferred_aspect": "landscape",
      "min_width_ratio": 0.45,
      "priority": 1
    },
    {
      "id": 2,
      "app": "msedge.exe",
      "content_type": "technical_doc",
      "role": "secondary",
      "preferred_aspect": "portrait",
      "min_width_ratio": 0.30,
      "priority": 2
    },
    {
      "id": 3,
      "app": "WeChat.exe",
      "content_type": "chat",
      "role": "auxiliary",
      "preferred_aspect": "compact",
      "min_width_ratio": 0.20,
      "priority": 3
    }
  ]
}
```

3. **确定性 2D 布局求解器**
   * 输入：当前显示器可用工作区（`MonitorWorkArea`，自动扣除任务栏）+ 上述 VLM 语义 JSON + 本地缓存的单体最优尺寸。
   * 求解策略（MVP 先实现模板 + 权重切分，后续升级为约束优化）：
     * **2 个窗口**：按 `priority` 与 `min_width_ratio` 进行左右非对称切分（如 `65% / 35%` 或 `50% / 50%`）。
     * **3 个窗口**：采用 Master-Stack 布局（主窗口占左侧 `55%–65%` 全高，右侧上下切分给副窗口与辅助窗口；若存在 `16:9` 视频窗口，则优先按 `16:9` 锁定其高度，剩余空间给另一副窗口）。
     * **4 个及以上窗口**：高优先级 2–3 个窗口主视野平铺，低优先级辅助窗口自动压缩至侧栏或最小化/叠放，避免所有窗口被压成不可用的细条。
   * 所有输出矩形必须经过边界校验：不超出工作区、不小于各窗口最小宽高、相邻窗口严格对齐无视觉缝隙。

## 5. Windows 平台关键工程坑点（务必提前处理）

1. **DPI 缩放错位**：程序启动第一行必须声明 Per-Monitor DPI Aware V2（`SetProcessDpiAwarenessContext(-4)`），否则在 125% / 150% 缩放屏幕下，`GetWindowRect` 与截屏坐标会严重错位。
2. **Win10/11 隐形阴影边框（约 7px 缝隙）**：[`GetWindowRect`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowrect) 返回的矩形包含不可见的拖拽阴影边框，直接拿它做平铺会导致窗口之间出现明显缝隙。必须通过 `DwmGetWindowAttribute` 查询 `DWMWA_EXTENDED_FRAME_BOUNDS` 算出真实可见边框与 `GetWindowRect` 的差值（`margin_left/right/bottom`），在调用 `SetWindowPos` 时反向补偿。
3. **最大化/最小化窗口无法直接改尺寸**：对处于 `SW_SHOWMAXIMIZED` 状态的窗口直接 `SetWindowPos` 往往无效或表现异常，必须先 `ShowWindow(hwnd, SW_RESTORE)` 再调整坐标与大小。
4. **管理员权限隔离（UIPI）**：如果目标软件以管理员权限运行而本工具以普通权限运行，`SetWindowPos` 和 UIA 读取会静默失败或抛出 `COMError`。代码必须捕获异常并跳过受保护窗口，而不是崩溃。
5. **浏览器与 Electron 的 UIA 限制**：根据 [`Python-UIAutomation-for-Windows`](https://github.com/yinkaisheng/Python-UIAutomation-for-Windows/blob/master/readme_cn.md) 文档，Chrome 等浏览器默认不暴露完整内部控件树（除非带 `--force-renderer-accessibility` 启动），因此能力 A 必须支持从 UIA 自动降级到视觉评估。
6. **撤销安全网**：任何窗口移动或探测缩放前，必须把所有受影响窗口的原始 `RECT` 和 `showCmd` 压入撤销栈；哪怕探测中途报错，也要在 `finally` 块中恢复原状。

## 6. 分阶段实施路线图与验收标准

| 阶段 | 核心交付物 | 验收标准（Definition of Done） |
| :--- | :--- | :--- |
| **Phase 1：底层控制与安全网** | `window_ops.py`、`main.py` CLI | 能准确列出当前所有可见业务窗口；支持 `--dry-run` 仅打印计划；移动/缩放窗口时在 100%/150% DPI 下均无隐形边框缝隙；`Undo` 能 100% 还原原状态 |
| **Phase 2：单体最优比例原型** | `inspector.py`、`single_optimizer.py`、`profile_store.py` | 选中一个被拉变形的窗口运行命令后，能通过 UIA 滚动条检测或视觉密度评分将其缩放到无横向挤压的紧凑比例，并写入 `profiles.json` 实现二次调用秒级恢复 |
| **Phase 3：桌面智能排布** | `vlm_classifier.py`、`desktop_planner.py` | 同时打开 2–4 个不同类型窗口（如 IDE + 浏览器文档 + 微信/记事本），能通过截图 + VLM 识别角色并自动完成合理的非对称排布 |
| **Phase 4：日常可用性打磨** | 全局热键、系统托盘、`config.yaml` | 后台静默驻留，`Ctrl+Alt+O / L / Z` 响应稳定，支持配置忽略进程名单与多显示器隔离 |

## 7. 给 agy / cc 的直接启动指令

把本文档放入新建项目根目录后，可直接向编程助手发送以下指令启动开发：

> 请先通读项目根目录的 `smart_window_layout_handoff.md`，严格按照其中的目录结构、Windows 工程坑点与分阶段路线图推进。
> 第一步请仅实现 **Phase 1（底层窗口控制、DPI 适配、隐形边框补偿、撤销栈与 `--dry-run` CLI）**，并附带一个可在本地直接运行的自测脚本（例如列举当前可见窗口并打印其可见边框与隐形边距），确认 Phase 1 跑通后再进入 Phase 2。
