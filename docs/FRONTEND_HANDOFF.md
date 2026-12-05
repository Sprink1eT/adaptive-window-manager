# AdaptiveWM 前端重构指导文档（Frontend Handoff）

> **目标读者**：负责重构 AdaptiveWM 前端界面的独立前端 Agent（如 Minimax M4）或开发者。
> **当前基线**：仓库 `main`（PR #13 `ed3ba05`），Python 3.12 + PySide6 >= 6.8，仅支持 Windows 10/11（单元测试须在 Linux `QT_QPA_PLATFORM=offscreen` 下通过）。
> **阅读顺序**：开始编码前，请先阅读本文件与仓库根目录的 `AGENTS.md`，再运行 `uv run python scripts/preview_ui.py` 查看现有界面基线。

---

## 1. 产品定位与设计北极星

### 1.1 现状诊断：为什么现有前端过于简陋

现有前端（`src/wm/ui/settings_window.py`、`overlay.py`、`toast.py`）已完成功能闭环与关键工程约束（无焦点浮层、鼠标穿透、offscreen 可测），但视觉与交互停留在早期工程原型阶段：

1. **信息架构扁平**：`SettingsWindow` 采用传统 `QTabWidget`（4 个顶部标签）+ `QGroupBox` 垂直硬堆，无主次视觉锚点，观感接近传统工具对话窗。
2. **状态页缺乏扫视效率**：运行状态、热键表、路径信息、最近记录四块等权重纵向排列，缺少核心指标（KPI）概览与视觉呼吸感。
3. **配置库缺少空间直觉**：已记住的尺寸仅以纯文本 `QTableWidget` 呈现（如 `1280×860`），用户无法一眼感知“这个尺寸在 2560×1440 屏幕上占多大比例、停靠在哪个位置”。
4. **设置与热键交互粗糙**：`QKeySequenceEdit` 外观与普通输入框无异，缺少键帽（Keycap）语义；高度策略仅靠下拉框文字描述，缺乏直观示意。
5. **浮层与提示条质感单薄**：`ProbeOverlay` 和 `ResultToast` 为基础单色边框/矩形，缺乏克制的层次过渡、尺寸变化对比徽章与柔和入场微交互。

### 1.2 设计北极星：Refined Fluent（精炼 Fluent 独立工具风）

对标 **Raycast / Linear / Microsoft PowerToys / Win11 Fluent** 的高水准独立桌面工具体验：

- **双主题，深色优先打磨**：默认跟随 Windows 11 系统亮/暗模式（`wm.ui.theme.is_dark_mode()`），并动态继承 Windows 系统强调色（`wm.ui.theme.read_accent_color()`）。深色模式采用低对比度中性炭灰阶梯（而非纯黑 `#000000`），浅色模式采用柔和云灰画布配纯白卡片。
- **高信息密度，清晰层级**：通过“画布底色 → 侧边栏 → 卡片表面 → 悬浮/强调元素”四层明度阶梯 + 1px 细腻语义边框建立层次，减少无意义的粗边框和嵌套 `QGroupBox`。
- **克制动效，零廉价感**：
  - 严禁使用高饱和彩虹渐变、大面积霓虹发光、无意义弹跳动画；
  - 所有微动效控制在 `120–180 ms` 内（`OutCubic`），且必须支持无动画降级（或随系统/配置关闭）。
- **工具感与精准感**：所有像素尺寸、分辨率、DPI、快捷键、耗时统一使用等宽字体（Tabular Numerals）与徽章/键帽容器，保证数字纵向对齐、扫视极快。

### 1.3 Design Token 体系

建议在 `src/wm/ui/tokens.py`（或在 `src/wm/ui/theme.py` 扩展）中集中定义以下 Token，禁止在业务页面中散落写死十六进制色值。

#### 颜色 Token（Dark / Light）

| Token 名称 | Dark 暗色主题 | Light 亮色主题 | 用途 |
| --- | --- | --- | --- |
| `bg.canvas` | `#16171A` | `#F4F5F7` | 主内容区画布底色 |
| `bg.sidebar` | `#1C1E22` | `#ECEEF2` | 左侧导航栏底色 |
| `bg.surface` | `#22252A` | `#FFFFFF` | 标准卡片、表格、面板底色 |
| `bg.surface_elevated` | `#2A2E35` | `#F9FAFB` | 悬停卡片、表头、次级按钮、键帽底色 |
| `bg.surface_hover` | `#323740` | `#F0F2F5` | 交互态悬停底色 |
| `bg.input` | `#191B1F` | `#FFFFFF` | 输入框、搜索栏、下拉框底色 |
| `border.subtle` | `rgba(255, 255, 255, 0.07)` | `rgba(0, 0, 0, 0.06)` | 卡片分隔线、表格行分隔 |
| `border.default` | `rgba(255, 255, 255, 0.12)` | `rgba(0, 0, 0, 0.12)` | 按钮边框、输入框默认边框 |
| `border.strong` | `rgba(255, 255, 255, 0.20)` | `rgba(0, 0, 0, 0.22)` | 键帽边框、悬停边框 |
| `text.primary` | `#F3F4F6` | `#111827` | 主标题、正文、关键数值 |
| `text.secondary` | `#A1A7B3` | `#4B5563` | 副标题、表头、次要说明 |
| `text.muted` | `#6E7582` | `#8B92A0` | 占位符、禁用文案、路径次要信息 |
| `accent.base` | 动态读取（默认 `#0078D4`） | 动态读取（默认 `#0078D4`） | 主按钮、选中态、探测边框、进度条 |
| `accent.hover` | `accent.base` 提亮 8% | `accent.base` 压暗 8% | 主按钮悬停 |
| `accent.subtle_bg` | `accent.base` @ 16% alpha | `accent.base` @ 10% alpha | 导航激活底色、手动偏好徽章底色 |
| `status.success` | `#34D399`（底 14% alpha） | `#059669`（底 10% alpha） | 运行中、已适配、热键已注册 |
| `status.warning` | `#FBBF24`（底 14% alpha） | `#D97706`（底 10% alpha） | 已暂停、未保存变更提示 |
| `status.danger` | `#F87171`（底 14% alpha） | `#DC2626`（底 10% alpha） | 热键冲突/注册失败、出错、删除操作 |
| `status.info` | `#60A5FA`（底 14% alpha） | `#2563EB`（底 10% alpha） | 正在探测、自动探测来源 |

