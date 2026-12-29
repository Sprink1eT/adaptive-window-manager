# 液态玻璃与前端开源资源调研

## 原生智能托盘的实现取舍（#479，2026-12-27）

[原生面板](../../app/src-tauri/crates/wm-win/src/smart_tray/ui/paint/chrome.rs)把磨砂折射限在导航选中项、预设选择和图示里的浮动工具。正文、列表与输入框使用实色，焦点环独立于当前页标记。折射只采样[本次绘制的局部像素](../../app/src-tauri/crates/wm-win/src/smart_tray/ui/surface/material.rs)，不读取屏幕，也不启动动画或轮询。沿直边内缩时，内半径取外半径减内距，最小为零，使相邻圆角同心。按钮、编辑框、滚动和键盘导航仍由 Windows 原生控件处理。

[标题栏](../../app/src-tauri/crates/wm-win/src/smart_tray/ui/paint.rs)保留系统边框，只向 DWM 请求主窗口背景材质。能否显示 Mica 由系统版本、透明效果和节能策略决定。旧系统拒绝该属性时保留默认标题栏。客户区是应用自己的不透明绘制，系统关闭透明效果不会抹掉其中的明暗。高对比度下关闭自绘折射，示意图改用系统色轮廓。离屏绘制能检查控件排版，无法证明 DWM 显示了哪种材质。

