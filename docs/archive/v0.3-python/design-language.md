# 设计语言选型（v0.3 起）：液态玻璃 vs Material 3 Expressive

- **日期**：2026-12-07　**状态**：用户已于 2026-12-07 选定**方案 A（M3 Expressive 叠在 Fluent 2 上）**；方案 B 仅留作备忘
- **与现有文档的关系**：[design-system.md](../../current/design-system.md) 记录“已实现”的 Fluent 2 令牌与组件；本文回答“下一阶段往哪个方向升级”。选定后，把对应令牌**增量**写进 `wm.ui.tokens`，并回写 design-system.md。不推翻现有分层（tokens → theme → widgets）。
- **背景**：用户希望在苹果液态玻璃（Liquid Glass）与谷歌 Material 3 Expressive（下称 M3E）里二选一，取其设计精髓，套进 Windows 桌面应用规范，并保证无障碍树正确，方便以后让 AI 用 Computer Use 操作本程序。

## 1. 调研来源（官方）

| 来源 | 要点 |
| --- | --- |
| Apple HIG [Materials](https://developer.apple.com/design/human-interface-guidelines/materials) | 液态玻璃是“浮在内容之上的功能层”（导航、控件），**不要用在内容层**；自定义控件**要节制**；`regular` 变体（模糊+调亮度，文字多时用）与 `clear` 变体（只在图片/视频等丰富背景上用，亮背景加 35% 暗层）；系统开启“降低透明度/增强对比度”时外观必须能降级；玻璃上的文字要用 vibrant（高对比）颜色 |
| Apple [Adopting Liquid Glass](https://developer.apple.com/documentation/technologyoverviews/adopting-liquid-glass)、WWDC25 #219 | 玻璃的核心是实时折射/高光/随内容明暗自适应，依赖系统渲染器；形状大量用胶囊与同心圆角 |
| Google [M3 Expressive](https://developer.android.com/design/ui/wear/guides/get-started/design-language) | 用**颜色（更深的色调调色板）、形状（圆角随状态变形的 shape morphing）、可变字体轴、动效**四件事表达情绪；动效基于**弹簧**，分“空间弹簧（位置/大小，可过冲）”与“效果弹簧（透明度/颜色，不过冲）”两类 |
| Microsoft Learn [无障碍基础](https://learn.microsoft.com/en-us/windows/uwp/accessibility/basic-accessibility-information)、[UI Automation](https://learn.microsoft.com/en-us/windows/win32/WinAuto/entry-uiauto-win32) | 每个有意义/可交互的元素要有 Name（不要重复角色词）、正确的 Control Type、可键盘操作；容器不必起名；可用 Control/Content/Raw 视图过滤噪声节点；名称要本地化 |
| Microsoft Learn [App icon design](https://learn.microsoft.com/windows/apps/design/iconography/app-icon-design) | 图标是 App 的隐喻，**一个元素、简单形状**，隐喻不超过两个；不放文字；以 **48×48 网格**设计；颜色可用**单色系**（一个色相派生明暗阶梯），渐变/叠加/色调“保持最少”，渐变只用一两级；**至少一半面积在浅色和深色主题上对比度 ≥ 3:1**，明/中/暗三档都要用；层越少越好；正视角、平面层 |
| Microsoft Learn [App icon construction](https://learn.microsoft.com/windows/apps/design/iconography/app-icon-construction) | 至少提供 16/24/32/48/256（Windows 找不到精确尺寸时取更大的缩小，所以要有 256）；**透明底效果最好**，有底板也可以但要自己处理主题；可为任务栏/开始菜单提供浅色、深色两套 |
| Microsoft Learn [通知区域（托盘）](https://learn.microsoft.com/windows/win32/uxguide/winenv-notification) | 托盘图标提供 16/20/24；**优先独特外轮廓而不是方块**；符号优于写实；避免大片纯红/黄/绿（留给状态）；状态用图标变体或右下角叠加，不禁用、不闪烁、不长时间动画（Win7 时代文档，原则仍适用） |
| [Fluent 2 · Iconography](https://fluent2.microsoft.design/iconography) | Fluent 2 应用内图标体系（线性/填充两种风格、统一网格），本项目应用内图标改用 Material Symbols，只借它的“同一网格、同一线宽、不混风格”原则 |
| Android Developers [MotionScheme](https://developer.android.com/reference/kotlin/androidx/compose/material3/MotionScheme) | M3E 动效的官方实现：standard / expressive 两套方案，每套分空间（defaultSpatialSpec 等，可过冲）与效果（defaultEffectsSpec 等，不过冲）的 fast/default/slow 弹簧；4.3 的令牌即按此划分 |

> 注意：官方页面更新很快。M3E 的弹簧刚度/阻尼数值和 Windows 平台细节，Trae 落地前请以 [m3.material.io/styles/motion](https://m3.material.io/styles/motion/overview/specs) 与 Qt 文档为准，本文数值是起点不是真理。

## 2. 对比（针对“PySide6 桌面小工具”这个具体场景）

| 维度 | 液态玻璃 | M3 Expressive | 谁更适合我们 |
| --- | --- | --- | --- |
| 核心卖点能否在 Qt 实现 | 真折射/高光需要 GPU 着色器；Qt Widgets 只能用“模糊 + 渐变描边”**仿**，容易廉价、耗电，且 Windows 的 Acrylic 不折射 | 形状变形、弹簧、色彩、字体都是纯 2D 绘制，QPainter + 我们已有的 `motion.Spring` 就能做 | **M3E** |
| 与已有代码的契合 | 需新增“玻璃材质”层，与 Mica/Fluent 并存 | 我们的 `tokens.SPRING`、`EASING["emphasized_*"]` 已经借用了 M3 曲线；颜色已有强调色派生 | **M3E** |
| 与用户想要的交互契合 | 水滴分离、胶囊、流动感很契合 | 弹性飞出、形状随状态变形、吸附感同样契合，并且有规范化的弹簧令牌 | 平手，M3E 令牌更完整 |
| 可读性与无障碍 | 半透明文字对比度风险大，需处理“降低透明度” | 基于不透明/半透明色调容器，对比度可控 | **M3E** |
| 作为 Windows 应用的“原生感” | 与 Win11 的 Mica/圆角并存会冲突（两套材质） | 与 Fluent 都是“圆角卡片 + 分层”，冲突小，可在 Fluent 骨架上增强 | **M3E** |
| 视觉冲击/录屏展示 | 很吸睛，但仿制效果有风险 | 活泼、色彩饱满，录屏效果好 | 平手 |
| 工作量 | 大（材质 + 性能调优） | 中（令牌增量 + 形状/动效） | **M3E** |

## 3. 推荐：**M3 Expressive 的“形状 + 弹簧动效 + 色彩”，叠在现有 Fluent 2 骨架上；只在浮动层借用液态玻璃的“功能层浮在内容之上、克制使用”原则**

理由（给初学者的版本）：

1. **做得出来**。液态玻璃好看的原因是实时折射，Qt 做不出真的，仿的会显得假；M3E 的弹性和形状变形我们已经有半套代码。
2. **令牌化**。M3E 把弹簧、形状、字阶都写成可复制的表格，AI 编程工具（Trae）照表实现不容易跑偏。
3. **不与 Windows 打架**。窗口主体仍是 Win11 的 Mica + Fluent 卡片，用户不会觉得这是个“外来品”；M3E 只加强：圆角随状态变化、更有弹性的运动、更饱满的强调色。
4. **借液态玻璃的一条原则**：只有“边缘小窗、Toast、排布预览顶栏”这类浮在别的窗口之上的功能层，才允许用半透明 + 模糊（Windows Acrylic，且必须有降低透明度时的纯色降级）；设置页等内容层保持不透明。

> 如果用户坚持液态玻璃：第 5 节给出了“方案 B 令牌”，只会影响材质与形状令牌，**各任务规格不依赖这个选择**（任务只引用令牌名）。

## 4. 令牌清单（方案 A：M3E on Fluent，推荐）

写入 `src/wm/ui/tokens.py`（增量，不删现有）。数值为起点，真机看效果再调。

### 4.1 颜色

- 沿用 `Palette` 的语义角色与 `derive_accent` 派生。新增“容器色”角色：`accent_container`、`on_accent_container`（强调色 90%/20% 明度的色调对，亮暗各一套），用于胶囊、选中项、Toast 底。
- 强调色默认取系统强调色；提供 1 套品牌默认（青绿/蓝，Trae 在任务 50 里从 3 个候选中选并截图给用户确认）。
- 对比度规则不变：正文 ≥ 4.5，纯图标/大字 ≥ 3；每新增一对色就加测试。

### 4.2 形状（圆角随状态变形）

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `SHAPE["xs"]` | 4 | 键帽、徽章 |
| `SHAPE["sm"]` | 8 | 输入框、小按钮 |
| `SHAPE["md"]` | 12 | 卡片 |
| `SHAPE["lg"]` | 16 | Flyout、对话框 |
| `SHAPE["xl"]` | 28 | 大面板、边缘菜单 |
| `SHAPE["full"]` | 999 | 胶囊（隐藏条、Toast、按钮） |
| 变形规则 | 按下：圆角 → `sm`；悬停：圆角 +4；选中：方形 ↔ 胶囊互换 | 通过 `motion.Spring` 驱动圆角半径 |

### 4.3 动效（弹簧为主）

| 令牌 | 类型 | 刚度 / 阻尼比 | 用途 |
| --- | --- | --- | --- |
| `SPRING_SPATIAL["fast"]` | 空间（可过冲） | 1400 / 0.9 | 小控件位移、按钮形变 |
| `SPRING_SPATIAL["default"]` | 空间 | 700 / 0.9 | 边缘菜单飞出、卡片移动 |
| `SPRING_SPATIAL["slow"]` | 空间 | 300 / 0.9 | 整页、大面板、网格飞入 |
| `SPRING_EFFECTS["fast"/"default"/"slow"]` | 效果（不过冲） | 3800 / 1.0、1600 / 1.0、800 / 1.0 | 透明度、颜色、高光扫过 |
| 过冲 | 需要“明显弹性”的场景（飞出、吸附）用阻尼比 0.6–0.75，取自 `SPRING_BOUNCY` | — | 任务 51、56 |

规则：位置/尺寸一律走空间弹簧；透明度/颜色走效果弹簧；**真实窗口只 `SetWindowPos` 一次**，弹性只用在我们自己的浮层/幻影上（沿用 [motion-design 原则](../../current/design-system.md)，不逐帧移动外部窗口）。系统“动画效果”关闭或 `motion.rich_motion()` 为假时一律降级为淡入淡出。另加用户可选的**动画速度档**：快 0.6× / 适中 1× / 华丽 1.6×（作用于时长与弹簧响应，后端不受影响，见任务 60）。

### 4.4 字体（含中文）

- **默认保持系统字体**：西文 `Segoe UI Variable Text/Display`，中文 `微软雅黑 UI`（Win11 自带，零体积，Qt 回退已验证）。这是 Windows 规范的做法，也是最稳的。
- M3E 提倡的“可变字体轴”（权重/宽度随交互变化）：Qt 6.7+ 可用 `QFont.setVariableAxis`；**可选增强**：打包 Roboto Flex（OFL 开源）仅用于数字/标题，体积 ≈ 0.5–1 MB。**不是 v0.3 必需项**，任务 50 评估后若收益不大就不做。
- 字阶沿用 `TYPE`，补一个“展示级（display）”给引导页大标题与 Toast 数字；中文行高按 1.5。
- 不使用不能商用/授权不明的字体；任何新增字体文件必须在 PR 里写明协议。

### 4.5 图标

- **应用图标（矢量）**：已定稿为“尺寸阶梯 + 标题栏三圆点”（靛蓝圆角底板，大中小三个窗口左下对齐，圆点颜色对应三层），几何与颜色见 [docs/design/app-icon](../../design/app-icon/README.md)；一份主 SVG，导出 ICO（16/20/24/32/48/64/256）；托盘用 16/20/24 的逐像素版（20 px 及以下去掉圆点）；在 `ui/app_icon.py` 里用 `QSvgRenderer` 渲染，`scripts/` 里放导出脚本。深浅色托盘都要看得清。
- **应用内图标集**：继续 `icons.py` 的 SVG path 方案（`currentColor` 着色、含 `devicePixelRatio`）；新增图标统一取自 **Material Symbols（Rounded，Apache-2.0）**，保持 24 px 网格、2 px 线宽感；每个新图标在 PR 里写出处与协议；禁止混用多套图标风格。

### 4.6 材质

- 内容层（设置页、对话框）：不透明 Mica/纯色（沿用）。
- 浮动层（边缘小窗、Toast、预览顶栏、叠放坞）：可用半透明底 + 模糊，**必须**在“降低透明度/高对比度/无 DWM 效果”时降级为 `Palette` 的纯色，并保证文字对比度 ≥ 4.5。

## 5. 方案 B 令牌（液态玻璃，仅在用户选择时采用）

- 新增 `MATERIAL["glass_regular"/"glass_clear"]`：半透明底 + Acrylic 模糊 + 1 px 高光描边（上亮下暗渐变）+ 内阴影；明亮背景自动叠 35% 暗层。
- 形状全部改为**同心圆角**（子元素半径 = 父半径 − 内边距）与胶囊；弹簧仍沿用 4.3（苹果的流体感同样靠弹簧）。
- 风险：仿折射会耗 GPU 并在远程桌面/低配机卡顿；必须提供“纯色模式”开关；预计工作量比方案 A 多约 40%。

## 6. 选择开关

**已确认选 A。**以下“先做不依赖风格的部分”的顺序建议仍可参考：任务 50 的无障碍基础设施与 UIA 测试夹具、任务 52 托盘菜单黑框 bug、任务 55/56/58（设置页逻辑）、任务 57 的逻辑层。涉及视觉重做的任务（51 的视觉、53、54、57 的视觉、59、60）现在可全部开工（依赖顺序见 tasks/README.md）。

## 7. 无障碍树规则（让 Computer Use / UIA 能驱动界面）

这是 v0.3 的**硬性验收项**，由任务 50 建立夹具，所有后续任务继承。

1. **每个可交互控件**必须 `setAccessibleName()`（面向用户的本地化短语，如“适配当前窗口”，**不要写“按钮”**，角色由 Qt 映射）、可选 `setAccessibleDescription()`（帮助文字），并 `setObjectName()` 取稳定唯一的英文 id（如 `capsule.fit`）——自动化脚本靠它定位。落地时用 `uiautomation` 实测 Qt 把 objectName 暴露成哪个属性，若不是 AutomationId，就在夹具里约定用 Name 或 `accessibleDescription` 前缀。
2. **自绘控件**（我们用 `paintEvent` 画的胶囊、网格、预览卡片）Qt 默认**看不见**，必须提供 `QAccessibleInterface`（或用真实子控件承载），并声明正确角色：按钮 → `QAccessible.PushButton`，开关 → `CheckBox` + 选中状态，列表项 → `ListItem`，分段选择器 → `RadioButton` 组。
3. **状态变化要对外发事件**：展开/收起、选中、禁用、数值变化时调用 `QAccessible.updateAccessibility(...)`，否则读屏器和 AI 看到的是旧状态。
4. **键盘可达**：所有功能都能用 Tab / 方向键 / 空格 / 回车 / Esc 完成；`Qt.WindowDoesNotAcceptFocus` 的浮层（边缘小窗、Toast）无法被 Tab 到，因此它们**必须提供 UIA `Invoke` 可用的控件**（UIA 的 Invoke 不需要焦点）并同时有对应的全局快捷键/托盘入口，不能是“只有鼠标才能触发”的唯一入口。
5. **噪声过滤**：装饰性元素（分隔线、背景卡片、动画幻影）不暴露（`setAccessibleName("")` 且不设角色，或归 Raw 视图）；容器只在有意义时命名。
6. **动态通知**：Toast 与 InfoBar 要触发 UIA 的通知/`Alert` 类事件（Qt 对应 `QAccessible.Alert`），让读屏器读出。
7. **系统设置跟随**：动画效果（已做）、**降低透明度**（读取 `EnableTransparency` 注册表值或 `SPI_GETHIGHCONTRAST`）、文字缩放（遵守逻辑像素 + 不写死行高）。高对比度主题仍不在 v0.3 范围，但**降低透明度必须支持**。
8. **本地化**：Name/Description 走与界面文案同一来源（`wm.ui.texts`），不要在控件里散落字符串。
9. **自动化验收**：`scripts/ui_a11y_dump.py` 用 `uiautomation` 打印本程序窗口的 UIA 树；`tests/` 里在 Windows 上对每个新界面断言“关键控件存在、Name 非空、角色正确”。云端 Linux 跑不了的部分在 PR 里写明由真机补测。
10. **Computer Use 冒烟**：每个任务的 PR 在 Windows 真机用一次 Computer Use（或 UIA 脚本）完成“打开 → 点主要按钮 → 读到结果”，作为可操作性的证据放进 PR 描述。

## 8. 对已有 Fluent 2 工作的处理

- 保留：Mica、分层卡片、三档断点、`widgets` 组件、令牌分层、动效引擎（`motion.py`）。
- 增量：形状令牌、空间/效果弹簧、容器色、展示级字阶、图标新增。
- 不做：推翻重来、第二套组件库。
- 视觉资源：`ui-redesign/` 截图（项目共享文件夹）是现有 Fluent 2 基线，用于“改版前后对比”。