#### 字体排印 Token（Typography）

- **主无衬线字体栈**：`"Segoe UI Variable Text", "Microsoft YaHei UI", "Segoe UI", sans-serif`
- **等宽字体栈**：`"Cascadia Mono", "Consolas", "Courier New", monospace`（用于尺寸 `1280×860`、快捷键 `Ctrl+Alt+F`、DPI `144 DPI`、耗时 `2.3 秒`、路径）

| 角色 | 大小（逻辑 px） | 字重 | 行高 | 用途 |
| --- | --- | --- | --- | --- |
| `page_title` | `20px` | `600` (SemiBold) | `28px` | 页面主标题 |
| `kpi_value` | `22px` | `700` (Bold) | `28px` | 概览页大号核心数字 |
| `section_title` | `14px` | `600` (SemiBold) | `20px` | 卡片/分区标题 |
| `body` | `13px` | `400` (Regular) | `20px` | 正文、表格单元格、表单标签 |
| `caption` | `12px` | `400` (Regular) | `16px` | 辅助说明、时间戳、路径 |
| `badge_mono` | `12px` | `500` (Medium) | `16px` | 键帽、尺寸徽章、状态胶囊 |

#### 间距、圆角与层级 Token

- **间距（4px 基准网格）**：`xs=4`、`sm=8`、`md=12`、`lg=16`、`xl=20`、`2xl=24`（单位：逻辑 px）。
- **圆角**：`sm=4px`（键帽/徽章）、`md=6px`（按钮/输入框）、`lg=8px`（列表项/导航项）、`xl=10px`（卡片/浮层）、`pill=999px`（状态胶囊）。
- **窗口与布局尺寸**：
  - 主窗口默认大小：`980 × 660`（逻辑 px），最小大小：`820 × 540`；
  - 左侧导航栏固定宽：`208px`；
  - 内容区内边距：`24px`（左右）、`20px`（上下），卡片内边距：`16px`，卡片间距：`16px`。
- **Elevation（层级）**：主控制台内部不滥用 `QGraphicsDropShadowEffect`（高 DPI 易出现边缘裁剪与帧率下降），统一用 **明度阶梯 + 1px 语义边框** 区分层级；仅在桌面级浮层（`ResultToast`、`ProbeOverlay` 进度胶囊）使用 `QPainter` 柔边描边增强与底层窗口的分离度。
- **Motion（动效）**：`fast=120ms`（按钮/列表项状态）、`normal=180ms`（Toast 淡入与轻位移）、`pulse=1600ms`（探测边框呼吸，可选关闭），统一使用 `QEasingCurve.Type.OutCubic`。

---

## 2. 完整信息架构与页面规划

### 2.1 主控制台壳层（App Shell）

将现有的 `QTabWidget` 重构为 **左侧固定导航栏 + 右侧 `QStackedWidget` 内容区** 的现代桌面应用布局：

```text
┌─────────────────────────────────────────────────────────────────────────┐
│  AdaptiveWM · 设置与控制中心                                   ─  □  × │
├──────────────────┬──────────────────────────────────────────────────────┤
│  [图标] AdaptiveWM│  页头：页面主标题 + 副标题            [页级主操作]   │
│  ● 运行中        ├──────────────────────────────────────────────────────┤
│                  │                                                      │
│  ▸ 概览与状态    │                可滚动页面内容区                      │
│    应用配置库    │              (QScrollArea / 主视图)                  │
│    规则与策略    │                                                      │
│    通用与快捷键  │                                                      │
│                  │                                                      │
│  ──────────────  ├──────────────────────────────────────────────────────┤
│  打开数据目录 ↗  │  状态提示文案      [恢复默认设置]  [应用更改(主按钮)] │
└──────────────────┴──────────────────────────────────────────────────────┘
```

