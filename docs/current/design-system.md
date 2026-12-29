# 界面设计系统（Fluent 2）

> **旧版 Python 界面（已冻结）。** 本文描述 `src/wm/` 的 Qt 界面，旧版测试仍读取本文件，所以留在原处。新版 `app/` 的设计以 [ADR 0010](../decisions/0010-design-language.md)、[ADR 0011](../decisions/0011-design-language-amend.md) 和 `app/ui/tokens.ts` 为准。

> 读者：要给这个项目**加界面、加控件、改样式**的人和 AI。
> 先读完第 1–2 节（为什么），再用第 12 节的清单动手。所有数值都来自 `src/wm/ui/tokens.py`；
> 本文的令牌表由该文件逐项核对，`tests/test_ui_design.py` 会检查文档没有漏掉任何令牌。
>
> **v0.4（Tauri 2 网页前端）** 的设计规范草案在文末“v0.4 Web 设计规范（草案）”一节；第 1–15 节仍描述 v0.3 Python 版。

## 1. 设计哲学与选型

本项目是只在 Windows 10/11 上运行的常驻托盘工具，界面由四类东西组成：**设置窗口**、**浮出卡片**（探测结果提示）、**屏幕浮层**（探测时围住目标窗口的边框）和**托盘菜单**。它们天天和系统“设置”、PowerToys、资源管理器并排出现。

> **M3a 自动适配通知**按 [ADR 0017](../decisions/0017-native-windows-toast-notifications.md) 交给 Windows 绘制。下文 V3.5、V4、V5.2、V6.1 和 V6.2 中的窗口层级、材质、DOM 状态、动画与倒计时规则均不适用于这一渠道。系统通知不可用时，不另建自绘提示窗。

所以风格选 **Windows 11 Fluent 2**：Mica 材质、分层卡片、系统强调色、跟随系统亮 / 暗。理由：

- **一致性最高、零学习成本**：用户已经会用 Win11 设置页，我们的设置页长得像、行为像，就不用学。
- **系统自带字体和圆角**：Segoe UI Variable、4 / 8 px 圆角，不需要打包字体或图片。
- **和邻居不打架**：并排时不会显得“外来”。

对比过的方案：

| 方案 | 特点 | 为什么不选作主风格 |
| --- | --- | --- |
| Raycast / Linear | 暗色优先、命令面板范式、克制的 hairline 描边、跨平台（Electron）气质 | 适合键盘驱动的启动器；和 Windows 原生窗口并排会显得“外来” |
| PowerToys | 本身就是 Fluent / WinUI | 不是风格而是**参照物**：我们的界面应当放在它旁边看不出差别 |
| macOS 风格 | 平台不对 | 用户在 Windows 上，不会期待它 |

从邻居借来的两点：

- 从 Linear 借“**克制与 hairline 描边**、动效 ≤ 250 ms”（`MOTION` 里最长的 `slow` 只给整页级切换用）。
- 从 Raycast 借“**键帽样式的快捷键**、键盘优先的提示”（`KeyCaps`，所有控件都可 Tab 聚焦）。

可参考的在线来源：

- Windows 应用设计：<https://learn.microsoft.com/windows/apps/design>（Typography 字阶表：Caption 12/16、Body 14/20、BodyStrong、Subtitle 20/28、Title 28/36；材质、分层、圆角 4/8、动效）。
- WinUI 3 Gallery 与 `Common_themeresources.xaml` 的颜色命名（本项目 `tokens.py` 的颜色字段沿用了这些命名，方便对照）。

## 2. 设计原则（5 条）

1. **跟随系统，不发明品牌色。** 亮 / 暗、强调色都读系统；品牌色只出现在应用图标上。
2. **分层而不是堆框。** 背景 `window`（Mica）→ `layer` → `card` → `flyout`，靠层级和 hairline 描边区分，不画粗边框和重阴影。
3. **令牌是唯一的事实来源。** 颜色 / 字号 / 间距 / 圆角 / 时长只来自 `tokens.py`，界面代码里没有字面量。
4. **键盘一等公民。** 每个可交互控件都能 Tab 聚焦，焦点环 2 px 强调色；鼠标点击不留焦点框（`TabFocus`）。
5. **动效克制且可关。** 只用 4 档时长、3 条缓动；系统关闭“动画效果”时全部直接到终点。

## 3. 分层结构（代码怎么组织）

```
tokens.py          原始值：Palette / TYPE / SPACE / RADIUS / SIZE / MOTION / EASING / ELEVATION（纯数据，无 Qt）
theme.py           Theme = 中性色 Palette + 强调色 AccentSet；读系统亮 / 暗和强调色；颜色小工具
theme_manager.py   全局唯一的“当前主题”；install 全局样式表；changed 信号
qss.py             build_stylesheet(theme)：整个应用的样式表（唯一写样式字符串的地方）
icons.py           内置 SVG 图标；effects.py：Mica；motion.py：动效；app_icon.py：品牌图标
widgets/           组件库：只消费 Theme，不直接读注册表
gallery_screens.py + scripts/ui_gallery.py   离线截图，肉眼检查一致性
```

数据流：系统设置 → `theme.is_dark_mode` / `theme.read_accent_color` → `Theme.build` → `ThemeManager.changed` → 组件 `on_theme_changed` 重绘；同时 `qss.build_stylesheet` 重新生成并安装全局样式表。

## 4. 令牌总表

> 颜色写成 Qt 习惯的 `#AARRGGBB`（透明度在前）。**写进样式表前必须用 `theme.css()` 转成 `rgba()`**：CSS 里 8 位十六进制是 `#RRGGBBAA`，和 Qt 正好相反，直接写会得到完全错误的颜色。半透明色要压在背景上看实际效果时，用 `theme.flatten(fg, bg)`。

### 4.1 颜色角色（`tokens.Palette`，亮 / 暗对照）

背景层级：`window` < `layer` < `card` < `flyout`。语义色里 `success` / `caution` / `critical` 是文字和图标色，`*_bg` 是徽章和信息条的底色。

| 令牌 | 用途 | 亮色 | 暗色 |
| --- | --- | --- | --- |
| `window` | 窗口底色；不支持 Mica 时的纯色后备（SolidBackgroundFillColorBase） | `#FFF3F3F3` | `#FF202020` |
| `layer` | Mica 之上的内容层（LayerFillColorDefault） | `#80FFFFFF` | `#4C3A3A3A` |
| `card` | 卡片底色（CardBackgroundFillColorDefault） | `#B3FFFFFF` | `#0DFFFFFF` |
| `card_hover` | 可点击卡片的悬停色 | `#80F9F9F9` | `#08FFFFFF` |
| `card_stroke` | 卡片描边（hairline） | `#0F000000` | `#19000000` |
| `flyout` | 提示卡片 / 菜单 / 对话框底色（近似 Acrylic 的不透明色） | `#FCF9F9F9` | `#FC2C2C2C` |
| `flyout_stroke` | 浮出层描边 | `#26000000` | `#33000000` |
| `shadow` | 阴影基色（只有 alpha 有意义） | `#33000000` | `#66000000` |
| `control` | 标准按钮 / 输入框底色 | `#B3FFFFFF` | `#0FFFFFFF` |
| `control_hover` | 控件悬停 | `#80F9F9F9` | `#15FFFFFF` |
| `control_pressed` | 控件按下 | `#4DF9F9F9` | `#08FFFFFF` |
| `control_disabled` | 控件禁用 | `#4DF9F9F9` | `#0BFFFFFF` |
| `control_stroke` | 控件描边 | `#0F000000` | `#12FFFFFF` |
| `control_stroke_strong` | 复选框 / 开关关闭态描边、输入框下边线 | `#9C000000` | `#8BFFFFFF` |
| `control_alt` | 开关轨道 / 分段选择器底 / 复选框底 | `#80F9F9F9` | `#4D000000` |
| `control_active` | 输入框获得焦点后的底色 | `#FFFFFFFF` | `#B31E1E1E` |
| `subtle_hover` | 无底按钮 / 导航项悬停 | `#09000000` | `#0FFFFFFF` |
| `subtle_pressed` | 无底按钮 / 导航项按下 | `#06000000` | `#0AFFFFFF` |
| `divider` | 分割线、进度条轨道 | `#0F000000` | `#15FFFFFF` |
| `text` | 主要文字 | `#E4000000` | `#FFFFFFFF` |
| `text_secondary` | 次要文字（说明、列标题） | `#9E000000` | `#C5FFFFFF` |
| `text_tertiary` | 三级文字（占位、提示；对比度只保证 ≥ 3） | `#72000000` | `#87FFFFFF` |
| `text_disabled` | 禁用文字 | `#5C000000` | `#5DFFFFFF` |
| `success` | 成功色（文字 / 图标） | `#0F7B0F` | `#6CCB5F` |
| `success_bg` | 成功徽章 / 信息条底 | `#FFDFF6DD` | `#FF393D1B` |
| `caution` | 警告色（文字 / 图标） | `#9D5D00` | `#FCE100` |
| `caution_bg` | 警告徽章 / 信息条底 | `#FFFFF4CE` | `#FF433519` |
| `critical` | 错误 / 危险色（文字 / 图标） | `#C42B1C` | `#FF99A4` |
| `critical_bg` | 错误徽章 / 信息条底 | `#FFFDE7E9` | `#FF442726` |
| `info_bg` | 中性信息条底 | `#80F6F6F6` | `#08FFFFFF` |

强调色不在 `Palette` 里，而是由系统强调色派生，见第 5 节。

### 4.2 字体与字阶（`tokens.TYPE`）

正文字体栈（`FONT_FAMILIES`）：Segoe UI Variable Text, Segoe UI, Microsoft YaHei UI, Noto Sans CJK SC, WenQuanYi Zen Hei, sans-serif。

等宽字体栈（`MONO_FAMILIES`）：Cascadia Mono, Consolas, monospace。

字阶沿用 Windows 官方 Type ramp。字号和行高单位都是逻辑像素（px），字重用 CSS 数值。

| 令牌 | 字号 / 行高 (px) | 字重 | 用途 |
| --- | --- | --- | --- |
| `caption` | 12 / 16 | 400 | 说明文字、徽章、键帽、表头 |
| `body` | 14 / 20 | 400 | 正文（全局默认） |
| `body_strong` | 14 / 20 | 600 | 小节标题、强调正文（`role="section"`） |
| `body_large` | 18 / 24 | 400 | 较大的正文（预留） |
| `subtitle` | 20 / 28 | 600 | 区块标题（`role="subtitle"`） |
| `title` | 28 / 36 | 600 | 页面标题（`role="title"`） |
| `display` | 40 / 52 | 600 | 大号展示（预留，如欢迎页数字） |

文字角色（`role` 属性）和字阶的对应见第 10 节。

### 4.3 间距（`tokens.SPACE`）

4 px 栅格（`xxs` 是 2 px 的例外）。

| 令牌 | 值 (px) | 典型用法 |
| --- | --- | --- |
| `xxs` | 2 | 紧贴元素之间（导航项间隔） |
| `xs` | 4 | 图标与文字、键帽之间 |
| `sm` | 8 | 卡片之间、控件之间 |
| `md` | 12 | 卡片内边距（纵向）、小节上方 |
| `lg` | 16 | 卡片内边距（横向）、标准分组 |
| `xl` | 24 | 页面上下边距、空状态 |
| `xxl` | 32 | 大块留白 |