设计依据见 Apple [Materials](https://developer.apple.com/design/human-interface-guidelines/materials)、WWDC25 [219](https://developer.apple.com/videos/play/wwdc2025/219/) 和 [356](https://developer.apple.com/videos/play/wwdc2025/356/)，以及微软 [Windows 几何与间距](https://learn.microsoft.com/windows/apps/design/signature-experiences/geometry)和 [Mica](https://learn.microsoft.com/windows/apps/design/style/mica)。核对使用了 [HIG 存档](https://github.com/rhast2ax/apple-hig-26/blob/66a272fd77fa4d550960a24aa04e02d285fb2afa/foundations/materials.md)、[219](https://github.com/edoardospina/wwdc_videos/blob/31a305d4e585faea24dd2d8675a55e53c3d098b2/all_videos/2025-219.json) 与 [356](https://github.com/edoardospina/wwdc_videos/blob/31a305d4e585faea24dd2d8675a55e53c3d098b2/all_videos/2025-356.json) 字幕和 MicrosoftDocs 的[几何](https://github.com/MicrosoftDocs/windows-dev-docs/blob/docs/hub/apps/design/signature-experiences/geometry.md)及[材质](https://github.com/MicrosoftDocs/windows-dev-docs/blob/docs/hub/apps/design/style/mica.md)原文。

## 以下为前期调研

- **第一部分（历史）**：2026-12-10，v0.3 Python + PySide6 时期的结论，原文保留。
- **第二部分（现行）**：2026-12-13，v0.4 改用 Tauri 2 + React 之后的复查、候选对比和前端大任务开工前的开源评估清单。
- **性质**：只做调研。没有安装或运行任何外部源码，没有引入依赖，没有画正式界面，也不启动 M5 / M6。
- **标记**：【已定】只用于用户或主管已经确认的结论，并注明出处；【建议】是审美总监的意见，要由主管或用户拍板；【待测】必须做样片或真机测量才能下结论。

---

## 第一部分 · 历史调研（v0.3 Qt，2026-12-10）

原文标题“液态玻璃调研与 v0.4 前端方向”。2026-12-10 · 调研结论（用户决定：v0.3 简化前端、补齐后端；v0.4 按“液态玻璃”方向重做前端）

> **适用范围**：这一部分针对 PySide6。到了 v0.4，它的结论分成三类：
>
> - **不适用于当前技术栈**：“代码不能直接用于 PySide6”“不能作为代码依赖引入”。这两条对 PySide6 依然成立，PySide6 并没有因此能用 React 组件。变化在于 v0.4 的界面换成了 React 19，所以这两条不再约束 v0.4（是否引入见第二部分）。
> - **仍然适用，而且和框架无关**：“折射其他应用窗口需要持续截取桌面”。网页里的玻璃只能读取页面自己的像素，本项目也不采集桌面（见 2.2）。
> - **已过时的事实**：“着色器公式未公开”。现在着色器和引擎都在仓库源码里（`src/components/liquid-glass/engine.ts`），见 2.3。第 4 节“v0.4 推荐路线”是按 Qt 写的，已被第二部分取代。

### 1. 调研对象

[liquidglass.onemorethink.dev](https://liquidglass.onemorethink.dev) 是一个 React 19 + Tailwind v4 + WebGL2 的组件库，源码在 [bilalgursen/liquid-glass](https://github.com/bilalgursen/liquid-glass)（MIT）。单人维护，2026-10-30 发布首个预览版，之后更新频繁。

**效果原理**：在 DOM 后放一张 WebGL2 画布，把页面自身内容绘成背景，再用着色器做折射和模糊；着色器公式未公开。

**对 Qt 的可用性**：没有任何 Qt 或桌面端指引，代码不能直接用于 PySide6。

### 2. 可借鉴的部分

| 做法 | 价值 |
| --- | --- |
| 控件高度统一（40 / 48 px） | 玻璃控件大小一致，避免厚薄不均的廉价感 |
| 相邻玻璃控件间距 ≥ 8 px | 两层玻璃贴太近会互相折射出脏边 |
| 平面背景用 tinted 而非 clear | 纯透明玻璃在纯色背景上可读性差 |
| 静止时停止渲染循环 | 没有动画就不烧 GPU |
| 不支持时回退普通外观 | 老系统 / 远程桌面必须能降级 |
| 减弱动效时停止弹簧 | 跟随系统“动画效果”开关 |

### 3. 移植障碍

- **折射其他应用窗口需要持续截取桌面**：与隐私规则（微信等隐私应用不截图、不上云）冲突，也带来性能和耗电问题。
- **Qt 没有现成实现**：需要自研 QOpenGLWidget 着色器，并处理逐显示器 DPI 与 Win10 回退。
- **技术栈不可复用**：组件库是 React / Tailwind 的 Web 实现，不能作为代码依赖引入。

### 4. v0.4 推荐路线

- `src/wm/ui/effects.py` 已有 Mica，继续作为内容层材质。
- 浮层改用 **DWM Acrylic**（`DWMSBT_TRANSIENTWINDOW`），配合 QPainter 绘制高光边、内阴影和弹簧动效，做出“玻璃浮在内容上”的观感。
- **真折射只用于背景可控的应用内窗口**（设置页、引导页），不折射其他应用窗口。
- 工程量中到大，约一个版本的前端工作；先由 Opus 出设计方案，再拆任务。

### 5. 参考

- [liquidglass.onemorethink.dev](https://liquidglass.onemorethink.dev)
- [github.com/bilalgursen/liquid-glass](https://github.com/bilalgursen/liquid-glass)（MIT）
- 现有设计语言与材质记录：[design-language.md](../archive/v0.3-python/design-language.md)、[design-system.md](../current/design-system.md)

---

## 第二部分 · v0.4 复查（Tauri 2 + React，2026-12-13）

研究时参考了[迁移计划](../current/plan-v0.4-tauri.md)、[设计系统](../current/design-system.md)和[早期规则](https://github.com/Sprink1eT/adaptive-window-manager/blob/ebd16093f4bbc4d27c372c00343369ffc84bf05e/docs/tasks/70-v04-rules.md)。

### 2.1 仓库现状（main = `27f9eac`）

| 项 | 现状 | 和本调研的关系 |
| --- | --- | --- |
| 前端依赖 | `app/package.json`：只有 `react` / `react-dom` ^19.3，开发依赖是 Vite 8、TypeScript 6、Vitest、ESLint；没有 UI 组件库，没有 Tailwind | 任何候选都是新增依赖，按 AGENTS“新增依赖前先说明必要性”和 V10-D9 走 |
| 令牌 | `app/ui/tokens.ts` 是任务 71 的占位（3 个颜色、2 个字号、1 个间距） | 规则 11 的唯一来源；M5 按 V3 / V11 扩充 |
| CSP | `app/src-tauri/tauri.conf.json`：`default-src 'self'` | 远程脚本、字体、图片默认被拒；运行时注入样式的库要实测（见 2.4） |
| 系统材质 | Tauri 2 的窗口配置 `windowEffects` 提供 Mica、Tabbed（各有亮 / 暗变体，注释标为仅 Windows 11）和 Acrylic（Windows 10 / 11）等效果。来源：tauri-apps/tauri `dev` 分支 `cb16ec1`（2026-12-12）的 `crates/tauri-utils/src/config.rs` 与 `lib.rs`。`lib.rs` 的注释还写明 Acrylic 在 Windows 10 v1903+ 和 Windows 11 build 22000 上拖动、缩放窗口时性能差 | 材质由系统合成绘制，页面只能叠在它上面，读不到它的像素。各材质的区别见 2.2 |

### 2.2 两条旧结论的新位置

1. **“组件库不能装入 PySide”——不适用于当前技术栈。** 这条对 PySide6 依然成立；变化在于 v0.4 的界面已经换成 WebView2（Chromium 内核）里的 React 19，React 组件库在技术上可以直接使用。是否使用，取决于令牌、依赖、隐私和性能，见 2.3–2.5。
2. **“不能自定义折射桌面”——仍然成立，和用哪个库无关。** 网页里的玻璃只能读取页面自己的像素：
   - WebGL 路线（Liquid Glass UI）先把页面 DOM 重画成一张 Canvas 再折射，画不到页面以外的东西；
   - CSS 路线（`backdrop-filter` + SVG 滤镜）只处理页面里排在它后面的元素。在透明的 Tauri 窗口里，它拿不到窗口后面的桌面像素（原理如此，具体表现【待测】，放进 2.6 的样片）；
   - 想用桌面或其他窗口的像素做自定义折射，就得采集屏幕。**本项目不采集桌面**（AGENTS 规则 6、隐私规则），所以不做。

   系统材质能让窗口背后“透出”东西，但那是系统合成器画的，页面读不到这些像素，也就不能拿来做自定义折射。按微软文档，几种材质的区别是：

   | 材质 | 微软文档的说法 | 背后能看到什么 | 系统何时改成纯色 |
   | --- | --- | --- | --- |
   | Mica | 不透明的动态材质，融合主题和桌面壁纸，给长期存在的窗口（应用、设置）作背景；只采样一次壁纸，为性能设计 | **看不到**其他窗口，只有壁纸和主题带来的色调 | 透明效果关、节电模式、低端硬件时用 `SolidBackgroundFillColorBase`；高对比下用用户选的背景色 |
   | Mica Alt | Mica 的变体，对桌面背景色调染得更重，适合带标签的标题栏（Tauri 的 `Tabbed` 对应这一类，以样片确认为准） | 同 Mica，不透明 | 同上，纯色是 `SolidBackgroundFillColorBaseAlt` |
   | Acrylic（背景亚克力） | 半透明质感；背景亚克力透出桌面壁纸和当前应用背后的其他窗口；推荐用于上下文菜单、浮出层、非模态弹窗等临时界面；渲染吃 GPU，会增加耗电 | 背后的壁纸和其他窗口（经过模糊） | 透明效果关、节电模式、低端硬件时；**背景亚克力在窗口失去激活时也会变成纯色**；高对比下用用户选的背景色 |

   因此：界面层要“看得见背后”，只能选 Acrylic，而且要接受它在窗口不激活时变纯色。我们的通知、坞、舞台窗口设计上都不抢焦点，它们在 Acrylic 下实际是半透明还是纯色【待测】，见 2.6 的 S0b。Mica / Mica Alt 是不透明背景，不能拿来做“透出桌面”的效果。

   所以 V1 / V4 里【已定】的“液态玻璃只用于舞台层制图工具和少数控件，只折射页面内内容”在 v0.4 依然是正确的边界。

### 2.3 用户点名：Liquid Glass UI（bilalgursen/liquid-glass）

| 项 | 核实结果 |
| --- | --- |
| 来源 | 文档 <https://liquidglass.onemorethink.dev/docs>（2026-12-13 可访问），机器可读版 <https://liquidglass.onemorethink.dev/llms.txt>；源码 <https://github.com/bilalgursen/liquid-glass> |
| 版本 / SHA | 文档站 changelog 最新 **v3.4.13（2026-12-12）**；源码 `main` = `ce60ac1563d41a28db965233eeb793e6608b7774`（2026-12-12）。没有 npm 包，也没有 GitHub Release；分发方式是复制源码或用 shadcn 注册表 |
| 许可证与署名 | MIT，`Copyright (c) 2026 Bilal Abdullah Gürşen`。复制任何文件都要保留这行版权和许可文本 |
| 依赖 | 要求 React 19、**Tailwind CSS v4**、`@/` 路径别名。多数控件还要 `@ui-sdk/core` / `@ui-sdk/react`：Apache-2.0，vercel-labs/ui，2026-12-10 是 `0.1.0-beta.25`，仍是 beta，而 kit 自己钉在 `beta.13`。Slider、Switch、Checkbox 还要 `three`。示例图标用 Hugeicons |
| 体量 | `src/components/liquid-glass/` 未压缩源码约 1.13 MB，其中 `engine.ts` 181 KB、`glass-popup.tsx` 97 KB、`glass-carousel.tsx` 90 KB；打包后体积【待测】 |
| 维护 | 单人主导（贡献者统计里 bilalgursen 332 次提交，其余 4 人合计 13 次）。2026-12-12 一天发了 4 个补丁版本：活跃，但变动非常快，接口和外观随时可能变 |
| 原理 | 页面上所有玻璃共用一个 WebGL2 上下文，只有 Slider / Switch / Checkbox 另用第二个上下文（文档 Introduction）。`dom-snapshot.ts` 把 DOM 子树按 CSS 顺序重画进 Canvas2D 当作纹理：内联 SVG 用 `XMLSerializer` 转成 data URL，跨源图片会带 CORS 重新请求一次（文件头注释和第 145–159 行）。没有阴影、锥形渐变、`::before` / `::after` |
| 降级 | 文档写明：没有 WebGL2 或首帧之前保持纯 CSS 外观；“减少动态效果”时弹簧静止（`engine.ts` 第 13、2101 行）；跟随 `prefers-color-scheme`（第 3499 行）；处理了 WebGL 上下文丢失（第 3502 行）。在抽查的 7 个核心文件里，**没有找到**对 `forced-colors`、`prefers-contrast`、`prefers-reduced-transparency` 的处理 |
| 性能 | 文档声称“只在弹簧运动时渲染，静止时完全停止”，设备像素比上限 2（`engine.ts` 第 2662 行）。仓库带一套基于 Chrome CDP 的测量工具（`perf/README.md`）。**以上都是作者自述，本项目一律【待测】**，用主管的统一脚本复测 |
| 令牌适配 | 差。样式用 Tailwind 类，源码里有颜色字面量（如 `glass-button.tsx` 第 82 行的焦点环 `#3291FF`、`glass-card.tsx` 中 9 处十六进制或 `rgba()` 字面量）。文档要求“原样复制，不要移植或简化引擎”。改成读 `tokens.ts` 就等于自己维护一个分叉 |
| 隐私 | 只重画本页 DOM，抽查的文件里没有其他网络请求。风险在于：如果玻璃后面的 DOM 里有窗口缩略图（例如坞的预览），快照会把缩略图复制进 GPU 纹理。这些纹理只在内存里，但隐私状态一变就必须连纹理一起释放 |
| WebView2 / 离线 | 只用 WebGL2 和标准 DOM，原理上可以离线运行；需要的包都能装进本地依赖，不需要 CDN。实际表现【待测】 |

**建议（不是已定）**：

- **不采用**为依赖。依赖 Tailwind 和 beta 版 UI SDK，与规则 11 冲突，变动太快，体量大，也没覆盖高对比。
- **借鉴**设计做法，已写进第一部分第 2 节：行高 40 / 48、间距 ≥ 8 px、平面背景用 tinted、静止停循环、先有 CSS 外观再叠玻璃、减动时冻结弹簧。
- **借鉴**测量方法：分 load / idle / motion / rest 四个窗口统计帧间隔和 GPU 调用。作为主管统一脚本的参考，不替代它。
- 舞台层制图工具如果将来确实想要真折射：按 V10-D9 另开一项独立评估，只把 `engine.ts` + `dom-snapshot.ts` 的最小子集放进隔离样片测性能、隐私和许可证，不进正式依赖。

### 2.4 对比候选

至少比较了两类高质量开源候选：玻璃材质 2 个、可访问控件 4 个，再加上自有 CSS 基线。数据取自 GitHub API 和 npm registry，日期都是 2026-12-13 查询当天。

#### 玻璃材质

| 候选 | 版本 / SHA | 许可证 | 依赖 / 体量 | 维护 | 技术与降级 | 建议 |
| --- | --- | --- | --- | --- | --- | --- |
| [rdev/liquid-glass-react](https://github.com/rdev/liquid-glass-react) | npm `liquid-glass-react` 1.1.1（2025-06-11）；`master` = `ac48eab`（2025-06-13） | MIT | 只有 React ≥ 19 一个 peer 依赖；npm 包 180 KB | **约 18 个月没有提交**，26 个未关闭问题 | SVG `feDisplacementMap` 作 CSS `filter`，加上 `backdrop-filter` 模糊 / 饱和（`src/index.tsx` 第 72、191–192 行）。README 说位移效果只在 Chromium 完整，WebView2 属于这一类。源码里没有找到减动处理；跟随鼠标持续更新 | **不采用**；SVG 位移这一路线**借鉴**为“无 WebGL 的轻量方案”，性能【待测】 |
| [shuding/liquid-glass](https://github.com/shuding/liquid-glass) | `main` = `a2d2e84`（2026-03-26） | MIT | 无依赖，约 9 KB 原生 JS，设计成贴进浏览器控制台运行的演示 | 小型演示仓库 | 用圆角矩形 SDF 生成位移图，再交给 SVG 滤镜 | **不采用**；作为理解原理的**设计参考** |

#### 可访问控件（无样式原语 / 设计系统）

这些库都**不提供玻璃，也不能折射桌面**。它们解决的是键盘、焦点、ARIA 这些 V5 要求的行为，外观仍由我们的令牌决定。

| 候选 | 版本 / SHA | 许可证与署名 | 依赖 / 体量 | 维护 | 令牌适配 | 建议 |
| --- | --- | --- | --- | --- | --- | --- |
| [React Aria Components](https://github.com/adobe/react-spectrum)（Adobe） | npm `react-aria-components` 1.23.0（2026-12-02）；`main` = `0a1095a`（2026-12-11） | Apache-2.0；仓库带 `NOTICE.txt`，分发时要附许可证和 NOTICE | 8 个直接依赖（@react-aria / @react-stately）；npm 包解压 7.4 MB，按需引入后的打包体积【待测】 | 公司团队维护，持续活跃 | 无样式；状态通过 `data-hovered`、`data-pressed`、`data-focus-visible`、`data-selected`、`data-disabled` 暴露，和 V5.1 的状态模型一一对应，直接用 `var(--wm-…)` 写样式 | **候选之一**（见 2.5） |
| [Radix Primitives](https://github.com/radix-ui/primitives)（WorkOS） | npm `radix-ui` 1.8.4（2026-12-07），单件如 `@radix-ui/react-switch` 1.4.4；`main` = `a45c1df`（2026-12-11） | MIT | 可以按组件单独装（Switch 有 7 个依赖、93 KB），汇总包 55 个依赖 | 活跃；Liquid Glass UI 的文档站依赖它，`GlassLens` 专门配合 Radix Tabs 使用 | 无样式；状态通过 `data-state` 等属性暴露，适配良好 | **候选之一**（见 2.5） |
| [Base UI](https://github.com/mui/base-ui)（MUI） | npm `@base-ui/react` 1.9.0（2026-10-09）；`master` = `19b7d18`（2026-12-11） | MIT | 5 个依赖，peer 依赖里有 `date-fns`；解压 10.4 MB | 活跃 | 无样式，适配良好 | 备选，不优先：和前两者重复，日期相关的 peer 依赖对我们没用 |
| [Fluent UI React v9](https://github.com/microsoft/fluentui)（Microsoft） | npm `@fluentui/react-components` 9.75.3（2026-11-24）；`master` = `7f3f5ea`（2026-12-12） | MIT，`Copyright (c) Microsoft Corporation`（GitHub 识别为 NOASSERTION，`LICENSE` 文件正文是 MIT） | 62 个直接依赖；样式用 Griffel 在运行时注入 | 公司团队维护，活跃 | 自带一整套主题令牌（`FluentProvider`），和“`tokens.ts` 唯一来源”冲突；运行时注入样式在 `default-src 'self'` 下能否工作【待测】 | **不采用**为依赖；它的 Fluent 2 Web 令牌命名、动效曲线和高对比主题作为**设计参考** |

#### 自有 CSS 基线

| 项 | 内容 |
| --- | --- |
| 做法 | 窗口背景交给 Tauri `windowEffects` 的系统材质：长期存在的窗口用 Mica 或 Mica Alt（不透明，带壁纸和主题色调）；临时浮出层如果要透出背后内容，用 Acrylic（半透明，由系统合成）。页面只用 `app/ui/tokens.ts` → CSS 变量、1 px hairline、纯色降级；控件用原生 `button` / `input` 加我们自己的样式，按 V5 补键盘行为 |
| 优点 | 零依赖，令牌完全受控，没有额外 WebGL 上下文，不采集任何屏幕像素 |
| 缺点 | 分段选择器、菜单、对话框的焦点管理和 ARIA 要自己写和测，工作量最大；没有真折射 |
| 性能 | 系统材质的开销在系统合成一侧。微软文档说 Mica 只采样一次壁纸，Acrylic 吃 GPU；Tauri 注释说 Acrylic 拖动、缩放时性能差。本项目的实际开销【待测】 |

### 2.5 决策建议（待主管 / 用户裁决，不是已定）

| 领域 | 建议 | 类别 | 谁来定 |
| --- | --- | --- | --- |
| 界面层材质 | 自有 CSS 基线加系统材质：设置等长期窗口用 Mica（不透明）；浮出层在 Mica Alt（不透明）和 Acrylic（半透明，窗口不激活时变纯色）之间选；三者都有纯色降级 | 采用（基线） | 用户看样稿（V10-D8，用 S0a / S0b / S0c 对照） |
| 可访问控件 | 基线加一个无样式原语库，React Aria Components 和 Radix 二选一，用 2.6 的样片 S3 比较后再定。我倾向 React Aria，因为它的状态属性和 V5.1 一一对应；Radix 的优势是能按组件单独装 | 可复用代码（新增依赖） | 主管（依赖），用户不受影响（外观仍由令牌决定） |
| 液态玻璃（舞台制图工具、少数控件） | 当前用纯描边版【已定：V10-D9 主管裁决】；真折射另开独立评估，候选按优先级是：SVG 位移（轻）、Liquid Glass UI 引擎子集（重） | 待实测 | 主管（是否评估），用户（看样片，V10-D3） |
| Liquid Glass UI 整体 | 不引入，只借鉴做法和测量方法 | 设计参考 | 主管 |
| Fluent UI v9 | 不引入，只参考令牌命名、曲线和高对比主题 | 设计参考 | 主管 |
| rdev / shuding | 不引入，只参考技术原理 | 设计参考 | — |

### 2.6 最小对照样片计划（本轮不执行）

前提是主管另行批准。样片放在隔离分支或本机临时目录，不进 `app/`，不算 M5 / M6 开工。

- **场景**：一张“排布预览卡片”。上面放方案切换胶囊（分段选择器）和一把舞台层丁字尺，背景是图库式假数据的线稿网格。只用夹具和假数据，不碰用户窗口。
- **变体**：
  - **S0 基线**：页面用 CSS 变量、hairline 和纯色降级，丁字尺是纯描边版。**同一套控件、同一份页面**，只换窗口材质，拆成三份对照：
    - **S0a Mica**：不透明，只带壁纸和主题色调；
    - **S0b Acrylic**：半透明。要分别在窗口激活和不激活（不抢焦点的浮层）两种状态下截图，确认后一种是否变成纯色；
    - **S0c Mica Alt（Tauri `Tabbed`）**：不透明，染色更重。
    三份之间除材质外不改任何东西，S1–S3 也以同一页面为底。
  - **S1**：Liquid Glass UI 的 `GlassTabs` 和 `GlassLens`，按 `ce60ac1` 原样复制到隔离样片里。
  - **S2**：用 SVG 位移滤镜做的丁字尺（rdev / shuding 的技术路线），自写最小实现。
  - **S3**：同一个分段选择器，分别用 React Aria Components 和 Radix 实现，套同一组令牌。
- **测量（全部【待测】，不采信执行者自报）**。`spike-fixtures/supervisor/` 现有脚本是为坞原型写的：可执行文件路径和坞参数写死在脚本里，用于样片要先改造。按“现有脚本能测”和“要补工具”分开：

  | 指标 | 现有脚本能否测 | 说明 |
  | --- | --- | --- |
  | 静止时 CPU（单核 %）、私有字节、USS、进程数 | 能：`unified_measure.py` 的空闲 30 秒段 | 换成样片的启动参数即可 |
  | 交互中 GPU 引擎占用 | 能：`unified_measure.py` 的活动段（Windows 性能计数器 `GPU Engine`，10 秒） | 只是进程级占用，不是帧时间 |
  | 交互响应时延（像素变化） | 能：`unified_measure.py` 用屏幕取色测展开 / 收起 / 切换的耗时 | 只适合有明确像素变化的动作 |
  | 反复打开关闭后内存和句柄是否回落 | 能：`settings_cycle.py` | — |
  | 隐私状态变化时预览立即消失 | 能：`privacy_check.py` | 只适用于有缩略图的变体 |
  | 同区域同底板的对照录像 | 能：`blind_record.py`（ffmpeg 屏幕录制，60 fps） | 产物写在本机 debug 目录 |
  | 运动中的帧时长 p95 | **要补工具** | 需要页面内的帧计时，或 WebView2 / Chromium 的性能追踪 |
  | WebGL 上下文个数、首个玻璃帧耗时 | **要补工具** | 需要页面内埋点或浏览器追踪 |
  | 打包后 gzip 体积 | **要补工具** | 在构建产物上统计即可，不涉及真机 |
  | UIA 名称和角色 | **要补工具** | v0.3 有 Python 的 UIA 夹具（任务 50a），要改成针对样片窗口 |

  **帧时长只在运动时间窗里统计。** 静止时渲染循环停掉、没有新帧，是预期行为（第一部分第 2 节的“静止时停止渲染循环”），不算帧时长失败。静止段只看 CPU / GPU 是否回落到接近空闲。
- **无障碍和系统开关**：
  - UIA 树里的名称和角色、键盘走查；
  - 减少动态效果、透明效果关、高对比、150% 缩放各截一张图。
- **存放**：截图和录像只写 `%LOCALAPPDATA%\AdaptiveWM\debug\`，不入库（规则 6、10；V9）。
- **交付**：一张对照表加每个变体一段 ≤ 10 秒的录像，交给用户审美裁决 V10-D3 / D8，交给主管裁决依赖。

### 2.7 前后端边界

| 归后端（Rust：`wm-win`、`src-tauri/src`） | 归前端（`app/ui/`） |
| --- | --- |
| 系统材质：`windowEffects` 或 DWM 调用，以及失败时的降级判定 | `tokens.ts`、CSS 变量、控件样式、纯色降级外观 |
| 读系统设置（动画效果、透明效果、高对比、强调色），用事件推给前端 | 按推送值切换外观；媒体查询只作首帧兜底（V8.1） |
| 舞台和浮层窗口的样式：点击穿透、不可激活、不进任务栏 | 舞台层逐帧绘制；页面内的玻璃（如果评估通过） |
| 一切截图（WGC）和隐私判定；缩略图只在内存里，隐私状态一变立即通知前端释放 | 收到释放事件后，立刻丢掉缩略图节点和任何派生纹理；不自己请求屏幕内容 |
| 物理像素和逻辑像素的换算（桥接层统一一次） | 只用 CSS px |

两侧共同的约束：前端不加载任何远程资源（CSP `default-src 'self'`）；新增前端依赖先走 2.8 的清单。

### 2.8 前端大任务开工前的开源评估清单

用户要求：每次较大的前端工作开工前，先检索高水准开源资源，再做选型、设计和派工建议。每次评估都按下面的步骤，写进对应的调研文档或任务书。

1. **先查后做。** 默认做法是找 2 个左右高质量开源候选，再加上“自有基线”一起比较。这是默认方法，不是用户定的硬门槛：找不到合适候选，或者只有一个值得比，就写明检索范围和原因，照样可以给建议。来源优先：官方设计系统（Fluent 2、Apple HIG、Material）、活跃的 GitHub 仓库、npm registry。
2. **逐项登记。** 查不到的字段写“未知”，并说明它会影响哪条结论；不要因为某项未知就自动判为阻塞。确实要阻塞时，写明理由，交给主管决定：
   - 来源链接、版本号或 commit SHA、查询日期；
   - 许可证原文和需要保留的署名，Apache-2.0 还要看有没有 NOTICE；
   - 直接依赖数和关键依赖的成熟度（beta 要标出）；
   - 维护情况：最近提交、贡献者集中度、发版频率；
   - WebView2 / 离线可用性，以及在 CSP `default-src 'self'` 下能否工作；
   - 令牌适配：能否只读 `app/ui/tokens.ts`，源码里有没有颜色或字号字面量；
   - 隐私：有没有网络请求、遥测，会不会读取页面以外的画面；
   - 降级：减动、透明效果关、高对比、无 WebGL；
   - 性能：只列“待测指标”，不抄作者的数字。
3. **红线**（碰到就不推荐，或必须交给用户决定）：
   - 需要截屏或读取其他窗口画面；
   - 必须联网或走 CDN；
   - 带遥测；
   - GPL / AGPL 等传染性许可证（是否接受由用户决定）；
   - 要求绕开令牌直接写颜色，而且无法覆盖。
4. **只读源码，不运行。** 调研阶段用 GitHub API 或网页读源码和元数据，不安装、不执行外部代码。要运行，必须进 2.6 那样的隔离样片，并经主管批准。
5. **结论分三类**：可复用代码（要新增依赖或复制代码，写明许可证义务）、设计参考（只借做法）、待实测（要样片）。审美上的取舍一律标【建议】，等用户看样后决定，不写成【已定】。
6. **开工前复核。** 从调研到真正开工超过 2 周，要重新核对版本、SHA 和许可证。前端生态变化很快，例如 Liquid Glass UI 一天发 4 个版本。
7. **派工时写清边界。** 任务书写明可以动哪些文件、哪些依赖已经批准、样片和截图放在哪里（规则 6、10），以及前后端边界（2.7）。

### 2.9 来源与核对记录

所有链接均在 2026-12-13 核对过。本节涉及的版本和 SHA 都是当天查询的结果。

- Liquid Glass UI 文档：<https://liquidglass.onemorethink.dev/docs>、<https://liquidglass.onemorethink.dev/llms.txt>、<https://liquidglass.onemorethink.dev/changelog.md>
- 源码：<https://github.com/bilalgursen/liquid-glass>（`ce60ac1`）；UI SDK <https://github.com/vercel-labs/ui>（Apache-2.0）
- <https://github.com/rdev/liquid-glass-react>（`ac48eab`）、<https://github.com/shuding/liquid-glass>（`a2d2e84`）
- <https://github.com/adobe/react-spectrum>（`0a1095a`）、<https://github.com/radix-ui/primitives>（`a45c1df`）、<https://github.com/mui/base-ui>（`19b7d18`）、<https://github.com/microsoft/fluentui>（`7f3f5ea`）
- Tauri 窗口效果配置：<https://github.com/tauri-apps/tauri>（`crates/tauri-utils/src/config.rs`、`lib.rs`，`cb16ec1`）
- 微软 Mica 文档：<https://learn.microsoft.com/en-us/windows/apps/design/style/mica>（页面标注最后更新 2026-07-22）
- 微软 Acrylic 文档：<https://learn.microsoft.com/en-us/windows/apps/design/style/acrylic>（页面标注最后更新 2026-12-02）