- **窗口标题**：保留 `自适应窗口管理器 · 设置`（与既有测试兼容）或保持可读性。
- **关闭行为**：沿用现有约定——点击关闭按钮仅 `hide()` 隐藏到托盘，不退出进程；隐藏时停止 1 秒刷新 `QTimer`，显示时恢复。
- **底部动作条**：左侧为自动消失的状态提示（`STATUS_CLEAR_MS = 6000`），右侧为“恢复默认设置”与主按钮“应用”。当“规则与策略”或“通用与快捷键”存在未保存修改时，可在状态栏区域给出温和的提示（如 `● 有未保存的更改`）。

---

### 2.2 页面 1：概览 / 实时状态页（Dashboard）

对应原“运行状态”页，提供“一眼看清服务是否健康、热键是否冲突、刚才做了什么”的控制台体验。

#### 模块构成
1. **服务状态 Hero 卡片**：
   - 左侧：大号状态圆点 + 主状态文案（`运行中` / `正在探测` / `已暂停`）+ 运行时长（`已运行 1 小时 2 分`）+ 自启状态小徽章（`开机自启已开启/未开启`）；
   - 右侧：主操作按钮“暂停”/“恢复”（调用 `backend.set_paused(not paused)`）。
2. **KPI 指标卡（3 列等宽）**：
   - **已记住配置**：`{profile_count} 个`（点击可跳转至“应用配置库”）；
   - **全局热键**：`{ok}/{total} 正常`（存在未注册热键时标红提示 `存在冲突`）；
   - **最近探测**：最近一次成功记录的耗时与缩减率（无记录时显示 `—`）。
3. **热键状态速查卡片（2×2 网格或紧凑表）**：
   - 展示 `runtime_status().hotkeys` 全部动作：`HOTKEY_LABELS[action]`、键帽样式组合键（如 `[Ctrl] [Alt] [F]`）、注册状态徽章（`✓ 已注册` / `✗ 被占用`）。
4. **最近探测记录（Recent Records）**：
   - 展示 `recent_records()`：时间、友好应用名、状态胶囊（`已适配` / `已取消` / `没有更小尺寸` / `窗口已最小化` / `出错`）、尺寸变化（`1600×1000 → 900×700`）、耗时、步数。
5. **诊断与快捷入口行**：
   - 紧凑展示数据库路径（`db_path`）与日志路径（`log_path`，鼠标可选中），右侧提供“打开日志”（`backend.open_log()`）与“打开数据目录”（`backend.open_data_dir()`）按钮。

#### 四态设计
- **正常态**：绿色状态点，KPI 与记录表完整展示，1 秒定时静默刷新（通过 signature 比对避免表格闪烁）。
- **空态**：无探测记录时，记录区域显示居中插画/图标 + 引导文案（“按 `Ctrl+Alt+F` 适配任意窗口后，探测记录会显示在这里”）。
- **探测中态**：Hero 卡片状态切换为强调色 `● 正在探测`，可选叠加一条细长的强调色 indeterminate 进度条。
- **异常态**：
  - 任一热键 `registered == False` 时，在 Hero 下方显示一条紧凑的红色警告条：“部分快捷键注册失败，可能被其他程序占用，请前往「通用与快捷键」修改”；
  - 后端刷新抛出异常时捕获记录日志，保持上次快照不崩溃，并在状态栏轻提示。

---

### 2.3 页面 2：应用配置库（Profiles）

对应原“已记住的尺寸”页，升级为 **Master-Detail 双栏布局**（左侧筛选与列表，右侧详情与屏幕占比可视化预览）。

#### 模块构成
1. **顶部工具栏**：
   - 搜索输入框（支持按 `process_name`、`class_name`、`title_rule` 实时过滤，带清空按钮）；
   - 来源筛选分段控件（Segmented Control）：`全部` / `手动偏好` / `自动探测`；
   - 排序下拉或表头排序（默认按 `updated_at` 降序，支持按面积、名称排序）+ “刷新”按钮。
2. **左侧配置列表（占宽 ~60%）**：
   - 每行清晰呈现：应用进程名（Tooltip 显示 `class_name`）、站点/标题规则徽标（如 `bilibili-video`，无规则时省略或显示 `通用`）、目标尺寸（等宽字 `1280×860`）、来源胶囊（`手动` 使用强调色浅底，`自动` 使用中性底）、更新时间。
3. **右侧详情与可视化预览面板（占宽 ~40%，固定最小宽 `280px`）**：
   - **核心视觉组件：`ScreenPreviewWidget`（`QPainter` 自绘）**：
     - 按 `profile.key.resolution`（例如 `2560×1440`）等比绘制一台极简显示器轮廓与内部工作区网格；
     - 在显示器内按 `profile.width / res_w` 与 `profile.height / res_h` 绘制高亮窗口缩略框，并根据 `profile.anchor`（`KEEP` / `CENTER` / `LEFT`）示意摆放位置；
     - 下方标注关键指标：窗口尺寸 `1280×860`、占屏面积比（如 `占屏 29.8%`）、环境 `2560×1440 @144 DPI (150%)`。
   - **元信息网格**：进程名、窗口类名、站点规则、锚点策略、来源（自动/手动）、探测评分（`score` 非空时展示）、最后更新时间。
   - **操作按钮组**：
     - “重新探测”（调用 `backend.reprobe_profile(profile)`，若返回 `False` 在状态栏提示 `MSG_NO_WINDOW`）；
     - “删除配置”（危险样式按钮，弹确认框后调用 `backend.delete_profile(profile)` 并刷新）。