### 4.4 圆角（`tokens.RADIUS`）

| 令牌 | 值 (px) | 用于 |
| --- | --- | --- |
| `control` | 4 | 按钮、输入框、复选框 |
| `card` | 8 | 设置卡片、信息条 |
| `flyout` | 8 | 浮出层、提示卡片、菜单、对话框 |
| `window` | 8 | Win11 顶层窗口（系统绘制，自绘窗口参考） |

胶囊形（徽章、开关）用 `RADIUS_PILL`（999，即“足够大”，实际圆角 = 高度的一半）。

**形状阶梯（`tokens.SHAPE`，v0.3 新增，M3 Expressive）**：新界面用这一套，圆角随控件尺寸变大。

| 令牌 | 值 (px) | 用于 |
| --- | --- | --- |
| `xs` | 4 | 键帽、徽章 |
| `sm` | 8 | 输入框、小按钮 |
| `md` | 12 | 卡片 |
| `lg` | 16 | Flyout、对话框 |
| `xl` | 28 | 大面板、边缘菜单 |
| `full` | 999 | 胶囊（隐藏条、Toast、按钮） |

变形规则（圆角半径由 `motion.Spring` 驱动，不要直接跳变）：按下 → `sm`；悬停 → 当前值 + `SHAPE_HOVER_BUMP`（4）；选中 ↔ 胶囊互换。

### 4.5 尺寸（`tokens.SIZE`）

| 令牌 | 值 (px) | 用于 |
| --- | --- | --- |
| `control_h` | 32 | 按钮 / 输入框 / 下拉框高度 |
| `control_h_compact` | 28 | 紧凑控件高度（开关行） |
| `icon` | 16 | 控件里的图标 |
| `icon_card` | 20 | 设置卡片左侧图标 |
| `nav_item_h` | 40 | 导航项高度 |
| `nav_width` | 220 | 导航栏展开宽度 |
| `nav_width_compact` | 56 | 导航栏收起宽度（仅图标，见第 9 节 NavRail） |
| `setting_card_h` | 64 | 设置卡片最小高度 |
| `page_margin_x` | 36 | 页面左右边距 |
| `page_max_width` | 960 | 页面内容列最大宽度 |
| `toggle_w` | 40 | 开关轨道宽 |
| `toggle_h` | 20 | 开关轨道高 |
| `stroke` | 1 | 标准描边宽度 |
| `focus_stroke` | 2 | 键盘焦点环宽度 |
| `stack_preview_w` | 240 | 叠放预览图宽度 |
| `stack_preview_h` | 135 | 叠放预览图高度 |

### 4.6 阴影（`tokens.ELEVATION`）

阴影基色是 `Palette.shadow`，由 `widgets.paint_shadow` 用多层半透明圆角矩形叠出来（不用 `QGraphicsDropShadowEffect`，它在部分显卡 / 远程桌面下花屏，也没法在 Linux 截图验证）。

| 令牌 | (模糊半径, 竖直偏移, 不透明度系数) | 用于 |
| --- | --- | --- |
| `flyout` | (24, 8, 1.0) | 提示卡片、菜单、对话框 |
| `card` | (4, 1, 0.5) | 备用：需要轻微浮起的卡片 |

### 4.7 动效（`tokens.MOTION` / `tokens.EASING`）

只用令牌表里的时长、缓动和弹簧，不要在控件里写毫秒数。通过 `motion.duration(name)` 取时长、`motion.easing(kind)` 取曲线、`motion.make_animation(...)` 建动画——它们会自动尊重系统“动画效果”开关。

| 令牌 | 时长 (ms) | 用于 |
| --- | --- | --- |
| `faster` | 83 | 悬停 / 按下的颜色变化；浮出层淡出（×2） |
| `fast` | 167 | 开关滑块、分段选择器底块、导航指示条 |
| `normal` | 250 | 卡片淡入 / 上浮 |
| `slow` | 400 | 浮层出现、页面切换 |
| `stagger` | 24 | 多元素错峰：相邻两个元素的启动间隔（`motion.stagger_delay`） |
| `stagger_cap` | 120 | 错峰总延迟上限，元素再多最后一个也不晚于它 |
| `ghost` | 200 | 窗口轨迹幻影：从旧矩形走到新矩形 |
| `ghost_hold` | 120 | 幻影到位后停留再淡出 |
| `stack_preview_delay` | 250 | 叠放预览的悬停确认 |

| 令牌 | 三次贝塞尔 (x1, y1, x2, y2) | 用于 |
| --- | --- | --- |
| `decelerate` | (0.0, 0.0, 0.0, 1.0) | 元素进入屏幕（默认） |
| `accelerate` | (0.9, 0.1, 1.0, 0.2) | 元素离开屏幕 |
| `standard` | (0.8, 0.0, 0.2, 1.0) | 位置 / 大小变化（一次性、不会被打断的） |
| `emphasized_decel` | (0.05, 0.7, 0.1, 1.0) | Material 3 强调减速：Toast / 胶囊进场 |
| `emphasized_accel` | (0.3, 0.0, 0.8, 0.15) | Material 3 强调加速：快速退场 |
| `exit` | (1.0, 0.0, 1.0, 1.0) | Windows 官方 Slow-Out-Fast-In：退场 |

**弹簧（`tokens.SPRING`，`motion.Spring` / `motion.RectSpring`）**：会被打断的位置 / 尺寸变化（浮层跟随窗口、微调、幻影）用弹簧而不是贝塞尔，中途换目标时保留速度，连按快捷键不会急刹再起步。

| 令牌 | (刚度, 阻尼, 质量) | 用于 |
| --- | --- | --- |
| `snappy` | (632, 42.7, 1) | 响应 0.25 s，轻微过冲：跟随目标、微调 |
| `smooth` | (439, 41.9, 1) | 响应 0.30 s，无过冲：矩形插值、幻影 |
| `gentle` | (247, 31.4, 1) | 响应 0.40 s：整页级切换 |

**M3 Expressive 弹簧（v0.3 新增）**：M3 的表给的是“刚度 / 阻尼比”，`tokens._spring()` 统一换算成上面的 `(刚度, 阻尼, 质量)`（质量固定 1，c = 2ζ√k），别处不要手算。

| 令牌 | (刚度, 阻尼比) | 用于 |
| --- | --- | --- |
| `SPRING_SPATIAL["fast"]` | 1400 / 0.9 | 小控件位移、按钮形变 |
| `SPRING_SPATIAL["default"]` | 700 / 0.9 | 边缘菜单飞出、卡片移动 |
| `SPRING_SPATIAL["slow"]` | 300 / 0.9 | 整页、大面板、网格飞入 |
| `SPRING_EFFECTS["fast"/"default"/"slow"]` | 3800 / 1600 / 800，阻尼比都是 1.0 | 透明度、颜色、高光扫过（不过冲） |
| `SPRING_BOUNCY["soft"]` / `["strong"]` | 700 / 0.75、700 / 0.6 | 需要明显弹性的飞出、吸附 |

规则：**位置 / 尺寸一律走空间弹簧，透明度 / 颜色走效果弹簧**；真实窗口只 `SetWindowPos` 一次，弹性只用在我们自己的浮层 / 幻影上。

代码入口：`motion.make_spring(kind, size)` 按 `tokens.SPRING_SPATIAL` / `SPRING_EFFECTS` / `SPRING_BOUNCY` 构造 `Spring`（`kind` 为 `spatial` / `effects` / `bouncy`，`size` 是该表的档位）；`motion.speed_scale(speed)` 把设置项 `Settings.motion_style_speed`（`fast` / `normal` / `lavish` → 0.6× / 1× / 1.6×）换算成时长与弹簧响应倍率，任务 60 及后续动画复用。

所有弹簧由全局唯一的 `motion.FrameClock`（16 ms）驱动，无订阅者时自动停表；连续 10 帧平均 > 25 ms、远程桌面会话或系统关动画时，`motion.rich_motion()` 返回 `False`，调用方只保留淡入淡出。动画永远不推迟真实结果。

### 4.8 叠放切换动效

- 以截图的原窗口矩形为起点，按 `OFFSET["stack_lift"]` 上浮 6 个逻辑像素，围绕中心放大到 `SCALE_STACK_LIFT`（1.01）。
- 上浮用 `faster`（83 ms）和 `standard`，滑向目标矩形用 `faster` 和 `decelerate`。
  截图等待最多取 `fast`（167 ms），截图加动效按 `normal`（250 ms）分配时间，给最终切换留出余量。首次使用时，截图后端在工作线程准备；准备尚未完成则立即置前，下次切换再使用过渡。
- 悬停预览按 `MOTION["stack_preview_delay"]`（250 ms）确认悬停，缩略图按 `SIZE["stack_preview_w"]`
  和 `SIZE["stack_preview_h"]` 等比缩放。悬停确认后先显示应用名和占位图标，截图返回时替换图标。关闭系统动画时切换立即完成，预览仍保留悬停确认时间。

## 5. 强调色派生规则（`theme.derive_accent`）

输入系统强调色（`theme.read_accent_color` 读注册表 `HKCU\Software\Microsoft\Windows\DWM`，读不到用 `tokens.DEFAULT_ACCENT` 即 Windows 默认蓝），输出一组 `theme.AccentSet`：

| 字段 | 含义 |
| --- | --- |
| `base` | 系统原始强调色（诊断用） |
| `fill` | 主按钮、开关打开、进度条、导航指示条的底色 |
| `fill_hover` / `fill_pressed` | 在 `fill` 上混入黑色 10% / 20%（暗色主题）或白色 10% / 20%（亮色主题） |
| `on_fill` | 压在 `fill` 上的文字 / 图标色（黑或白） |
| `text` | 强调色文字（链接、焦点环、选中标签），对 `window` 对比度 ≥ 4.5 |
| `selection` | 表格选中行 / 文本选区底色（半透明） |

规则照搬 Windows 11：

- **亮色主题**用“深一档”（≈ AccentDark1）：`fill` = 强调色混 18% 黑，字用白色。
- **暗色主题**用“浅一档”（≈ AccentLight2）：把 HLS 亮度抬到 0.62–0.78，字用黑色。
- 派生后**校验对比度**：`on_fill` 对 `fill` < 4.5 就换成黑 / 白里对比度更高的那个；`text` 通过 `_ensure_contrast` 微调亮度直到 ≥ 4.5。所以系统强调色选成极亮的黄（`#FFB900`）或极暗的蓝（`#10137C`）时，按钮上的字依然看得清。`tests/test_ui_design.py` 对一批极端强调色在亮 / 暗两种主题下验证了这两条。

组件里要用强调色，一律读 `theme.accent.*`，不要自己 `mix`。

**容器色对（`tokens.derive_containers`，v0.3 新增）**：胶囊、选中项、Toast 底这类“强调色的淡底”用这一对，不属于 `AccentSet`（它是纯函数，组件直接调 `tokens.derive_containers(accent, dark)`）。

| 字段 | 亮色主题 | 暗色主题 |
| --- | --- | --- |
| `container` | 亮度 0.90、饱和度 ×0.60 | 亮度 0.28、饱和度 ×0.55 |
| `on_container` | 亮度 0.15、原饱和度 | 亮度 0.92、饱和度 ×0.40 |