#### 四态设计
- **正常态**：默认选中首条配置，右侧同步渲染屏幕占比示意图与操作按钮。
- **空态**：
  - 配置库完全为空：全区居中显示空态引导（沿用 `MSG_EMPTY_ALL` 语义）；
  - 搜索/筛选无匹配：列表区显示无匹配提示（沿用 `MSG_EMPTY_FILTERED` 语义）+ “重置筛选”快捷按钮；右侧详情区显示占位提示。
- **加载/探测中态**：点击“重新探测”成功后状态栏反馈 `MSG_REPROBE_STARTED`；若当前 `runtime_status().probing` 为真，可提示“探测进行中，完成后将自动更新列表”。
- **异常态**：目标窗口未打开时提示 `MSG_NO_WINDOW`；删除或读取异常时捕错并提示“操作失败，详情见日志”，绝不弹窗崩溃。

---

### 2.4 页面 3：规则与探测策略（Rules & Probing）

本页将原“选项”页中的探测偏好与后端内置的站点/布局规则透明化呈现，**完全基于现有只读模块，零后端改动即可落地**。

#### 模块构成
1. **窗口高度风格与探测偏好（可编辑，随底部“应用”生效）**：
   - **高度风格卡片选择**（绑定 `Settings.height_style`，值域 `aspect` / `ratio` / `full`）：
     - 用 3 张可点击单选卡片替代纯下拉框，每张卡片配一个微型 `QPainter` 窗口比例示意图 + `HEIGHT_STYLE_LABELS` 说明；
     - 当选中 `ratio` 时展开/激活“固定宽高比（宽 ÷ 高）”数值调节器（范围 `RATIO_MIN=0.5` 到 `RATIO_MAX=2.5`，步长 `0.05`）。
   - **探测交互反馈**（绑定 `Settings.toast_timeout_s` 与 `Settings.show_progress_overlay`）：
     - 结果提示卡片自动保留倒计时（`2–60 秒`）；
     - 探测时显示目标窗口高亮边框与进度浮层开关。
2. **内置浏览器站点规则表（只读检视）**：
   - 直接导入 `wm.sites.ALL_RULES`（共 9 条规则：`bilibili-video`、`youtube-watch`、`bilibili`、`youtube`、`xiaohongshu`、`x`、`weibo`、`github`、`unknown`）与 `wm.sites.SiteKind`；
   - 按 `SiteKind` 显示分类徽标（视频页 / 图文网格 / 文字信息流 / 代码托管 / 通用兜底）；
   - 每行用一条 **三档宽度范围条** 可视化展示 `compact_width`（最窄正常布局）、`viewport_width`（推荐默认）、`saturation_width`（饱和宽度），均标注 `96 DPI 视口像素` 基准；若为视频页则标注“高度随宽度插值”，其余标注“占满工作区高度”。
3. **内置多窗格与终端策略说明（只读折叠/信息卡片）**：
   - 简明说明：终端（Windows Terminal / Claude Code / Codex）按 120 列估算；桌面多栏应用自动识别布局断点并保底窗格宽 560px（96 DPI），永不缩掉已有窗格；手动保存（`Ctrl+Alt+S`）始终优先于自动探测。

#### 四态设计
- **正常态**：策略卡片选中态清晰，内置站点规则表可按类型筛选或搜索。
- **空态**：站点规则搜索无匹配时显示轻量“无匹配规则”提示。
- **探测中态**：顶部轻量提示条“当前正在执行探测，修改后的策略将在下一次探测时生效”。
- **异常态**：自定义宽高比或倒计时超出范围时通过 `QDoubleSpinBox` / `QSpinBox` 自动钳位，并在 `Settings.validate()` 兜底。

---

### 2.5 页面 4：通用与热键设置（Settings）

整合原“快捷键”页与“选项”页中的系统级设置。

#### 模块构成
1. **全局快捷键设置卡片**：
   - 顶部简洁说明：“点击输入框后直接按下组合键，必须包含 Ctrl、Alt 或 Win 之一。”
   - 4 行动作卡片（遍历 `HOTKEY_LABELS`：`fit`、`reprobe`、`save`、`undo`）：
     - 左侧：动作中文名 + 简短用途说明；
     - 右侧：键帽风格录制器（基于 `QKeySequenceEdit`，限制 `setMaximumSequenceLength(1)`）+ “恢复默认”按钮；
     - 行下方：内联错误提示条（默认隐藏，校验不通过时以 `status.danger` 显示具体原因，如冲突对象名或缺少修饰键）。
2. **系统与启动卡片**：
   - **开机自动启动**：Toggle 风格复选框/开关，切换后**立即**调用 `backend.set_autostart(checked)`；若返回 `False`，静默回滚勾选状态并在状态栏提示权限或安全软件拦截。
   - **托盘与常驻说明**：展示“关闭此窗口会隐藏到系统托盘；双击托盘图标或再次启动程序可唤出面板”。