- `on_container` 对 `container` 的对比度在全部测试强调色下 ≥ 4.5（实测最低 5.8）。
- **容器底和窗口底很接近**（亮色主题对比度只有 1.1–1.2），这是 M3 的“淡底”取向；直接放在 `window` 上时要配 1 px 描边（`Palette.card_stroke`）或阴影，否则看不出形状。
- `AccentSet` 暂未暴露这两个字段（`theme.py` 归后端半），需要时在 PR 里提“接口变更请求”。

## 6. 图标规范（`wm.ui.icons`）

- 全部是**内置 SVG**，没有图片文件，不依赖 Segoe Fluent Icons 字体（那只有 Win11 才有，Win10 是 Segoe MDL2 Assets，码点不完全一致）。
- **24×24 网格（`viewBox="0 0 24 24"`），描边 1.5，圆头圆角，不填充**；与 Fluent 的 Regular 线性图标一致。极少数“实心感”的图标（如 `play`）也用闭合描边路径，不用 `fill`。
- 尺寸：控件里 16（`SIZE["icon"]`），设置卡片 20（`SIZE["icon_card"]`），空状态 40。
- 取用：
  - `icons.pixmap(name, color, size, dpr=...)`：给 `QLabel` / 自绘；`dpr` 传 `widget.devicePixelRatioF()`。
  - `icons.icon(name, color, size)`：给 `setIcon`（内含 1x / 2x / 3x 三档）。
  - `icons.icon_url(name, color)`：给样式表 `image: url(...)`（样式表只能引用文件，所以写到临时目录并缓存）。
- `color` 必须是不透明的 `#RRGGBB`，或 `#AARRGGBB`（透明度会转成 `stroke-opacity`）。半透明主题色先用 `theme.flatten(color, theme.p.window)` 压平。
- 当前全部图标（与 `icons._PATHS` 同步，测试会检查）：

`check`、`chevron_down`、`chevron_right`、`chevron_up`、`clock`、`close`、`edit`、`error`、`file`、`folder`、`grid_view`、`info`、`keyboard`、`layers`、`library`、`monitor`、`notifications`、`overview`、`pause`、`play`、`power`、`record`、`refresh`、`resize`、`restart_alt`、`ruler`、`search`、`settings`、`shield`、`shrink`、`sparkle`、`speed`、`timer`、`trash`、`undo`、`warning`

**新增图标**：在 `icons._PATHS` 里加一行 `"名字": '<path d="..."/>'`（子元素字符串，24 网格，描边 1.5，需要的话可用 `M x y h.01` 画点），然后：

1. 运行 `uv run python scripts/ui_gallery.py`，看 `icons-light.png` / `icons-dark.png` 里是否和其他图标视觉重量一致；
2. 把名字补进本节的图标清单（`tests/test_ui_design.py::test_design_doc_mentions_every_icon` 会提醒）。

**出处与协议**：形状取自 **Material Symbols Rounded**（Google，Apache-2.0，<https://fonts.google.com/icons>）。Material 官方 SVG 是填充路径，而本文件统一用 1.5 px 描边，所以做法是“照它的形状在 24 网格上重画”，不是直接复制路径。新增图标要在下表登记用途；`record` 是唯一用 `fill` 的例外（中心圆点要实心）。

| 图标 | Material Symbols 名称 | 用途（任务） |
| --- | --- | --- |
| `restart_alt` | `restart_alt` | 重置全部快捷键（52b）、恢复默认（56） |
| `record` | `radio_button_checked` | 快捷键录制状态（52b） |
| `shield` | `shield` | 隐私小节（57） |
| `grid_view` | `grid_view` | 排布预览网格、网格吸附（55b / 60） |
| `speed` | `speed` | 动画速度档（60） |
| `notifications` | `notifications` | 通知入口（58） |

应用图标（托盘 / 标题栏 / 任务栏）由 `wm.ui.app_icon` 共用渲染。定稿是靛蓝底板上左下角对齐的三个窗口，配标题栏三圆点，几何和配色见[应用图标定稿](../design/app-icon/README.md)。

- **程序入口**：`app_icon(paused=...)` / `render_app_icon(size, paused=...)`。用 `QSvgRenderer` 渲染内置 SVG；品牌色不随系统强调色改变，暂停态保持轮廓，只换灰色调。
- **托盘尺寸**：16 / 20 / 24 各有独立的整数像素几何；20 px 及以下不画标题栏圆点。窗口和任务栏用主图。
- **缩放档**：`app_icon()` 除了 1.0，还为 16 / 20 / 24 逻辑像素注册 125% / 150% / 200% 的位图（渲染对应物理尺寸并设 `devicePixelRatio`），窗口和任务栏在任一缩放下都命中精确尺寸。托盘不用这条路径：Qt 的托盘代码会向图标请求 `SM_CXSMICON × 当前缩放`（125% 要 25 px、150% 要 36 px），Shell 收到后又要缩回槽位，图标必然发虚；所以 `wm.tray` 用自己的 `QIconEngine` 一律按 `16 × 当前缩放` 出图，并让位图的逻辑尺寸对齐 Qt 请求的边长，避免 Qt 再缩放一次。
- **运行中改缩放**：Shell 不会主动重新取图标，`wm.tray` 监听主屏 `physicalDotsPerInchChanged` 与 `geometryChanged`（Windows 上 `logicalDotsPerInch` 恒为 96，那个信号不会发射），延迟约 0.8 秒合并重设一次当前图标——切换瞬间 Qt 手上的系统度量还是旧值，立即重设拿不到新尺寸。
- **导出**：`uv run python scripts/export_icons.py` 写出主图和三档托盘 SVG（含暂停态），以及 16/20/24/32/48/64/256 的正常态 PNG 和多尺寸 `app-icon.ico`。加 `--sheet` 查看亮 / 暗背景、正常 / 暂停态；加 `--sheet --zoom 10` 放大检查小尺寸。默认输出到 `gallery-out/icons/`，不进仓库。

## 7. 材质与降级

- **Mica**（`wm.ui.effects`）：只在 Windows 11（build ≥ 22000）上启用。`FluentWindow` 在 `showEvent` 里调用 `effects.enable_backdrop`，成功后窗口自己画全透明 + 一层很淡的 `layer`，系统材质才透出来；失败则画纯色 `window`。
- **降级链**：Win11 Mica → Win10 / 非 Windows / 调用失败 → 纯色 `window`。每一步都允许失败，界面照常可用。暗色标题栏在 Win10 1809+ 也会设置。
- **`AWM_NO_MICA=1`**：环境变量，强制关闭 Mica（排查显卡 / 远程桌面兼容问题用）。
- 不需要 Mica 的窗口（图库截图、对话框）传 `FluentWindow(backdrop=False)`。
- 全局基础样式用 **Fusion**（`ThemeManager.install` 设置），因为各 Windows 版本的原生样式差异大，Fusion + 我们的样式表才能在 Win10 / Win11、亮 / 暗下外观一致。
- **系统“透明效果”开关**（任务 50a）：`theme.transparency_enabled()` 读 `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize\EnableTransparency`，`0` 表示用户在“设置 → 个性化 → 颜色”里关闭了透明效果。关闭时浮动层材质必须退化为 `Palette.flyout` 纯色（不透明），文字对比度按第 8 节保证；非 Windows、值缺失或读取失败按 Windows 默认返回 `True`，不能因为读不到注册表就一律降级。具体降级由消费材质的浮层（任务 51 / 55 / 58）执行。

## 8. 无障碍

- **对比度**：正文、次要文字、强调色文字、语义色对其底色都 ≥ 4.5（WCAG AA）；三级文字 `text_tertiary` 只用于占位 / 提示，≥ 3。`tests/test_ui_design.py` 对两套 `Palette` 和一批极端强调色做了校验；新增颜色令牌要同步加测试。
- **键盘**：按钮 / 开关 / 分段选择器 / 导航项都是 `TabFocus`（Tab 能聚焦，鼠标点击不出现焦点框，和 Win11 一致），焦点环宽 `SIZE["focus_stroke"]`，用 `accent.text` 画。开关支持空格 / 回车，分段选择器支持左右方向键。
- **系统“动画效果”开关**：`motion.animations_enabled()` 读 `SPI_GETCLIENTAREAANIMATION`，关闭后 `motion.duration()` 返回 0，`ProgressRing` 不再转圈。
- **高 DPI**：所有尺寸是逻辑像素；位图一律带 `devicePixelRatio`（`icons.pixmap(dpr=...)`、`icons.icon` 三档）。
- **屏幕阅读器**：纯图标按钮必须有文字说明（`IconButton` 的 `tooltip` 同时设成 `accessibleName`；`Button` 纯图标时传 `label=`）。
- **范围声明：Windows 高对比度主题不在本期范围。** 高对比度模式下我们仍按亮 / 暗主题绘制，不会切换到系统高对比度配色。

### 8.1 组件在无障碍树里的样子（任务 50b 实测）

Qt 6 默认暴露 + 我们补的部分（`tests/test_ui_design.py` 会断言）：

| 组件 | 角色 | 名称 | 状态 / 动作 | 我们补了什么 |
| --- | --- | --- | --- | --- |
| `Button` | 按钮 | 文字；纯图标时用 `label=` | 可按压 | `setObjectName("Button")`；`label` 参数 |
| `IconButton` | 按钮 | `tooltip` | 可按压 | `setObjectName("IconButton")` |
| `ToggleSwitch` | 复选框 | 所在 `SettingCard` 的标题 | `checked` 随开关变化 | 状态变化时发 `QAccessible` 状态事件 |
| `SegmentedControl` | 分组，里面每项是单选按钮 | 分组名来自 `SettingCard` 标题；每项是选项文字 | 每项有 `checked`，可 `Invoke`（不需要焦点） | 见 8.2 |
| `KeyCaps` | 容器（Qt 的 `Client`），里面是 3 个文本 | 组合键文本（`Ctrl+Alt+F`） | — | `setAccessibleName(combo)` |
| `Badge` | 静态文本 | 徽章文字 | — | 无（Qt 默认够用） |
| `NavButton` | 复选框 | 导航项文字 | `checked` | 状态变化时发事件 |

`SettingCard.add_control()` 会把卡片标题借给“自己没起名字”的控件（开关、分段选择器），所以读屏器读的是“开机自动启动 开关”而不是一个没名字的开关；改标题时跟着改。

### 8.2 新增自绘控件的无障碍清单

自绘控件（用 `paintEvent` 画的）Qt 默认只当它是一个空容器，**必须**按下面走：

1. **能挂真实子控件就挂**：需要“角色 + 状态 + 可 Invoke”的控件，用一个不画东西、不抢鼠标和焦点的真实子控件承载（分段选择器就是这么做的：每项一个 `QRadioButton`，`paintEvent` 留空、`WA_TransparentForMouseEvents`、`NoFocus`）。Qt 会白送正确的角色、状态和动作，比自己实现 `QAccessibleInterface` 稳。
2. **角色不对就装工厂**：`QAccessible.installFactory(工厂函数)` 返回 `QAccessibleWidget(obj, 角色)`（分段选择器整组报“分组”）。工厂对别的控件返回 `None`，不影响它们。
3. **名称走 `wm.ui.texts`**，不要在控件里散落字符串；`setObjectName()` 给稳定的英文 id（自动化脚本靠它定位），默认是类型名，实例需要定位时由调用方覆盖成 `capsule.fit` 这类。
4. **状态变化发事件**：选中 / 禁用 / 数值变化时调用 `QAccessible.updateAccessibility(QAccessibleEvent(widget, QAccessible.Event.StateChanged))`，否则读屏器和 AI 看到的是旧状态。
5. **只有鼠标能触发的功能不算做完**：浮层（`WindowDoesNotAcceptFocus`）里的功能必须同时有快捷键或托盘入口。
6. **装饰性元素不暴露**：分隔线、背景卡片、动画幻影不要起名字、不要给角色。