3. **数据与日志文件卡片**：
   - 只读展示 `db_path` 与 `log_path`，提供“打开日志”、“打开数据目录”快捷按钮。

#### 四态设计
- **正常态**：所有快捷键合法，开机自启与后端状态一致。
- **空态**：若用户清空某个快捷键，录制器显示占位提示并在下方显示“请设置一个快捷键”。
- **生效中态**：点击“应用”后执行 `validate_hotkeys()` → `backend.apply_settings(settings)` → 刷新状态。
- **异常态**：
  - 校验不通过时阻止提交、自动切换到本页并在状态栏提示 `MSG_FIX_HOTKEYS`；
  - `apply_settings` 返回非空失败列表时，在状态栏列出具体注册失败的动作名（可能被其他程序占用）。

---

### 2.6 轻量浮层套件

#### A. 探测进度浮层（`src/wm/ui/overlay.py` · `ProbeOverlay`）

- **不可违背的工程铁律**（已有单测强制断言）：
  - 必须保留 `overlay_window_flags()`：`FramelessWindowHint | WindowStaysOnTopHint | Tool | WindowTransparentForInput | WindowDoesNotAcceptFocus | NoDropShadowWindowHint`；
  - 必须设置 `WA_TranslucentBackground`、`WA_ShowWithoutActivating`、`WA_TransparentForMouseEvents`、`NoFocus`；
  - 严禁抢占焦点或拦截鼠标点击，严禁出现在任务栏。
- **视觉升级方向**：
  - **外框**：在 `BORDER_WIDTH` 范围内绘制双层精致边框（外圈低透明度强调色柔光晕 + 内圈锐利 2px 强调色，圆角 `4px`）；可选用低频 `QTimer`（或 `QPropertyAnimation`）做柔和透明度呼吸（`0.65 ↔ 1.0`），隐藏时必须停止定时器。
  - **进度胶囊卡片**：当 `caption` 非空时，用 `QPainter` 绘制高对比度圆角胶囊（`radius=10`），内含：左侧强调色实心小圆点 + 清晰进度文字（等宽数字显示当前步数与宽高）+ 右侧轻量 `Esc` 键帽提示。
  - **四态**：准备测量（`step=0`）/ 测量中（`step>0`）/ 微调纯边框模式（`caption=None`，窗口几何严格等于 `border` 矩形，注意满足 `test_overlay_flags_geometry_and_paint` 断言）/ 隐藏态。

#### B. 结果提示卡片（`src/wm/ui/toast.py` · `ResultToast`）

- **不可违背的工程铁律**（已有单测强制断言）：
  - 必须保留 `toast_window_flags()`：`FramelessWindowHint | WindowStaysOnTopHint | Tool | WindowDoesNotAcceptFocus | NoDropShadowWindowHint`（**不能**设置 `WindowTransparentForInput`，因为按钮要能点击）；
  - 所有按钮必须保持 `Qt.FocusPolicy.NoFocus`，且必须保留 `button(text)` 查找方法及全部 5 个信号（`keep_requested(bool)`、`undo_requested`、`fine_tune_requested`、`save_requested`、`back_requested`）和只读属性（`mode`、`title_text`、`detail_text`、`remaining_ms`、`countdown_running`）。
- **视觉升级方向**：
  - **布局层次**：卡片宽度可微调至 `380–400px`（逻辑 px），左侧增加一条 `3px` 宽的垂直状态强调条（结果模式为强调色/绿色，微调模式为琥珀色）；
  - **文案排版**：主标题清晰突出目标尺寸与缩减比例（兼容 `texts.format_toast_text`），副标题显示倒计时或微调快捷键说明；
  - **按钮主次**：结果模式下“保留”为主强调按钮，“撤销”和“微调”为次级按钮；微调模式下“保存”为主强调按钮，“返回”为次级按钮；
  - **底部倒计时条**：平滑圆角进度条，随 `_remaining_ms / _timeout_ms` 线性缩短；
  - **入场动效（可选）**：显示时做 `150ms` 的透明度淡入（`windowOpacity` `0.0 → 1.0`），关闭时复位，不阻塞信号与测试断言。

---

### 2.7 高 DPI 与响应式规范

开发者主机为 **2560×1440** 单屏，日常会在 **100% / 125% / 150% / 200%** 缩放下切换：

1. **坐标系隔离**：
   - `wm.winapi` / `wm.types.Rect` / `Profile.width, height` 全部是 **物理像素**；
   - Qt 控件尺寸、布局边距、QSS `px` 全部是 **逻辑像素**（Qt 会自动按 `devicePixelRatio` 缩放）；
   - 浮层与 Toast 定位物理矩形时，**必须**调用 `wm.ui.geometry.physical_to_logical_rect(rect, qt_screens())`，严禁手动除以固定系数。
2. **弹性布局**：
   - 禁止给内容区或列表设置不可收缩的超大 `setFixedHeight`；
   - 在 `1280×720` 等效逻辑空间（即 2K @200% 缩放）下，主窗口 `820×540` 最小尺寸必须完全装下且无文字截断、无横向滚动条溢出；
   - 长路径（`db_path`、`log_path`）必须开启自动省略（elide）或合理换行，避免撑爆主窗口宽度。

---

## 3. 严格的后端接口契约与文件边界

### 3.1 文件修改边界

#### ✅ 允许前端 Agent 修改或新增的文件
- `src/wm/ui/theme.py`（可扩展 Token 与主题工具，**须保留** `DEFAULT_ACCENT`、`abgr_dword_to_hex`、`argb_dword_to_hex`、`read_accent_color`、`is_dark_mode`、`is_dark_lightness`、`CardColors`、`card_colors` 的现有签名与行为）
- `src/wm/ui/settings_window.py`（主控制台核心重构目标）
- `src/wm/ui/overlay.py`（探测浮层视觉升级）
- `src/wm/ui/toast.py`（结果 Toast 视觉升级）
- `src/wm/ui/panel_format.py`（可新增格式化辅助函数，**不可破坏**现有函数签名与输出格式）
- `src/wm/ui/texts.py`（可新增文案辅助，**不可破坏**现有常量与格式化函数测试断言）
- `src/wm/ui/` 下新增纯前端子模块（推荐拆分，例如 `tokens.py`、`widgets.py`、`pages/dashboard.py`、`pages/profiles.py`、`pages/rules.py`、`pages/settings.py`，保持单文件短小易读）
- `tests/test_settings_window.py`、`tests/test_panel_format.py`、`tests/test_ui_probe.py`（仅允许同步更新与新布局/控件结构直接相关的测试代码，**不得删减任何业务/边界测试覆盖**）

#### ⚠️ 谨慎只读的前端编排文件（除非必要，不要修改）
- `src/wm/ui/geometry.py`
- `src/wm/ui/probe_runner.py`
- `src/wm/ui/probe_flow.py`
- `src/wm/ui/probe_ui.py`

#### 🚫 绝对禁止前端 Agent 修改的文件
- `src/wm/types.py`、`src/wm/app.py`、`src/wm/app_panel.py`、`src/wm/settings.py`、`src/wm/status.py`
- `src/wm/store.py`、`src/wm/winapi.py`、`src/wm/hotkey.py`、`src/wm/tray.py`、`src/wm/instance.py`、`src/wm/autostart.py`
- `src/wm/capture.py`、`src/wm/uia.py`、`src/wm/scorer.py`、`src/wm/prober.py`、`src/wm/tier_probe.py`、`src/wm/layout.py`、`src/wm/sites.py`、`src/wm/browser.py`

---

### 3.2 后端接口精确契约（逐项核对自源码）

#### 1. `wm.status.PanelBackend`（面板唯一后端协议）

`SettingsWindow.__init__(self, backend: PanelBackend)` 只允许通过以下 11 个方法与应用交互：

```python
class PanelBackend(Protocol):
    def runtime_status(self) -> RuntimeStatus: ...
    def recent_records(self) -> list[ProbeRecord]: ...
    def set_paused(self, paused: bool) -> None: ...
    def list_profiles(self) -> list[Profile]: ...
    def delete_profile(self, profile: Profile) -> None: ...
    def reprobe_profile(self, profile: Profile) -> bool: ...
    def get_settings(self) -> Settings: ...
    def apply_settings(self, settings: Settings) -> list[str]: ...  # 返回注册失败的动作名列表
    def set_autostart(self, enabled: bool) -> bool: ...
    def open_log(self) -> None: ...
    def open_data_dir(self) -> None: ...
```

#### 2. `wm.status` 状态数据结构

```python
@dataclass(frozen=True)
class HotkeyStatus:
    action: str          # "fit" | "reprobe" | "save" | "undo"
    combo: str           # 如 "Ctrl+Alt+F"
    registered: bool     # True=已注册，False=被占用/注册失败

@dataclass(frozen=True)
class RuntimeStatus:
    paused: bool
    probing: bool
    hotkeys: list[HotkeyStatus]
    profile_count: int
    uptime_s: float
    db_path: str
    log_path: str
    autostart_enabled: bool

@dataclass(frozen=True)
class ProbeRecord:
    timestamp: float                         # Unix 秒级时间戳
    app_name: str                            # 友好应用名，如 "微信"
    status: str                              # "ok" | "cancelled" | "no_feasible" | "minimized" | "failed"
    original_size: tuple[int, int] | None    # (宽, 高) 物理像素
    best_size: tuple[int, int] | None        # (宽, 高) 物理像素
    elapsed_s: float                         # 耗时（秒）
    steps: int                               # 候选步数
```

#### 3. `wm.settings` 设置数据结构与常量