Windows 上的 UIA 树由后端半的 `scripts/ui_a11y_dump.py` / `tests/test_a11y.py` 验证（任务 50a）；本节只保证 Qt 层面的角色、名称和状态正确。

### 8.3 UIA 夹具与真机测试（任务 50a）

Windows 真机用夹具打印设置页的 UI Automation 树：

```powershell
uv run python scripts/ui_a11y_dump.py                  # 打印正在运行的设置窗口
uv run python scripts/ui_a11y_dump.py --launch         # 隔离启动示例设置窗口（图库假数据），打印后自动关闭
uv run python scripts/ui_a11y_dump.py --launch --page general
uv run python scripts/ui_a11y_dump.py --launch --json  # 机器可读，tests/test_a11y.py 用
```

隔离启动模式在子进程里用图库假后端显示设置窗口，临时目录存子进程日志与 `LOCALAPPDATA`：不读、不写用户真实配置；打印结束（含出错）在 `finally` 里终止子进程并清理临时目录，不残留窗口和进程；子进程另有 120 秒自毁计时器，父进程异常退出时也不会长期残留。

`tests/test_a11y.py` 只在 Windows 上运行：对 5 个设置页各隔离启动一次，断言窗口与导航存在、所有按钮 / 复选框 / 单选按钮 `Name` 非空、自绘控件角色正确。非 Windows 平台 `pytest.skip`：`uiautomation` 依赖 Windows UI Automation，云端 Linux 跑不了，由真机验收覆盖。

**实测属性映射（Windows 11 + PySide6 6.12，2026-12）**：

| Qt 侧 | UIA 侧 | 说明 |
| --- | --- | --- |
| `QWidget.objectName` | `AutomationId` | 不是单个 objectName，而是**祖先链拼接**：`QApplication.SettingsWindow.NavRail.NavButton`。没有 objectName 的控件用类名占位，所以 5 个导航项、10 个“更改”按钮共享同一个 Aid，**不能当唯一 id**；给实例设唯一 objectName（如 `capsule.fit`）后 Aid 末尾变成 `.capsule.fit`，定位仍建议用 `Name`。 |
| `setAccessibleName` / 按钮文字 | `Name` | 夹具与自动化脚本用 Name 定位控件。 |
| `setAccessibleDescription` | `FullDescription`（UIA 属性 30159） | 不是 `HelpText`（Qt 6.12 实测为空）。 |
| checkable 的 `QAbstractButton` | `CheckBoxControl` + TogglePattern | `ToggleState` 为 0 / 1 / 2（off / on / indeterminate）；NavButton 与 ToggleSwitch 都是这个组合。 |
| 页面栈里的隐藏页 | 不在树里 | `QStackedWidget` 只暴露当前页，测试按页分别启动。 |

真机扫描 5 个设置页的结论：全部按钮 / 复选框 / 单选按钮 Name 非空（现有 `accessibleName` 已够用，无需补齐），自绘控件角色与 8.1 表一致。

## 9. 组件目录（`wm.ui.widgets`）

新界面**只从这里导入组件**：`from wm.ui.widgets import Card, SettingCard, ...`。下面每个组件给出用途、最小示例和注意事项。

### FluentWindow

顶层窗口基类：Mica + 暗色标题栏 + 主题切换后自动重绘。

```python
class MyWindow(FluentWindow):
    def __init__(self) -> None:
        super().__init__()          # 不要 Mica 时 super().__init__(backdrop=False)
        layout = QVBoxLayout(self)  # 布局和内容照常
```

注意：窗口自己 `paintEvent` 画背景，不要在子类里再给窗口设背景样式。`backdrop_active` 属性可查 Mica 是否生效。

### Page

导航右侧的滚动内容页：标题 + 副标题 + 居中限宽（`SIZE["page_max_width"]`）的内容列。

```python
page = Page("快捷键", "按下组合键即可适配当前窗口")
page.section("全局")
page.add(setting_card)
page.add(info_bar)
```

注意：`add` 总是插在末尾弹性空白之前；表格页用 `remove_tail_stretch()` 让最后一项撑满高度；`spacing(px)` 插入额外间距。

### NavRail

左侧导航栏，一组互斥的 `NavButton`，选中项左侧有强调色指示条。

```python
rail = NavRail()
rail.add_item("overview", "overview", "概览")   # (key, 图标名, 文字)
rail.add_item("settings", "settings", "设置")
rail.add_stretch()
rail.currentChanged.connect(on_key)             # 参数是 key
```

注意：第一项自动选中；重复选同一项不发信号；底部可 `add_widget` 放版本号等。
`rail.set_compact(True)` 收起为仅图标（宽 `SIZE["nav_width_compact"]`），导航项文字进 tooltip 和无障碍名称；
导航项只在键盘（Tab）获得焦点时画焦点环，窗口激活时自动落上的焦点不画。

### Card

通用卡片容器（`QFrame#Card`），自带 `body`（`QVBoxLayout`，内边距 `SPACE["lg"]`）。

```python
card = Card()
card.body.addWidget(text_label("内容", "secondary"))
```

注意：不要自己给卡片设背景色或描边。需要分割线用 `Divider()`。

### SettingCard

Win11 设置页的标准行：`[图标] 标题 / 说明 ........ [控件…]`。

```python
card = SettingCard("开机自动启动", "登录 Windows 后在托盘常驻", icon="power")
card.add_control(ToggleSwitch(True))
```

注意：`add_control` 可多次调用（从左到右）；`set_title` / `set_description` 更新文字；最小高度 `SIZE["setting_card_h"]`。

### InfoBar

信息条：`[图标] 标题 消息 ...... [操作按钮] [×]`，`tone` 为 `neutral` / `accent` / `success` / `caution` / `critical`。

```python
bar = InfoBar("caution", "快捷键被占用", "Ctrl+Alt+Z 已被其他程序注册。", closable=True)
bar.add_action(Button("重试"))
bar.set_tone("critical")   # 会同时换图标和底色
```

### Badge

胶囊徽章，`tone` 同上。

```python
badge = Badge("运行中", "success")
badge.set_tone("caution")
```

### KeyCaps

把 `"Ctrl+Alt+F"` 显示成一排键帽（每个键一个 `QLabel#KeyCap`）。

```python
caps = KeyCaps("Ctrl+Alt+F")
caps.set_combo("Win+Shift+S")
```

注意：按 `+` 拆分；键帽用等宽字体。

### HotkeyRecorder

录制单个全局快捷键的输入控件；进入录制前配置暂挂和恢复回调，退出录制时恢复热键。

```python
recorder = HotkeyRecorder("fit", "一键适配当前窗口")
recorder.configure(suspend_hotkeys, resume_hotkeys, show_error)
```

仅在输入控件实际获得焦点时保持录制；Esc 取消，失焦和隐藏也会结束录制。

### EmptyState

空状态：大图标 + 标题 + 说明，可选操作按钮，居中。

```python
empty = EmptyState("library", "还没有记住任何应用", "用快捷键适配一个窗口后，结果会出现在这里。")
empty.add_action(Button("现在试试", "primary"))
```

### Button

标准按钮；`variant` 为 `standard` / `primary` / `subtle` / `danger`。

```python
Button("保存", "primary", icon="check", on_click=save)
```

注意：只接受 Tab 焦点；图标颜色随 `variant` 和主题自动更新；改变体用 `set_variant`。一个区域里最多一个 `primary`。

### IconButton

只有图标的无底按钮，**必须给 `tooltip`**（同时作为无障碍名称）。

```python
IconButton("refresh", "重新探测", on_click=reprobe)
```

### ToggleSwitch

Win11 开关：40×20 胶囊轨道 + 圆形滑块，右侧“开 / 关”文字（`on_text` / `off_text` 可改）。

```python
sw = ToggleSwitch(True)
sw.toggled.connect(on_toggled)   # 就是 QAbstractButton 的信号
```

### SegmentedControl

分段选择器：2–4 个互斥短选项，选中块带滑动动画。选项更多用 `QComboBox`。

```python
seg = SegmentedControl([("aspect", "自适应"), ("ratio", "固定比例")])
seg.currentChanged.connect(on_key)      # 参数是 key
seg.set_current("ratio", animate=False)
```

### ProgressRing

进度环：`set_value(None)` 不确定（转圈），`set_value(0..1)` 确定。

```python
ring = ProgressRing(16)
ring.set_value(None)
```

注意：隐藏时自动暂停动画；系统关闭动画时不转圈。

### FlyoutSurface

浮出层基类：透明窗口 + 自绘阴影 + 圆角卡片底（`RADIUS["flyout"]`）+ 淡入上浮 / 淡出。

```python
class MyToast(FlyoutSurface):
    def __init__(self) -> None:
        super().__init__(Qt.WindowType.ToolTip | Qt.WindowType.FramelessWindowHint)
        e = self.shadow_extent()
        layout = QVBoxLayout(self)
        layout.setContentsMargins(e + 16, e + 12, e + 16, e + 12)  # 内容放在阴影圈里面
```

注意：先把窗口移到最终位置再调 `show_animated()`；需要自绘内容（倒计时条等）重写 `paint_content`。

### ConfirmDialog

Fluent 风格确认对话框（对应 WinUI `ContentDialog`）：标题（`subtitle` 字阶）+ 说明 + 底部灰色按钮区（`window` 底色），
确认 / 取消两个按钮等宽平分。无边框透明窗口 + 自绘阴影（与 `FlyoutSurface` 同一套 `ELEVATION["flyout"]`），
显示时居中到父窗口。

```python
if ConfirmDialog.ask(self, "删除这条配置？", "下次适配时会重新探测。", "删除", danger=True):
    ...
```

注意：`danger=True`（默认）时确认按钮用 `danger` 变体、默认按钮落在“取消”上，误按回车不会执行危险操作；
`danger=False` 时确认按钮用 `primary`。`Esc` 永远等于取消。测试里 monkeypatch `ConfirmDialog.ask` 即可。

### 辅助函数

- `text_label(text, role=None, wrap=False)`：带文字角色的 `QLabel`。
- `set_props(widget, **props)` / `repolish(widget)`：改动态属性后重新套样式（见第 10 节）。
- `ThemeAware`：自绘控件的混入类，实现 `on_theme_changed(theme)` 并在构造末尾调用 `self._watch_theme()`。
- `paint_shadow(...)`：画柔和阴影，`FlyoutSurface` 内部使用。

## 10. 样式表约定（`wm.ui.qss`）

整个应用的样式表只在 `qss.build_stylesheet(theme)` 里生成，由 `ThemeManager` 在安装和主题变化时设置到 `QApplication`。约定：

- **`objectName` 标识“是什么”**：`Card`、`SettingCard`、`InfoBar`、`Badge`、`KeyCap`、`Divider`……选择器写成 `QFrame#Card`。
- **动态属性标识“哪一种”**：
  - `variant`（按钮）：`primary` / `subtle` / `danger`，不写就是标准按钮；
  - `role`（文字）：`title`（28）/ `subtitle`（20）/ `section`（14 半粗）/ `secondary` / `tertiary` / `caption`（12）/ `mono` / `error` / `link`；
  - `tone`（徽章 / 信息条）：`neutral` / `accent` / `success` / `caution` / `critical`。