```python
HEIGHT_STYLES: Final[tuple[str, ...]] = ("aspect", "full", "ratio")
HEIGHT_STYLE_LABELS: Final[dict[str, str]] = {
    "aspect": "协调比例（默认，宽越大越接近 16:10）",
    "ratio": "固定宽高比（用下面的数值）",
    "full": "占满屏幕高度",
}
RATIO_MIN: Final[float] = 0.5
RATIO_MAX: Final[float] = 2.5

DEFAULT_HOTKEYS: Final[dict[str, str]] = {
    "fit": "Ctrl+Alt+F",
    "reprobe": "Ctrl+Alt+Shift+F",
    "save": "Ctrl+Alt+S",
    "undo": "Ctrl+Alt+Z",
}
HOTKEY_LABELS: Final[dict[str, str]] = {
    "fit": "一键适配当前窗口",
    "reprobe": "重新探测当前窗口",
    "save": "记住当前窗口尺寸",
    "undo": "撤销上一步",
}

@dataclass
class Settings:
    hotkeys: dict[str, str] = ...
    height_style: str = "aspect"
    custom_ratio: float = 1.6
    toast_timeout_s: int = 8
    show_progress_overlay: bool = True

    def validate(self) -> Settings: ...
    def to_dict(self) -> dict[str, Any]: ...
    @classmethod
    def from_dict(cls, data: Any) -> Settings: ...
```

#### 4. `wm.types` 共享类型（配置库核心模型）

```python
class ProfileSource(Enum):
    AUTO = "auto"
    MANUAL = "manual"

class Anchor(Enum):
    KEEP = "keep"
    CENTER = "center"
    LEFT = "left"

@dataclass(frozen=True)
class ProfileKey:
    process_name: str              # 如 "msedge.exe"
    class_name: str                # Win32 窗口类名
    title_rule: str | None         # 浏览器站点 id（如 "bilibili-video"）或 None
    resolution: tuple[int, int]    # (width, height) 物理像素
    dpi: int                       # 96=100%, 120=125%, 144=150%, 192=200%

@dataclass
class Profile:
    key: ProfileKey
    width: int                     # 目标可见宽（物理像素）
    height: int                    # 目标可见高（物理像素）
    anchor: Anchor
    source: ProfileSource
    score: float | None            # 自动探测分数；手动通常为 None
    updated_at: float              # Unix 秒级时间戳
```

#### 5. `wm.sites` 站点预设（纯逻辑，可直接只读导入）

```python
class SiteKind(Enum):
    TEXT_FEED = "text_feed"
    MEDIA_GRID = "media_grid"
    VIDEO = "video"
    CODE = "code"
    UNKNOWN = "unknown"

@dataclass(frozen=True)
class SiteRule:
    site_id: str
    kind: SiteKind
    compact_width: int
    viewport_width: int
    saturation_width: int
    height_points: tuple[tuple[int, int], ...] = ()

ALL_RULES: tuple[SiteRule, ...]  # 内置 9 条站点规则
def scale(px: int, dpi: int) -> int: ...
```

#### 6. `wm.app` 对 `SettingsWindow` 的调用契约

`src/wm/app.py` 仅调用了以下入口，重构后的 `SettingsWindow` **必须 100% 保持兼容**：

- `settings_window = SettingsWindow(panel_backend)`
- `settings_window.show_and_raise()`（由托盘双击/菜单与单实例激活信号触发）
- 推荐同时保留公共方法：`refresh_status()`、`refresh_profiles()`、`show_message(text)`、`collect_settings()`、`validate_hotkeys()`，以及新增 `select_page(page: str)`（支持 `"dashboard" | "profiles" | "rules" | "settings"`）以便独立预览脚本与未来托盘菜单直达指定页。

---

### 3.3 可选后端扩展建议（不阻塞前端）

> **重要**：以上 4 个页面与 2 个浮层均已用现有接口完整闭环，**请先基于现有 `PanelBackend` 100% 落地**，不要因等待后端扩展而阻塞前端交付。

若后续需要进一步增强体验，可在 PR 描述中向后端提交以下轻量“接口变更请求”：

1. **配置导入/导出透传**：`ProfileStore` 已有 `export_json(path)` 和 `import_json(path)`，只需在 `PanelBackend` / `AppPanelBackend` 暴露对应方法，前端即可在配置库工具栏激活“导入 / 导出 JSON”。
2. **配置就地编辑 / 手动锁定**：在 `PanelBackend` 增加 `save_profile(profile: Profile) -> None`，允许用户在详情面板直接修改宽高/锚点或将 `AUTO` 转为 `MANUAL`。
3. **Dashboard 快捷操作**：在 `PanelBackend` 增加 `trigger_undo() -> bool` 或 `fit_recent() -> bool`。
4. **单实例通道状态与版本号**：在 `RuntimeStatus` 增加可选只读字段（如 `instance_server_ok: bool`），用于在 Dashboard 展示单实例守护状态。

---

## 4. 给 Minimax M4 的执行步骤、验收标准与防坑清单

### 4.1 分阶段实施里程碑

#### M1：Design System + App Shell（先搭骨架与视觉基线）
1. 建立 `src/wm/ui/tokens.py`（或扩展 `theme.py`），实现 Dark / Light 双主题 Token、强调色衍生色计算与统一 QSS 生成器。
2. 重构 `SettingsWindow` 壳层为左侧导航栏 + `QStackedWidget` + 顶部页头 + 底部状态与动作栏，新增 `select_page(page_key)` 方法。
3. 运行 `uv run python scripts/preview_ui.py --page dashboard` 与 `uv run pytest tests/test_settings_window.py` 验证壳层与基本交互。

#### M2：四大页面精雕（核心信息架构与可视化）
1. **Dashboard**：实现 Hero 状态卡片、KPI 卡片行、热键键帽网格、最近探测记录（带状态胶囊与尺寸变化徽章）、异常警告横幅。
2. **Profiles**：实现搜索 + 来源筛选 + 列表 + 右侧详情与 `ScreenPreviewWidget`（`QPainter` 等比绘制显示器与窗口占比），接通重新探测与删除确认。
3. **Rules & Probing**：实现高度风格可视化卡片选择、探测反馈选项、以及 `wm.sites.ALL_RULES` 只读档位条展示。
4. **Settings**：实现键帽风格快捷键录制器 + 实时冲突校验、开机自启即时回滚逻辑、日志与数据目录快捷打开。
5. 用 `scripts/preview_ui.py` 逐一检查 `--page dashboard|profiles|rules|settings` 在 `--state populated|empty|error` 与亮/暗主题下的真实观感。

#### M3：浮层升级 + 细节打磨 + 全量验收
1. 升级 `ProbeOverlay`（双层精致边框 + 胶囊进度卡片）与 `ResultToast`（左侧强调条 + 主次按钮层级 + 平滑倒计时条），严格通过 `tests/test_ui_probe.py`。
2. 检查高 DPI 布局（100% / 125% / 150% / 200%）、键盘焦点顺序、长文本省略与空态文案。
3. 补齐并运行全部自动化测试与代码风格检查。

### 4.2 PySide6 专项防坑清单

1. **QSS 颜色格式坑**：Qt 样式表对 `#AARRGGBB` 解析不一致，带透明度的颜色**必须**写成 `rgba(r, g, b, a)`（参考 `toast.py` 中的 `_css()`）。
2. **自定义 `QWidget` 背景不生效坑**：继承 `QWidget` 的自定义容器若依赖 QSS 设置 `background` / `border-radius`，必须设置 `self.setAttribute(Qt.WidgetAttribute.WA_StyledBackground, True)`，否则背景透明。
3. **`QComboBox` / `QSpinBox` 暗色模式坑**：Windows 上 Qt 原生弹出菜单和下拉列表常退回浅色，需在 QSS 中显式样式化 `QComboBox QAbstractItemView` 与滚动条 `QScrollBar`。
4. **不要贸然自绘无边框主窗口**：`SettingsWindow` 保持标准系统窗口边框，可保留 Win11 原生 Snap Layout、Aero 阴影与跨屏 DPI 拖动；暗色标题栏可在 Windows 上通过 `dwmapi.DwmSetWindowAttribute(hwnd, 20, ...)` 安全尝试启用（非 Windows 或失败时静默忽略）。
5. **`QPainter` 细节坑**：所有自绘（`ScreenPreviewWidget`、`ProbeOverlay`、`ResultToast`）必须开启 `Antialiasing`，1px 描边坐标做 `0.5` 偏移防发虚，并在函数末尾显式调用 `painter.end()`。
6. **顶层导入禁忌**：`src/wm/ui/` 下任何模块**绝对不能**在顶层导入 `wm.winapi`、`wm.capture`、`wm.uia`、`wm.scorer`（Linux CI / offscreen 测试会立即失败）。
7. **定时器防闪烁坑**：1 秒 `refresh_status()` 必须先比较数据快照 signature，无变化时不重建列表/表格，防止选中行和滚动条位置每秒跳回顶部。
8. **不阻塞 UI 线程**：所有控件事件处理必须瞬时返回；后端耗时操作（如重新探测）已由后端放进工作线程，UI 层只需更新状态反馈。
9. **中文注释 + 英文标识符**：严格遵守 `AGENTS.md` 规范，关键绘制与布局取舍用中文写清“为什么这样做”，代码行宽 `<= 100`。

### 4.3 验收标准与可运行命令

提交前必须全部满足：

```powershell
# 1. 代码格式与静态检查（必须 0 错误）
uv run ruff format --check .
uv run ruff check .

# 2. 全量单元测试（必须 100% 通过）
uv run pytest

# 3. 独立预览环境肉眼检视（零副作用，不启动托盘/热键）
uv run python scripts/preview_ui.py --page dashboard --state populated
uv run python scripts/preview_ui.py --page dashboard --state error
uv run python scripts/preview_ui.py --page profiles --state populated
uv run python scripts/preview_ui.py --page profiles --state empty
uv run python scripts/preview_ui.py --page settings --state error
uv run python scripts/preview_ui.py --page toast --state populated
uv run python scripts/preview_ui.py --page overlay --state populated
```

**视觉验收核对表**：
- [ ] Dark / Light 双主题下所有文字对比度清晰，无浅色文字配浅色底或原生亮色表格刺眼残留；
- [ ] 2560×1440 下 125% / 150% / 200% 缩放无截断、无重叠、无模糊；
- [ ] `ScreenPreviewWidget` 比例与锚点示意准确直观；
- [ ] `ProbeOverlay` 保持鼠标穿透与不抢焦点，`ResultToast` 按钮可点且不抢焦点；
- [ ] 仅改动了允许的前端与前端测试文件，未触碰任何后端核心模块。