- **改属性后必须 `repolish`**：Qt 只在控件创建时按选择器匹配一次，改了动态属性要 `unpolish` / `polish` 才刷新。用 `set_props(widget, tone="critical")` 一步完成。
- 只在 `qss.py` 里写颜色 / 字号 / 圆角 / 间距，并且全部取自 `tokens` 与 `Theme`；颜色一律经 `css()` 转换。
- 需要半透明（Mica 透出）的窗口背景不在样式表里，由顶层窗口 `paintEvent` 画。
- 自绘控件（开关、分段选择器、导航项）直接读 `Theme`，用 `QPainter` 画，不走样式表。

## 11. 托盘菜单（`wm.ui.tray_menu`）

- `style_menu(menu)`：让 `QMenu` 变成 Win11 风格——保留系统阴影（`NoDropShadowWindowHint` 置 `False`），打开 `WA_TranslucentBackground` 让样式表里的圆角露出来，图标随主题换色。
- `set_action_icon(action, name)`：给菜单项配图标（名字来自 `icons`），主题切换时自动重新上色。
- `menu_icon(name)`：渲染一个菜单图标。
- 取舍：自绘阴影（无边框透明窗口）在远程桌面 / 部分显卡下可能花屏，所以用系统阴影；代价是阴影仍是矩形，圆角外侧有极淡的直角阴影。

## 11.5 响应式布局（设置面板）

设置面板按**窗口宽度**分三档（`wm.ui.pages.common.layout_tier`，纯函数，有单测），在 `resizeEvent` 里切换。
按窗口宽度而不是内容宽度判定，是因为导航栏收起本身会改变内容宽度，按内容判定会在临界点来回抖动。

| 档位 | 窗口宽度 | 导航栏 | 卡片网格（KPI） | 主从视图 | 其他 |
| --- | --- | --- | --- | --- | --- |
| `wide` | ≥ 1000 | 展开 `nav_width` | 3 列 | 左右并排（详情卡 304） | 表格省掉详情卡里已有的列 |
| `medium` | 760–999 | 收起 `nav_width_compact` | 2 列 | 上下排 | 表格列全显示 |
| `narrow` | < 760 | 收起 | 1 列 | 上下排 | 次要列隐藏；单选卡片竖排；“更改”按钮只留图标 |

规则：

- 间距只用 `SPACE`（4 px 栅格）；窗口默认 1040×700、最小 640×480。
- **文字不截断**：表格主列 `Stretch`、其余 `ResizeToContents`；放不下时优先隐藏次要列，省略号只出现在主列且带 tooltip。
  设置卡片的标题允许换行；长路径插零宽空格在分隔符处折行；状态栏这类单行文字用 `ElidedLabel`（省略号 + tooltip）。
- 新页面实现 `set_tier(tier)`，网格用 `common.reflow_grid` 重排（只移动控件，不重建，状态不丢）。

## 12. 怎么新增一个界面 / 控件（清单）

**新增一个界面（窗口 / 页面 / 浮出层）**

1. 窗口继承 `FluentWindow`，页面用 `Page`，浮出卡片继承 `FlyoutSurface`；尽量用现成组件拼，拼不出再写新控件。
2. 间距、边距用 `SPACE[...]`，尺寸用 `SIZE[...]`，文字用 `text_label(text, role)`，不要写数字。
3. 在模块里导出 `gallery_screens() -> dict[str, Callable[[], QWidget]]`（用假数据，不依赖 Windows），并把模块名登记进 `gallery_screens._MODULES`。
4. 跑 `uv run python scripts/ui_gallery.py`，看亮 / 暗两张图；换强调色再看一次（`--accent "#FFB900"`）。
5. 文案放进 `wm.ui.texts` 或模块常量，中文；注释说明“为什么”。

**新增一个控件**

1. 能用 QSS 表达的（静态外观）：在 `qss.py` 加选择器，颜色取 `Theme`，属性约定见第 10 节；在 `widgets/` 里写一个很薄的类，设 `objectName` 和动态属性。
2. 需要动画 / 复杂状态的：继承相应 Qt 基类 + `ThemeAware`，`paintEvent` 里读 `self._theme`，动画用 `motion.make_animation`，键盘可操作、画焦点环。
3. 在 `widgets/__init__.py` 导出，并在本文第 9 节补一条（用途、最小示例、注意事项）。
4. 在 `tests/test_ui_design.py` 的冒烟测试里加上实例化和主要操作。
5. 在 `scripts/ui_gallery.py` 的组件页里摆一个。

**新增一个令牌**

先改 `tokens.py`（亮 / 暗两套都要加），再改 `qss.py` / 组件使用它，再改本文对应的表格。`test_design_doc_mentions_every_token_key` 和 `test_design_doc_mentions_every_palette_field` 会在你忘了更新文档时失败。新增颜色要在亮 / 暗两套里满足对比度要求，并补测试。

## 13. 不要做

- **不写颜色字面量**（`"#RRGGBB"`、`QColor(255, 0, 0)`）。要颜色就取 `theme.p.*` / `theme.accent.*`；确需新颜色就加令牌。
- **不直接读注册表** 取系统主题 / 强调色。统一走 `theme_manager().theme`（背后是 `theme.read_accent_color` / `theme.is_dark_mode`）。
- **不在组件里 `setStyleSheet`**。样式只在 `qss.build_stylesheet` 里写；个别控件的状态变化用动态属性 + `repolish`。
- **不写 `#AARRGGBB` 进样式表**；一律 `css()` 转换。
- **不在控件里写毫秒数 / 缓动**；用 `motion`。
- **不自带图片资源**；图标进 `icons._PATHS`。
- **不硬编码字体名**；字体栈在 `tokens.FONT_FAMILIES`。
- **新增令牌先改 `tokens.py` 再改文档**，不要反过来，也不要只改一处。
- **不在主题变化后缓存颜色**；自绘控件用 `ThemeAware` 接 `on_theme_changed`。

## 14. 已知限制与后续路线

已知限制：

- Windows 高对比度主题不适配（见第 8 节）。
- 托盘菜单的系统阴影是矩形的（见第 11 节）；Win10 没有 Mica，用纯色 `window`。
- Fusion 样式下 `QComboBox` 的下拉列表、`QMessageBox` 的按钮靠全局样式表近似，和原生控件仍有细微差别。

后续路线——**能力 B（多窗口排布）的界面方向**，沿用同一套令牌，不另起炉灶：

- **布局预览画布**：在一块 `card` 底色的画布上，按显示器工作区比例画出各窗口的目标矩形；矩形用 `accent.selection` 填充、`accent.fill` 描边，当前选中项加 `focus_stroke` 粗的焦点环；对齐辅助线用 `divider`。尺寸、圆角取 `RADIUS["control"]`，不新增圆角值。
- **窗口缩略卡片**：每个窗口一张小卡片（缩略图 + 应用图标 + 标题 + `Badge` 标注“VLM 标签”）；悬停用 `card_hover`，拖拽排序动效用 `MOTION["fast"]` + `EASING["standard"]`。
- **方案对比**：用 `SegmentedControl` 在“自动 / 手动 / 上次”之间切换，用 `InfoBar` 说明 VLM 是否在线（`tone` 区分在线 / 离线 / 云端开启）。
- 新增这些控件时，仍然按第 12 节清单走：先用现有组件拼，缺的才补，并进图库。

## 15. 图库使用说明（`scripts/ui_gallery.py`）

图库把全部组件和各界面渲染成 PNG（亮 / 暗两套），用来肉眼检查设计是否一致。Linux 上也能跑（offscreen，字体会回退），Windows 上用真实字体。

```powershell
uv run python scripts/ui_gallery.py                    # 输出到 ./gallery-out/
uv run python scripts/ui_gallery.py --out D:\tmp\g      # 指定目录
uv run python scripts/ui_gallery.py --accent "#FFB900"  # 换强调色（建议常用极亮 / 极暗色各看一次）
```

- 内置两页：`components`（所有基础组件）和 `icons`（全部图标）；其余由各界面模块的 `gallery_screens()` 提供，经 `wm.ui.gallery_screens.collect_screens` 汇总（例如 `tray-menu`）。
- 渲染器必须只用假数据，不依赖真实窗口 / Windows API。
- 截图不进仓库（见 `.gitignore`）。
- 改了令牌、样式表或组件之后，先看图库，再提交。

---

## v0.4 Web 设计规范（草案）

> **状态：草案，2026-12-12 起草，待主管审查、用户审美确认。** 本部分只管 v0.4 的 Tauri 2 前端（`app/ui/`，React + TypeScript + Vite，跑在 WebView2 里）。上面第 1–15 节描述的是 v0.3 Python 版（`src/wm/ui/`），在 Python 版退役前继续有效，`tests/test_ui_design.py` 的文档一致性检查也只针对那几节，**不要删改**。
>
> 设计依据见[迁移计划](plan-v0.4-tauri.md)、[历史交接稿第 5 节](https://github.com/Sprink1eT/adaptive-window-manager/blob/ebd16093f4bbc4d27c372c00343369ffc84bf05e/docs/archive/handoff/v0.4-astra-supervisor.md)和[动效分镜](https://github.com/Sprink1eT/adaptive-window-manager/blob/ebd16093f4bbc4d27c372c00343369ffc84bf05e/docs/archive/v0.3-python/tasks/60-motion-styles.md)。新版令牌见 [tokens.ts](../../app/ui/tokens.ts)。
>
> **标记约定**（每条结论后面标一个）：
>
> - 【已定】用户已经确认过，改动要先问用户；
> - 【沿用】来自已合并的计划、任务规格或 AGENTS 规则（括号里写出处），本草案只是复述；
> - 【主管定】主管已经裁决的工程取舍；
> - 【建议】审美总监的提案，M5 / M6 开工前需要用户过目；
> - 【待测】需要真机测量或样片评审才能定，数值只是起点，不是承诺。

### V1 范围与已定结论

两层结构【已定】：

| 层 | 包含什么 | 气质 |
| --- | --- | --- |
| **界面层** | 设置页、托盘菜单、通知、引导、边缘条、排布预览卡片、叠放切换坞 | Fluent 材质为底 + Linear 式极简排版：克制、灰阶、hairline 描边 |
| **舞台层** | 能力 B 排布时的全屏动画（以及能力 A 适配结果的可选过场） | “工程制图工作台”线稿动画：华丽但符合物理直觉，“大隐于市” |

其余已定结论：

- 先做满配，再做减法，拆成用户从简到繁自选的开关【已定】。
- 液态玻璃只用在舞台层的制图工具和少数控件上；它只能折射页面内的内容，不折射桌面【已定】。这是使用范围的上限，不是必须使用；实现方式见 V4、V10-D9。
- 视觉令牌只放 `app/ui/tokens.ts`，界面代码禁止颜色和字号字面量【沿用：迁移计划 §2、任务 70 的 AGENTS 规则 11】。
- 隐私应用不截图、不上云；动窗口前先压撤销栈【沿用：AGENTS 硬性规则】；动画不推迟真实窗口落位【沿用：任务 60 规格 1、本文 4.7 节】。
- **界面层的具体样子还没定**【待用户决定】。本草案只给骨架和边界，具体样稿要在 M5 前出图，由用户看样后选（V10-D1）。

### V2 设计原则（网页版）

1. **灰阶为底，只让状态和数据带色。** 强调色只用于主操作、焦点环、选中态和进度；大面积底色不用强调色，不用渐变【建议】。
2. **材质只在“底”和“浮出层”。** 窗口底和浮出层可以透出系统材质；列表、文字区、表单等内容区一律不透明（见 V4）【建议】。
3. **令牌是唯一的事实来源。** 颜色、字号只来自 `app/ui/tokens.ts`，组件里没有字面量【沿用：规则 11】；间距、圆角、时长、曲线也放进同一文件【建议】。
4. **键盘一等公民。** 所有可交互元素可 Tab 到达，焦点环只在键盘操作时出现（`:focus-visible`）【建议，沿用 v0.3】。
5. **动效讲因果。** 每段动画都要能回答“窗口从哪来、到哪去、为什么停在这”；界面层动效短而少，华丽留给舞台层；系统关动画时一律到终点【建议】。
6. **不联网、不带外部资源。** 只用系统字体、内联 SVG 图标、代码绘制的图形；不加载网络字体、CDN 脚本或远程图片，前端 CSP 默认拒绝外部来源【建议】。

### V3 令牌

#### V3.1 结构

- **唯一来源是 `app/ui/tokens.ts`**【沿用：规则 11】。所有原始值（颜色、字阶、间距、圆角、时长、曲线、弹簧参数、亮 / 暗 / 高对比映射用到的数值）都写在这一个文件里，`as const` 常量，纯数据，带类型【建议】。
- **不另建并列或同名的来源**：不在其他目录再建 `tokens.ts`，也不建 `tokens.css`、`tokens.json`、主题常量文件之类再存一份数值【建议，依规则 11】。
- 读取它的代码（按亮 / 暗 / 高对比选值、强调色派生、把当前主题写成 `:root` 上的 CSS 自定义属性 `--wm-*`）是纯函数，可单测；它们放在哪个文件由 M5 任务定，**只读 `tokens.ts`，不存数值**【建议】。
- 组件样式只读 `var(--wm-…)`；需要在 TS 里用数值（Canvas 绘制、弹簧）时从 `app/ui/tokens.ts` 导入，不在组件里复制【建议】。
- 命名：`--wm-<类别>-<角色>[-<状态>]`，例如 `--wm-color-control-hover`、`--wm-radius-card`、`--wm-motion-fast`、`--wm-ease-decelerate`。TS 侧用同一角色名的驼峰形式。
- **颜色存成 `rgba()` 或 `{ r, g, b, a }`，不存 8 位十六进制。** v0.3 的 `Palette` 是 Qt 的 `#AARRGGBB`，CSS 的 8 位十六进制是 `#RRGGBBAA`，顺序正好相反；移植时用脚本从 `tokens.py` 换算，不手抄（见 V11）。
- 检查：M5 开工时在前端 lint 里加“`tokens.ts` 之外禁止颜色字面量 / `cubic-bezier(` / 毫秒数”的规则（具体用哪个 lint 插件由执行者核实，不在本文指定）。

#### V3.2 颜色角色

**沿用 4.1 节 `Palette` 的全部角色名和语义**【建议】：一套词汇贯穿新旧两版，审查时可以逐项对照。数值起点 = v0.3 的亮 / 暗两套值换算而来【建议】；Linear 化以后是否整体降低卡片对比、加深暗色底，要看 M5 样稿【待测】。

强调色【建议】：后端按 v0.3 的办法读系统强调色（`theme.read_accent_color` 同一注册表位置），通过事件推给前端；前端用移植过来的 `derive_accent` 纯函数得到 `fill` / `fill_hover` / `fill_pressed` / `on_fill` / `text` / `selection` 与容器色对，规则照搬第 5 节。前端不自行猜测系统强调色。

v0.4 新增角色（只给舞台层用，取值规则是提案，具体色值待样片评审）【建议 / 待测】：

| 角色 | 用途 | 取值规则（相对已有角色派生，不新造色相） |
| --- | --- | --- |
| `ink` | 舞台层主线条：画框、尺边 | 跟随 `text`，亮暗自动反相 |
| `ink_construction` | 构造线、网格、辅助对齐线 | 跟随 `text_tertiary` 再降透明度 |
| `ink_dimension` | 尺寸标注（数字、箭头、界线） | 跟随 `text_secondary` |
| `ink_final` | 最终落定的框 | 强调色 `accent.text`，全场唯一带色的线 |
| `mat` | 绘图垫底 | 在桌面上叠一层半透明 `window`，透明度待定 |
| `scrim` | 桌面压暗 | `shadow` 基色，不透明度起点参考 plan.md “约 40%”，待样片评审 |
| `ghost_fill` / `ghost_stroke` | 窗口幻影的填充 / 描边 | `accent.selection` / `accent.fill`，与 14 节布局预览画布一致 |

#### V3.3 字体与字阶

- 字体栈沿用 `FONT_FAMILIES` / `MONO_FAMILIES`，**只用系统字体，不打包、不下载网络字体**【建议】。
- 字阶沿用 4.2 节 `TYPE` 的 7 档（`caption` … `display`），单位是 CSS px【建议】。
- Linear 式排版补充【建议】：
  - 尺寸、百分比、快捷键等数字一律等宽数字（`font-variant-numeric: tabular-nums`），尺寸读数如 `1280 × 860` 可用 `MONO_FAMILIES`。
  - 一屏只有一个主角：页面标题或一个关键数字用大字，其余压到 `body` / `caption`；不加粗堆叠多级标题。
  - 小号标签可以给英文和数字加字距，中文不加。

#### V3.4 间距、尺寸、圆角、阴影

- 间距沿用 4.3 节 `SPACE` 的 4 px 栅格；尺寸沿用 4.5 节 `SIZE` 的键名，网页版只在需要时增补，不改旧值【建议】。
- 描边：hairline 统一用 `SIZE.stroke`（1 CSS px），焦点环用 `SIZE.focus_stroke`（2 CSS px）【建议】。
- **圆角二选一**【待用户确认，见 V10-D2】：
  - 方案甲（推荐）：控件 `RADIUS.control` 4、卡片 `RADIUS.card` 8、浮出层用 `SHAPE.md` 12。贴近 Win11 原生，和 Linear 的克制一致；不做 v0.3 的“悬停圆角变形”。
  - 方案乙：整套改用 `SHAPE` 阶梯（4 / 8 / 12 / 16 / 28 / 胶囊），保留圆角随状态变形。更活泼，但和“极简”有张力。
- **同一窗口的外轮廓圆角在任何状态下都不变**（选中、换材质、失焦都一样）【建议】。原型里坞的圆角在云母 / 玻璃材质下或选中后变直角（迁移计划 §8 第 1 条），这是 bug，不是设计。
- 阴影：只有浮出层有阴影，卡片靠 hairline 区分层级；阴影令牌按 4.6 节 `ELEVATION` 两档换成 `box-shadow`【建议】。

#### V3.5 层级（z 轴）【建议】

同一窗口内只用四档：`base`（内容）< `sticky`（吸顶栏）< `flyout`（菜单、下拉、提示）< `dialog`（对话框）。通知、坞、边缘条、舞台层都是**独立的系统窗口**，不和设置页抢 z 轴，彼此的上下关系由后端管理。

### V4 材质边界：Fluent 管“底”，Linear 管“面”

**一层材质原则**【建议】：每个窗口最多一层半透明材质。系统材质（Mica / Acrylic）由后端通过 DWM 或 Tauri 的窗口效果设置（具体 API 由 M1 / M5 执行者核实）；网页里不再用 `backdrop-filter` 在它上面叠第二层模糊。

| 表面 | 材质 | 降级（透明效果关、Win10、远程桌面、调用失败） |
| --- | --- | --- |
| 设置窗口底 | Mica【建议】 | 纯色 `window` |
| 设置页内容卡片、列表、表单 | 不透明 `card` / `control` | — |
| 托盘菜单、通知、排布预览卡片、坞、边缘条 | Acrylic 或 Mica Alt，二选一待样稿【待测】 | 纯色 `flyout` |
| 对话框 | 不透明 `flyout` + 阴影 | — |
| 舞台层 | 无系统材质；只有 `scrim` + `mat` 两层半透明色 | 只保留 `scrim`，或整段关闭 |
| 舞台层制图工具（尺、三角板）与少数控件 | 液态玻璃只允许出现在这里【已定：使用范围】；具体哪几个控件【待用户确认，见 V10-D3】；当前先用纯描边版【主管定，见 V10-D9】 | 纯描边版工具（与 `ink` 同色） |

**Fluent 负责的（材质与系统一致性）**：Mica / Acrylic 底、系统强调色、亮暗跟随、系统字体、Win11 窗口圆角与标题栏按钮位置。

**Linear 负责的（排版与克制）**：灰阶界面；1 px hairline 代替粗边框；信息密度偏高、留白整齐；图标按钮代替文字按钮（必须有可读名称）；键帽式快捷键提示；没有渐变、发光、大面积色块和装饰插画。

**液态玻璃的边界**（使用范围【已定】，以下约束除注明外为【建议】）：

- **暂不引入任何液态玻璃库**【主管定】。交接文档提到的 Liquid Glass UI（MIT，React + WebGL2）只是候选；确需使用时另开一项独立评估，覆盖性能（统一脚本测量）、隐私（是否需要读取页面外的画面）和许可证，评估通过前工具一律用纯描边版。
- 它只折射同一页面里的 DOM / Canvas 内容。舞台层里玻璃尺下面能看到的只能是我们自己画的线和网格，**不允许为了“折射效果”去截桌面或窗口**【沿用：AGENTS 隐私规则】。
- 将来接入时必须保留纯描边降级版；系统透明效果关、减动、高对比、WebGL2 不可用时自动切到降级版。
- 界面层的文字永远不压在玻璃上（对比度不可控）。

### V5 组件与状态

#### V5.1 统一状态模型【建议】

| 状态 | 触发 | 视觉变化（只换令牌，不改布局） |
| --- | --- | --- |
| 静止 rest | — | `control` / `card` 底，`control_stroke` 描边 |
| 悬停 hover | 指针进入 | 只换底色：`control_hover` / `subtle_hover` / `card_hover`，按 V6.1 的背景状态规则实现；不位移、不放大 |
| 按下 pressed | 指针按下 | `control_pressed` / `subtle_pressed`；文字降到 `text_secondary`；不缩放 |
| 键盘焦点 focus-visible | Tab / 方向键到达 | 外侧 `focus_stroke` 宽的 `accent.text` 焦点环，与圆角同心；鼠标点击不显示 |
| 选中 selected / checked | 开关打开、分段选中、导航当前项 | `accent.fill` 底 + `on_fill` 字，或指示条；同时有非颜色线索（图标、位置、粗细） |
| 禁用 disabled | 不可用 | `control_disabled` 底 + `text_disabled` 字；不整体调透明度；仍能被读屏读到并说明原因 |
| 忙碌 busy | 后端处理中 | 控件内换成进度环；超过 `MOTION.slow` 才显示，避免闪一下 |
| 出错 error | 校验失败、冲突 | `critical` 文字 + `critical_bg` 信息条；说明“怎么修”，不只说“错了” |

按下与悬停**不缩放、不位移**是 Linear 取向【建议】；如果用户想要 v0.3 那种弹性形变，只在舞台层和坞上用。

#### V5.2 组件清单与适用状态【建议】

✔ = 必须设计并截图；— = 不适用。

| 组件 | rest | hover | pressed | focus | selected | disabled | busy | error | 备注 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Button（主 / 标准 / 无底 / 危险） | ✔ | ✔ | ✔ | ✔ | — | ✔ | ✔ | — | 每屏最多一个主按钮 |
| IconButton | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | — | — | 必须有可读名称和悬停提示 |
| ToggleSwitch | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | — | — | 空格 / 回车切换 |
| SegmentedControl | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | — | — | 方向键切换，滑块走空间弹簧 |
| TextField / 搜索框 | ✔ | ✔ | — | ✔ | — | ✔ | — | ✔ | 焦点时底线换 `accent.fill` |
| SettingRow（设置项行） | ✔ | ✔ | ✔ | ✔ | — | ✔ | — | ✔ | 整行可点时才有 hover |
| NavRail 导航项 | ✔ | ✔ | ✔ | ✔ | ✔ | — | — | — | 当前项用指示条，不靠颜色单独表达 |
| KeyCaps 键帽 | ✔ | — | — | — | — | ✔ | — | — | 纯展示 |
| HotkeyRecorder 快捷键录制 | ✔ | ✔ | ✔ | ✔ | ✔（录制中） | ✔ | — | ✔（冲突） | 冲突时写明被哪个动作占用 |
| InfoBar / Badge | ✔ | — | — | ✔（可关闭时） | — | — | — | ✔ | 语义色只用 `success` / `caution` / `critical` 三组 |
| Toast 通知 | ✔ | ✔（暂停倒计时） | — | ✔ | — | — | — | ✔ | 倒计时进度用线性曲线 |
| Flyout / 菜单 / 托盘菜单 | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | — | — | Esc 关闭并把焦点还回去 |
| ConfirmDialog | ✔ | — | — | ✔ | — | — | ✔ | — | 危险操作的确认按钮不设为默认 |
| ProgressRing / ProgressBar | ✔ | — | — | — | — | — | ✔ | ✔ | 减动时换成静态文字进度 |
| EmptyState | ✔ | — | — | — | — | — | — | — | 一句说明 + 一个动作 |
| 坞的窗口行 | ✔ | ✔（预览） | ✔ | ✔ | ✔ | — | ✔（截图中） | — | 受保护窗口：只显示图标 + 名称 + `shield`，不显示缩略图；隐私状态一变成受保护，立即释放已显示的预览；缩略图只在内存里，不写盘 |
| 边缘条（胶囊） | ✔ | ✔ | ✔ | ✔ | — | — | — | — | 收起时仍要有可读名称 |
| 排布预览卡片 | ✔ | ✔ | ✔ | ✔ | ✔（当前方案） | — | ✔（求解中） | ✔（无解） | 候选方案用 SegmentedControl 切换 |

#### V5.3 无障碍树【建议】

- 用语义 HTML（`button`、`input`、`dialog`、`nav`、`menu`）和必要的 ARIA；不用 `div` 加点击事件冒充按钮。
- 命名规则沿用 8.1 / 8.2 节：名称是中文、不重复角色词，纯图标按钮必须有名称。
- WebView2 会把网页的无障碍树暴露给 UIA。M5 验收要用与 v0.3 任务 50a 同类的 UIA 夹具在真机上抽查名称和角色【待测】。

**舞台层与无障碍树**：目标是读屏不朗读舞台内容、舞台不抢焦点，开始 / 结束由通知层播报“已排布 N 个窗口”【沿用：任务 60 规格 7】。要分两层看：

- **Web 内容**【建议】：舞台根节点加 `aria-hidden="true"`，里面不放可聚焦元素。这只能把网页内容从 Chromium 的无障碍树里拿掉。
- **原生窗口**【待测】：`aria-hidden` 管不到 Tauri / WebView2 的宿主窗口本身，它仍可能作为窗口或窗格出现在 UIA 树里。点击穿透、不可激活、不进任务栏这些窗口样式由后端设置，它们也不等于对 UIA 不可见。原生窗口是否出现、怎样处理（例如给一个明确的名称、确保不可聚焦），M6 真机核实后再定，本草案不承诺“整窗对 UIA 隐藏”。

真机检查（只用夹具窗口触发排布，舞台动画进行中检查）【建议】：

- [ ] 用 UIA 检查工具查看舞台窗口：Web 内容子树里没有可读节点。
- [ ] 记录原生舞台窗口是否出现在 UIA 树里，以及它的名称、控件类型、能否获得焦点。
- [ ] 打开讲述人：舞台内容不被朗读，结束时能听到“已排布 N 个窗口”。
- [ ] 前台窗口和键盘焦点在动画前后不变；Alt+Tab 和任务栏里看不到舞台窗口。
- [ ] 点击舞台覆盖区域，点击落到下面的夹具窗口上。

### V6 动效曲线

#### V6.1 令牌与规则

- 时长、贝塞尔、弹簧**数值全部沿用 4.7 节**（`MOTION`、`EASING`、`SPRING`、`SPRING_SPATIAL` / `SPRING_EFFECTS` / `SPRING_BOUNCY`），在 `app/ui/tokens.ts` 里换成 CSS 可用的形式：时长 → `--wm-motion-*`（ms），贝塞尔 → `--wm-ease-*`（`cubic-bezier(x1, y1, x2, y2)`）【建议】。
- 新增一条 `linear`，**只用于**倒计时进度和铅笔匀速画线【建议】。
- **弹簧先复用既有算法**【主管定】：会被打断的位置 / 尺寸动画用移植自 `motion.Spring`（含 `tokens._spring()` 的换算）的纯函数，与 Python 版用同一批输入对拍；暂不引入动画库，确需时另开一项独立评估性能、隐私和许可证。
- 弹簧参数分工沿用 4.7 节：位置 / 尺寸用空间弹簧；透明度用效果弹簧【沿用】。

**界面层 DOM 动画规则**【建议】（只约束设置页、菜单、通知、坞、边缘条、预览卡片等 DOM 元素）：

1. **只对 `transform` 和 `opacity` 做补间**；不对 `width` / `height` / `top` / `left`、也不对 `background-color` / `color` / `border-color` 做补间。
2. **背景类状态**（悬停、按下、选中底色）两种做法二选一：
   - 直接切换：状态变化时底色立即换成目标令牌，不加过渡；
   - 伪元素叠加：在元素的 `::before` 上铺一层目标状态色，只对这层的 `opacity` 做 `faster` 过渡。
3. 文字色、描边色、图标色的状态变化一律直接切换。
4. **单段补间不超过 `normal`（250 ms）**。例外只有三种：
   - Toast 倒计时进度：时长等于倒计时本身，用 `linear`；
   - 弹簧：不按时长计，按 4.7 节的参数，收敛时间由参数决定；
   - 整窗出现 / 消失（例如设置窗口打开）：可以用 `slow`（400 ms）。
   菜单、浮出层不算整窗，按 D4 的裁决走；D4 未定前按下表的建议值 `normal` 设计，不得自行改回 `slow`。

**舞台层不受上面的 DOM 规则约束**：舞台层是逐帧绘制（Canvas / SVG / WebGL，选型见 V7.4），线条长度、颜色和透明度每一帧都会重新计算，按 V7 的分镜和统一脚本的测量结果管理【建议】。

速度档（快速 0.6× / 适中 1× / 华丽 1.6×，`Settings.motion_style_speed`）**只作用于舞台层**；界面层不受速度档影响【建议】。

#### V6.2 界面层用法表【建议】

| 交互 | 时长 | 曲线 | 动的属性 |
| --- | --- | --- | --- |
| 悬停 / 按下的底色变化 | 直接切换，或 `faster` | `decelerate` | 伪元素叠层的 `opacity`（V6.1 规则 2） |
| 开关滑块、分段选择器底块、导航指示条 | 空间弹簧 `SPRING_SPATIAL["fast"]` | — | `transform` |
| 卡片、列表项进场 | `normal` + 错峰 `stagger`（上限 `stagger_cap`） | `decelerate` | `opacity` + 上移 4 px |
| 浮出层 / 菜单出现 | `normal`（D4 待定） | `emphasized_decel` | `opacity` + 轻微上移 |
| 浮出层 / 菜单消失 | `fast` | `emphasized_accel` | `opacity` |
| Toast 进 / 出 | `normal` / `fast` | `emphasized_decel` / `emphasized_accel` | `transform` + `opacity` |
| Toast 倒计时进度 | 与倒计时相同 | `linear` | `transform: scaleX` |
| 设置页切换页面 | `normal` | `standard` | `opacity` 交叉淡化，不做整页滑动 |
| 叠放切换坞的上浮与滑入 | 沿用 4.8 节（`faster` / `normal`） | 沿用 4.8 节 | `transform` + `opacity` |
| 整窗出现 / 消失 | `slow`（V6.1 规则 4 的例外） | `decelerate` / `accelerate` | `opacity` |

上限和例外以 V6.1 规则 4 为准；浮出层用 `normal` 还是 v0.3 的 `slow` 见 V10-D4。

### V7 舞台层：工程制图工作台

#### V7.1 视觉语言

- **线稿质感，不做写实拟物**【已定】；全部矢量绘制、不用位图素材【沿用：任务 60 规格 4】。不画木纹或金属，“华丽”来自线的节奏和工具的运动，不来自材质【建议】。
- 线的层级【建议】：构造线 `ink_construction`（细、淡）→ 尺边与画框 `ink`（1.5 CSS px）→ 尺寸标注 `ink_dimension`（等宽数字 + 箭头 + 界线）→ 最终框 `ink_final`（全场唯一的强调色）。
- 工具形状【建议】：丁字尺、三角板、铅笔都是简笔线稿 + 少量刻度；铅笔笔尖可以有轻微抖动和墨迹渐显，但抖动幅度小于 1 个 `stroke`，不能让最终框看起来歪。
- 字符海只是举例：这类装饰只在合适的位置出现，不硬加【已定】。
- 舞台层不截任何窗口：幻影只画轮廓 + 应用图标 + 名称，不画窗口缩略图【建议，见 V10-D5】。这样隐私应用和普通应用走同一条路径，也不用等截图。

#### V7.2 分镜（满配版）【建议，时长待样片评审】

以“应用放到左 ⅓”为验收样例（沿用任务 60）。时长是 1× 档的起点，按速度档整体缩放：

| 拍 | 画面 | 时长起点 | 曲线 / 弹簧 | 快速档保留？ |
| --- | --- | --- | --- | --- |
| ① 铺垫 | 桌面压暗到 `scrim`，绘图垫 `mat` 淡入，构造网格错峰显现 | `normal` | `decelerate` | 否 |
| ② 取尺 | 丁字尺 / 三角板从最近的屏幕边滑入，对齐到目标矩形的边 | 空间弹簧 `default` | `SPRING_SPATIAL` | 否 |
| ③ 画框 | 铅笔沿尺边逐段画出目标矩形，尺寸标注随之出现 | 每条边约 `fast` | `linear`（匀速画线） | 是（无铅笔，只画线） |
| ④ 落位 | 窗口幻影从旧矩形走到新矩形，落进框里 | `ghost` + `ghost_hold` | `SPRING["smooth"]` | 是 |
| ⑤ 收场 | 工具沿进场方向撤出，垫子和网格淡出 | `normal` | `accelerate` / `exit` | 否 |

- 多窗口时每个窗口的 ②–④ 按 `stagger` 错峰，总延迟不超过 `stagger_cap`；同一条共享边只画一次【建议】。
- **真实窗口在动画开始时（最迟 120 ms）一次落位**【沿用：任务 60 规格 1】；舞台层只是叠在上面的幻影，动画中途取消不影响结果。
- 用户按 Esc 或开始操作其他窗口：立即跳到 ⑤ 收场【建议】。

#### V7.3 减法开关（满配之后拆）【建议，开关清单待用户确认，见 V10-D6】

| 开关 | 关掉后 |
| --- | --- |
| 动画风格：关闭 / 简洁网格 / 制图拟物 | 关闭时不出舞台层【沿用：任务 60 规格 1】 |
| 速度：快速 / 适中 / 华丽 | 0.6× / 1× / 1.6×【沿用：任务 60 规格 1】 |
| 绘图垫与压暗 | 只在透明背景上画线 |
| 制图工具（尺、铅笔） | 线自己画出来，没有工具 |
| 尺寸标注 | 不显示数字和箭头 |
| 液态玻璃工具（评估通过后才有，见 V10-D9） | 工具改用纯描边版 |

#### V7.4 约束

- 点击穿透、不抢焦点【沿用：迁移计划 M6 验收】；不出现在任务栏和 Alt+Tab【建议】；舞台窗口在启动时预热，不按需创建【沿用：迁移计划 §2】。
- 帧时间 p95、CPU、GPU 用 `supervisor/` 下的统一脚本测，**不采信执行者自报的数字**【沿用：迁移计划 §6】；本草案不承诺任何帧率或耗时【待测】。
- 超预算时逐档降级（制图 → 简洁网格 → 关闭），并在 `Timeline` 上标记 `degraded`【沿用：任务 60 规格 5】；预算具体值在 M6 测完后再定【待测】。
- 绘制技术（Canvas 2D、SVG 还是 WebGL）不在本文指定，M6 先做测量再选【待测】。

### V8 减少动态效果、高对比、透明效果与 DPI

#### V8.1 系统开关的读取【建议】

后端读系统设置并推送给前端，前端以推送值为准；CSS 媒体查询（`prefers-reduced-motion`、`prefers-color-scheme`、`forced-colors`）只作首帧兜底。两者在 WebView2 里是否一致，M5 真机核实【待测】。

| 系统开关 | 来源（沿用 v0.3） | 界面层 | 舞台层 |
| --- | --- | --- | --- |
| 动画效果关 | `SPI_GETCLIENTAREAANIMATION` | 所有时长归 0，直接到终点；进度环换成静态文字 | 不出舞台层；完成后由通知播报结果 |
| 透明效果关 | `EnableTransparency` = 0 | 材质退化为纯色 `window` / `flyout` | 去掉 `mat`，`scrim` 改不透明度更低的纯色或关闭 |
| 高对比主题开 | 系统高对比 / `forced-colors: active` | 见 V8.2 | 只画 `ink_final` 一种线，或整段关闭（见 V10-D7） |
| 远程桌面会话 | 同 v0.3 `rich_motion()` | 只保留淡入淡出 | 关闭 |

#### V8.2 高对比【建议】

v0.3 不适配高对比（第 14 节已知限制）；v0.4 用网页技术后适配成本低，建议列为 M5 的验收项：

- 高对比下颜色全部交给系统颜色关键字（`Canvas`、`CanvasText`、`Highlight`、`HighlightText`、`ButtonText`、`GrayText`），材质、阴影、液态玻璃、半透明底全部关闭。
- 状态不能只靠颜色：选中要有指示条或勾，焦点环在高对比下仍然可见。
- 自绘的 Canvas / SVG 读同一组系统颜色，不在高对比下保留品牌色。

#### V8.3 DPI【建议】

- 坐标约定：后端一律物理像素【沿用：迁移计划 §2、AGENTS 规则 3】；前端一律 CSS px（逻辑像素），两者只在 Tauri 命令 / 事件的桥接层换算一次，换算用后端给出的该显示器缩放，不在组件里各自乘除【建议】。
- Canvas 的位图尺寸 = CSS 尺寸 × 缩放；1 px hairline 在 125% / 150% / 175% 下按物理像素对齐，避免发虚。
- 图标用内联 SVG，不用位图，所以任何缩放都清晰。
- M5 截图验收至少覆盖 100%、150%，舞台层还要覆盖 125%（2K 屏常用档）【建议】。

### V9 前端 PR 设计验收清单

审美总监审前端 PR 时逐条勾选；执行者开 PR 前先自查。【建议】

**截图与录像的取材和存放**（先于下面所有外观、动效检查）【沿用：AGENTS 隐私规则与硬性规则 6、10；细则为建议】

- [ ] 只拍图库假数据页面和自建的非敏感夹具窗口（如 `spike-fixtures` 夹具），不录用户的桌面、真实应用窗口和隐私内容；画面里不出现原始窗口标题，必要时用夹具标题或打码。
- [ ] 文件只写到本机 `%LOCALAPPDATA%\AdaptiveWM\debug\` 下，不写仓库目录，不提交入库；PR 里只写本机路径和看到的结论。
- [ ] 受保护窗口在任何截图、录像、预览里都不出现画面内容；隐私状态切换为受保护时立即释放已显示的预览；缩略图只在内存里，不写盘。

**令牌与代码**

- [ ] 组件里没有颜色字面量（十六进制、`rgb()` / `hsl()`、颜色名）、没有字号字面量、没有毫秒数、没有 `cubic-bezier(`；全部经 `app/ui/tokens.ts` / `var(--wm-…)`。
- [ ] 新令牌先进 `app/ui/tokens.ts`，同时更新本部分对应表格；亮 / 暗（以及高对比映射）都有值；没有另建并列的令牌文件。
- [ ] 没有引入网络字体、CDN、远程图片；没有引入动画库或液态玻璃库（V10-D9）；其他新增前端依赖在 PR 里说明必要性和许可证。

**外观**

- [ ] 亮 / 暗两套截图；强调色至少换一个极亮（如 `#FFB900`）和一个极暗（如 `#10137C`）各看一次。
- [ ] 新组件按 V5.2 的状态矩阵逐个截图（rest / hover / pressed / focus / selected / disabled / busy / error 中适用的）。
- [ ] 100% 与 150% 缩放截图；hairline 不发虚、文字不截断。
- [ ] 材质符合 V4：内容区不透明；透明效果关时退化为纯色；窗口外轮廓圆角在各状态下不变。
- [ ] 界面层没有渐变、发光、大面积强调色。

**交互与无障碍**

- [ ] 键盘走查：Tab 顺序合理，焦点环只在键盘操作时出现，Esc 关闭浮出层并还回焦点，Enter 触发默认动作。
- [ ] 每个可交互元素有中文名称，纯图标按钮有名称和悬停提示；UIA 抽查名称和角色（真机）。
- [ ] 正文、次要文字、强调色文字对底色对比度 ≥ 4.5，三级文字 ≥ 3；状态不只靠颜色表达。
- [ ] 动画效果关：没有任何位移，结果直接出现；高对比开：内容可读、焦点可见。

**动效与舞台层**

- [ ] 界面层 DOM 动画符合 V6.1 规则 1–4：只补间 `transform` / `opacity`；背景状态直接切换或用伪元素叠层的 `opacity`；文字和描边色直接切换；单段 ≤ `normal`，超出的只能是倒计时、弹簧、整窗三种例外。
- [ ] 时长和曲线符合 V6.2；舞台层按 V7.2 分镜（舞台逐帧绘制不套用 DOM 规则）。
- [ ] 真实窗口不因动画推迟落位；Esc 能立刻收场。
- [ ] 舞台层点击穿透、不抢焦点；V5.3 的舞台层真机检查逐项勾选（Web 内容与原生窗口分开记录）；不截任何窗口画面。
- [ ] 帧时间和资源占用由主管用 `supervisor/` 统一脚本复测，PR 里不写执行者自测的性能结论。
- [ ] 舞台层附录像（每段 ≤ 10 秒，按本节第一组的取材和存放规则）：满配一段，每个减法开关至少一段。

**文案**

- [ ] 中文、面向最终用户，不出现开发说明；错误提示写明怎么处理。

### V10 待用户审美确认 / 待裁决项

除 D9 已由主管裁决外，其余各项都是建议，由用户看样稿或样片后选择；本次只写规范，不实现。

| 编号 | 问题 | 审美总监建议 | 谁来定 |
| --- | --- | --- | --- |
| D1 | 界面层的具体样子（设置页、通知、托盘菜单的样稿） | M5 前出 2–3 版静态样稿（同一套令牌，不同密度和材质强度）请用户挑 | 用户（看样稿） |
| D2 | 圆角：方案甲（Fluent 4 / 8 + 浮出层 12，不做圆角变形）还是方案乙（`SHAPE` 全阶梯 + 变形） | 方案甲 | 用户 |
| D3 | 液态玻璃除舞台层制图工具外，还用在哪“少数控件”上 | 只考虑排布预览卡片上的方案切换胶囊和坞的选中指示，各出一版对照 | 用户 |
| D4 | 界面层动效上限：是否把浮出层出现从 v0.3 的 `slow` 降到 `normal` | 降到 `normal`，`slow` 只留给舞台层 | 用户 |
| D5 | 舞台层幻影只画轮廓 + 图标 + 名称，还是对非隐私窗口显示缩略图 | 只画轮廓（不截图，隐私和性能都更稳） | 用户 |
| D6 | 减法开关清单（V7.3）是否合适，默认档是什么 | 默认“简洁网格 + 适中”（沿用任务 60），制图拟物作为可选 | 用户 |
| D7 | 高对比下舞台层：只画最终框，还是整段关闭 | 只画最终框，用 `Highlight` 色 | 用户 |
| D8 | 浮出层材质：Acrylic 还是 Mica Alt | 出样稿对比后定 | 用户（看样稿） |
| D9 | 弹簧用自研移植还是引入动画库；液态玻璃库是否引入 | **已裁决**：先复用既有弹簧算法（移植 `motion.Spring`）并与 Python 版对拍；暂不引入动画库和液态玻璃库，确需时另开一项独立评估性能、隐私和许可证 | 主管（已定） |
| D10 | `scrim` 压暗强度、舞台层各拍时长 | 做一段左 ⅓ 样片，按 0.6× / 1× / 1.6× 三档给用户看 | 用户（看样片） |
| D11 | 高对比适配是否列为 M5 必须项 | 列为必须项 | 用户 |

### V11 与旧章节的关系和移植办法【建议】

- 第 1–15 节继续描述 v0.3 Python 版，`tests/test_ui_design.py` 继续检查它们；Python 版退役（M8）时再决定归档还是删除。
- 网页版令牌**从 `src/wm/ui/tokens.py` 换算生成**，不手抄：M5 第一个任务写一个一次性换算脚本，输出 `app/ui/tokens.ts` 的初始值；对比度测试（`test_text_contrast_on_window`、`test_semantic_colors_on_their_background`、`test_derive_accent_contrast` 的同类断言）移植成前端单测，用同一批强调色对拍。
- 本部分的令牌表在 `app/ui/tokens.ts` 落地后，补一条与 `test_design_doc_mentions_every_token_key` 同类的文档一致性测试（前端侧），由 M5 任务承担。
- 第 12 节“怎么新增一个界面 / 控件”、第 13 节“不要做”的精神对网页版同样适用；网页版的对应清单就是 V9。
