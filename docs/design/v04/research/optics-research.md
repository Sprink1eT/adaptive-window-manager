# v04-optics 研究：液态玻璃控件与精致桌面产品

日期：2026-12-13　作者：二级研究员（Sonnet 5.5），上级：首席审美总监
范围：只读公开网页；本机 Edge 无头渲染网页本身（`refs\` 里是我渲染的 PNG，仅作研究证据，未进入任何样片）。未安装任何东西，未抓桌面。

**一句话结论**：玻璃该是“控件被触碰时的一层光学状态”，不是窗口背景，也不是内容容器；折射的对象只能是控件正下方**本页自绘**的东西（刻度、填充条、标签、线稿）。系统材质（Mica / Mica Alt / Acrylic）负责窗口底，两件事要分开设计。

查看方式说明：`文本` = 只读了文字（HTML 转文本 / JSON / 源码）；`实图` = 看过我用无头 Edge 渲染的静态 PNG（文件名在 `refs\`）。**没有任何一条是视频。** 用户库的悬停 / 按下 / 拖动状态无法在静态无头渲染里触发，下面这些状态全部来自文档与源码常量，已逐条标注“文档/源码”，没有假装看过。

---

## 一、来源总表

### A. 用户库 Liquid Glass UI（站点 + 仓库 `bilalgursen/liquid-glass` @ `ce60ac1`，MIT）

| # | 原始链接 | 类别 | 查看方式 | 实际看到什么 | 借鉴 / 拒绝 + 理由 | 关联画面 |
|---|---|---|---|---|---|---|
| S01 | https://liquidglass.onemorethink.dev/docs/introduction.md | 用户库 | 文本 | 21 个组件（Press/Merge/Travel/Flow/Drag/Hold/Slide/Flip/Tick/Stretch/Share/Open/Unfold/Grow/Find/Type/Rise/Expand/Arrive/Spin/Turn）。“一个 WebGL2 上下文画所有玻璃；只有 Slider/Switch/Checkbox 自带第二个上下文”；“静止时免费：只有弹簧在动时才跑渲染循环”；没有 WebGL 时回退纯 CSS，“never a blank box”；减动时弹簧静止。 | 借鉴：静止零成本的渲染模型、WebGL 缺失即退化为 CSS 的原则。拒绝：“逐字复制文件、不得改引擎”的使用规则与我们的令牌体系冲突。 | 全部控件；开屏 |
| S02 | …/docs/switch | 用户库·开关 | 文本 + 实图（`refs\lg-switch.png`） | 静止：蓝色轨道（#3291FF）+ **不透明白色胶囊旋钮，无折射**，轨道高 28px（md；sm 22 / lg 36）；旋钮约为轨道高的 0.85。文档：旋钮跨过轨道时“胀成清玻璃透镜再落回白色”，`lensScale 1.55`、`refraction 26`、`knobBounce 0.3`；拖动与“甩动”都能翻转；`<button role="switch">` + aria-checked，Space/Enter 翻转；减动时旋钮直接跳。源码：设计单位 TRACK 137×60、KNOB 81×51（iOS 比例）；甩动阈值 0.11 px/ms、窗口 80ms。 | 借鉴：“静止白胶囊 → 过渡中变清玻璃 → 落回白胶囊”的三段式；甩动翻转。拒绝：iOS 137:60 比例与 Apple 蓝，Windows 用 ToggleSwitch 的细长比例与系统强调色。 | 设置页开关、教学页 |
| S03 | …/docs/slider | 用户库·滑块 | 文本 + 实图（`refs\lg-slider.png`） | 静止：灰轨道 + 蓝填充 + **白色实心胶囊拇指**（按截图目测约 48×26px；轨道 md=12px，来自 API 表）；按住：拇指“张开成宽透镜”，弯折轨道与填充，随速度挤压拉伸。参数：refraction 37、dispersion 0.12、rimIntensity 0.55、motionStretch 3、motionSmoothing 30、pressSpeed 16、pressBounce 0.4、lensScale 1→0.57（0.57 时与静止拇指一样高，光学随之缩小）、restFrost 1（静止=白胶囊，0=清玻璃）。原生 range input：方向键 / Home / End / PageUp / PageDown。数值 v3.4.8 起用“滚筒”逐位翻转（GlassCounter）。 | 借鉴：restFrost 概念（静止磨砂、按住清透）；lensScale 下限做密集工具栏；原生 range 保键盘。拒绝：数值滚筒（教学页过度表演）。 | 设置页滑块 |
| S04 | …/docs/button | 用户库·按钮 | 文本 + 实图（`refs\lg-button.png`） | 静止（平底灰 + 淡网格上）：半透明灰白胶囊，**下沿厚高光 + 柔投影**，网格线在边缘被轻微弯折，中间不变形。文档规则：“Every button of a dense form: keep the glass for the action that matters”；`pull`（按住拖动，按钮跟随一小段并沿拉伸方向变形，松手回弹）；两个玻璃按钮间距 <6px 会融合成一个体（所以按钮间距 ≥8px）；加载时标签逐字从模糊里出现（GlassSwap，默认 400ms，quick 250ms）。键盘焦点（源码）：`focus-visible:ring-2 ring-[#3291FF] ring-offset-2`，**焦点环画在玻璃之外**，不是玻璃自己的状态；禁用 opacity-40。 | 借鉴：“一屏只给最重要的按钮上玻璃”；焦点环独立于玻璃，便于高对比时替换。拒绝：`pull` 与融合（设置页控件不需要）。 | 首页主按钮、设置页 |
| S05 | …/docs/tabs | 用户库·分段/Lens | 文本 + 实图（`refs\lg-tabs.png`） | 静止：灰色轨道胶囊 + **白色实心选中胶囊**（Day/**Week**/Month/Year，选中字深色，其余灰）。切换：高亮离开原选项，变清玻璃透镜、弯折途经的标签文字，落到新位置又变回扁平胶囊；按住时在按下处长出玻璃；可拖动松手选择。`GlassLens` 可套在任何带 `role=radio/tab` 的自有标记上（Radix 可用）；垂直方向支持；单 tab stop + 方向键（radiogroup）；减动时胶囊直接跳。文本里“透镜下的标签文字按选中色显示、裁成玻璃形状”。 | 借鉴（最该借）：导航指示 = 一枚会旅行的透镜，折射的是**标签文字本身**，这是本页自绘内容，完全成立。拒绝：依赖 UI SDK。 | 首页/设置页导航、方案切换 |
| S06 | …/docs/card | 用户库·卡片 | 文本 + 实图（`refs\lg-card.png`） | 卡片压在一排高饱和色块胶囊上：卡片 85% 白 tint + 3px 磨砂，色块被糊成柔和彩斑、边缘有淡彩色混入；内容（Istanbul 16°、日程两条）清晰。深色卡：62% 深灰 + ~1px 白 45% 描边；浅色卡 2.3.5 起**去掉了描边，只靠阴影**。文档自己写：“A card on a flat background: there is nothing to bend”“Long text and forms: use a plain card”“One or two cards, where what is behind them is part of the design”。示例里的日期卡显示“星期日 13”（说明它的示例也做了中文）。 | 借鉴：库作者自己承认玻璃卡片只在“背后有设计内容”时成立；浅色去描边、深色加白描边的区分。拒绝：把玻璃卡片用于设置页 / 教学页的内容容器。 | 卡片、方案预览卡 |
| S07 | …/docs/checkbox | 用户库·复选 | 文本 + 实图（`refs\lg-checkbox.png`） | 选中：蓝色圆角方块 + 白勾，外缘一圈浅色玻璃边；未选中（圆形）：灰色玻璃帽，带顶部高光和下沿投影，看起来像凸起的珠子。“永远是玻璃帽，不只在按下时”；按下 swell 1.18；勾号“自己画出来”；Space 切换，真 `<label>`。 | 借鉴：勾号描线动画。拒绝：复选框常驻玻璃（它在列表里会重复很多次，违背“只给重要控件”）。 | 设置页 |
| S08 | …/docs/dialog | 用户库·弹层 | 文本 + 实图（`refs\lg-dialog.png`，只见触发按钮） | 文档：页面变暗并不再响应；窗格 60% tint + **10px 磨砂** + 贴边的折射环；**只淡入并围绕自身中心放大，从不滑动**（“so the page the glass shows is the page behind it at every moment”）；从略小处长到略超过再落定；关闭更快；排版取 Apple Alerts（标题距边 22px、按钮距边 14px、按钮 48px 高胶囊、圆角 = 14+24 = 38px，使内外曲线同心；alert 宽 20rem，dialog 28rem）；Command-Period 关闭。 | 借鉴：弹层只做“淡入 + 围绕中心放大”，不滑动；内外圆角同心（外圆角 = 内圆角 + 内边距）；关闭比打开快。拒绝：Apple 蓝/红按钮色与 38px 圆角。 | 确认弹层、教学页 |
| S09 | …/docs/layout（Building a screen） | 用户库·规则 | 文本 | “Glass on the controls, plain panels”；侧栏/检查器是普通元素；“clear glass over a flat empty panel reads as a grey pill — use tinted”；背景由 DOM 绘制：**可见**背景色、线性/径向渐变、图片、文字、内联 SVG，**不可见**：阴影、::before/::after、conic 渐变、其它 mask、旋转、CSS filter；一行统一高度 32/40/48；控件间距 8px（<6px 融合）；每屏最多一个 ActionButton。 | 借鉴：几乎全部规则（它自己就说玻璃不该铺满）。拒绝：把“看不见阴影/伪元素”的限制带进我们的舞台层线稿。 | 全局规则 |
| S10 | …/docs/sweep 与 …/docs/toast | 用户库·转场 | 文本 | Sweep = 一道彩色波穿过整个屏幕，依赖 view transition + WebGL；文档写“takes the whole screen for two seconds”，“Not for every link and every tab”，“a press, a scroll or a key ends the turn at once”；颜色默认 cyan/blue/indigo/purple。Toast：“页面向一处倾斜，toast 从那里升起”。 | 借鉴：任何按键/滚动立即结束转场。拒绝：把 Sweep 当开屏——2 秒全屏彩波与“不阻塞托盘/热键”冲突。 | 开屏 |
| S11 | https://github.com/bilalgursen/liquid-glass/tree/ce60ac1/src/components/liquid-glass（`controls/glass/tokens.ts`、`physics.ts`、`runtime.ts`、`engine.ts`、`glass-button.tsx`、`glass-lens.tsx`） | 用户库·源码 | 文本（raw 源码，只读） | 常量：浅色 surface #dedfe2 / frost #f9fafc→#e2e4e9；深色 #17181d / #2a2c31→#1c1d21；accent #3291FF。光学默认（滑块）：refraction 37、restRefraction 6、bevelWidth 62、dispersion 0.12、frostBlur 4、rimIntensity 0.55、topReflection 0.3、innerShading 0.1、caustic 0.08、shadow 不透明 0.12 / 柔和 34 / 偏移 22（设计单位，按 120 单位高的透镜标定）。弹簧：按压 ω16 ζ0.6；悬停 X ω17 ζ0.42、Y ω12 ζ0.34——**宽高用不同频率，欠阻尼，互相错相，所以悬停时像水滴一样晃**。着色器：法线强度 42、菲涅耳指数 6、边缘光宽 1.1 设备像素；边缘光色随位置在冷白（0.82,0.9,1.08）与暖白（1.2,0.95,0.78）间混合；有指针时边缘光转向指针。引擎 `MIRROR`：玻璃边缘会“镜出”邻居的颜色（line 1、band 0.7、depth 0.58、gain 1.8，换色用约 0.5s 渐变）。只读了 prefers-reduced-motion（runtime.ts:461，engine.ts:2101），**在我 grep 的 Switch / RangeSlider / Checkbox / runtime / engine / glass-lens 里没有 prefers-contrast / forced-colors / reduced-transparency**（其余文件未查）。颜色字面量仍在源码里：engine 1 处、Switch 3、RangeSlider 4、glass-card 6。 | 借鉴：悬停“宽高错相欠阻尼”、边缘光冷暖随位置、按压时形变（不是缩放）、阴影随厚度变；这些都是**可抄做法**而非需要抄代码。拒绝：直接依赖（#110 已定）。 | 全部控件的状态参数 |
| S12 | https://github.com/bilalgursen/liquid-glass/blob/ce60ac1/perf/README.md | 用户库·性能 | 文本 | 作者自带度量：手机档 + CPU 6× 降速、dpr 1/2、每页跑 10 次、中位数 + MAD、“晚帧=相邻帧间隔 >25ms”、`perf:budget` 超预算退出码 1、`perf:gpu` 统计每个 WebGL 调用的 GPU 时间。 | 借鉴：用“预算 + 晚帧计数”而不是“感觉流畅”来验收玻璃。我们未测，不得写成达标。 | 验收方法 |

### B. 系统设计规范

| # | 原始链接 | 类别 | 查看方式 | 实际看到什么 | 借鉴 / 拒绝 + 理由 | 关联画面 |
|---|---|---|---|---|---|---|
| S13 | https://developer.apple.com/design/human-interface-guidelines/materials（取其 JSON 数据 `…/tutorials/data/design/human-interface-guidelines/materials.json`） | 系统规范·Apple | 文本 | “Don’t use Liquid Glass in the content layer.”；例外：“controls in the content layer with a transient interactive element like **sliders and toggles**; the element takes on a Liquid Glass appearance … when a person activates it”；“Use Liquid Glass effects sparingly”；regular（模糊并调亮度，文字多时用）与 clear（高透明，仅用于“视觉丰富背景”之上，亮背景加 35% 暗层）两种，**不得混用**；系统设置“降低透明度 / 提高对比度”会改变玻璃外观；内容层用标准材质（ultra-thin/thin/regular/thick）。 | 借鉴：全部——这是对“玻璃放哪层”最权威的一句话，且与用户库的行为（滑块/开关按住才变玻璃）一致。 | 全局范围 |
| S14 | https://developer.apple.com/videos/play/wwdc2025/219/ | 系统规范·Apple | 文本（逐字稿） | “Elements can even lift up into Liquid Glass temporarily … lets the resting state stay visually quiet”；玻璃出现/消失“by gradually modulating the light bending and lensing”（不是淡入淡出）；“avoid glass on glass”，上层用 fill/透明度/vibrancy；交互时“从指尖下开始发光并扩散到附近玻璃”；窗口失焦时玻璃“recedes”；阴影在文字上方更重、在纯浅底上更轻；玻璃变大则折射更强、阴影更深、散射更软（模拟更厚）；Regular 与 Clear 不混用。 | 借鉴：①静止安静按下升玻璃；②**用折射强度做出现/消失动画**（我们 SVG 里是 `feDisplacementMap` 的 `scale`，kube.io 说动画 scale 不用重建位移图）；③玻璃变大 → 折射更强/阴影更深；④窗口失焦让玻璃退后。 | 弹层、开屏、失焦状态 |
| S15 | https://www.apple.com/newsroom/2025/06/apple-introduces-a-delightful-and-elegant-new-software-design/ | 系统规范·Apple | 文本 | “Controls are crafted out of Liquid Glass and act as a distinct functional layer that sits above apps”；“uses real-time rendering and dynamically reacts to movement with specular highlights”。 | 借鉴：“控件是浮在内容之上的功能层”这一定位。 | 全局 |
| S16 | https://learn.microsoft.com/en-us/windows/apps/design/style/mica | 系统规范·MS | 文本 | Mica：不透明、只采样壁纸**一次**（“specifically designed for app performance”）；Mica Alt 色调更重，用于有标签页标题栏的应用，需 Windows 11（build 22000+）。**回退为纯色**的五种情况：关闭透明效果、节电模式、低端硬件、窗口失活、Windows 版本 <22000；高对比度下显示用户自选背景色。分层：Mica 为底层，内容层用 `LayerFillColorDefaultBrush`（低不透明纯色）。 | 借鉴：全部。尤其“失活即纯色”——托盘小工具的设置窗常处于失活态，界面必须在纯色回退下也好看。 | 窗口底、失焦 |
| S17 | https://learn.microsoft.com/en-us/windows/apps/design/style/acrylic | 系统规范·MS | 文本 | Acrylic 配方：背景 + 模糊 + 排除混合层 + 色彩 tint + 噪点；“Rendering acrylic surfaces is GPU-intensive … can increase power consumption”；**“Don’t put desktop acrylic on large background surfaces of your app”**；背景亚克力只用于瞬时界面（菜单、flyout、非模态弹窗）；“Don’t place multiple acrylic panes next to each other (visible seam)”；不要在亚克力上放强调色文字；窗口失活时背景亚克力变纯色。 | 借鉴：Acrylic 做整个窗口背景与官方建议相反，但可作为“可选风格”；必须注明耗电与失焦即纯色。 | 窗口底档位 |
| S18 | https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/materials | 系统规范·MS | 文本 | “Occluding materials, like acrylic and mica, are used as base layers beneath interactive UI controls. Transparent materials such as smoke are used to highlight immersive surfaces.” Smoke = 总是半透明黑，用于模态下方（压暗背后）。 | 借鉴：模态用“压暗背后”而不是在背后再放玻璃。 | 弹层 |
| S19 | https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/layering | 系统规范·MS | 文本 | 双层：基底层（导航/命令）+ 内容层；高度值：Window 128 / Dialog 128 / Flyout 32 / Tooltip 16 / Card 8 / Control 2 / Layer 1，**描边统一 1px**；控件态高度：Rest 2 / Hover 2 / Pressed 1（按下反而降低）。 | 借鉴：按下 = 高度降低（阴影变紧）；与用户库“按下 = 胀大”相反，需要在 Windows 里选边（见矩阵）。 | 卡片、控件阴影 |
| S20 | https://learn.microsoft.com/en-us/windows/apps/develop/ui/system-backdrops 与 https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type | 系统规范·MS | 文本 | 枚举：`DWMSBT_MAINWINDOW` = Mica；`DWMSBT_TRANSIENTWINDOW` = Desktop Acrylic（最亮变体）；`DWMSBT_TABBEDWINDOW` = Mica Alt；`DWMSBT_NONE`/`AUTO`；“材质效果可能随 Windows 版本变化”；自定义时 `FallbackColor/LuminosityOpacity/TintColor/TintOpacity` 四项，自定义后不再随明暗主题自动换值。 | 借鉴：三档材质与 Win32 枚举一一对应；记得自行处理主题切换时的 tint。 | 窗口底档位 |
| S21 | https://fluent2.microsoft.design/material | 系统规范·Fluent 2 | 文本 | 四种材质：solid / mica / acrylic / smoke；solid 是“最常用”；mica “活动窗口才带壁纸色，失活为中性色，是系统自带的焦点指示”；acrylic 用于 popover/menu；smoke 用于模态下方。 | 借鉴：solid 才是默认；mica 的失活中性色可当作“应用失焦”提示。 | 窗口底 |
| S22 | https://fluent2.microsoft.design/motion | 系统规范·Fluent 2 | 文本 | 原则：Functional / Natural / Consistent / Appealing；“Give larger elements more time than smaller elements”；顶层页面切换“use a quick fade instead of moving or sliding”；Container transform（容器的缩放/移位）、stagger 用“短偏移”；“Poor choreography … appears cheap or takes excessive time”。（页面只给原则，没有给具体毫秒值，我没有取到。） | 借鉴：开屏/页面切换用快速淡入；大元素更久。毫秒值未取到，不凭印象写。 | 开屏、转场 |
| S23 | https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/typography | 系统规范·MS（中文排印） | 文本 | Segoe UI Variable：Light 300 / Semilight 350 / Regular 400 / Semibold 600 / Bold 700；**简体中文 UI 字体 = Microsoft YaHei UI，只有 Regular / Bold / Light**（没有 Semibold）；字阶（epx，字号/行高）：Small 12/16、Text 14/20、Text semibold 14/20、18/24、Display 20/28、28/36、40/52、68/92；“最小：14px Semibold 或 12px Regular，再小在部分语言里不可读”；标题用 sentence case；省略用 ellipsis；每行 50–60 字符；不用 Italic。 | 借鉴：字阶全部直接用；**关键约束：中文没有 600 字重**——标题层级靠字号/颜色，或用 Bold 只一级。 | 全部文字 |
| S24 | https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/geometry | 系统规范·MS | 文本 | 圆角三档：8px（窗口、flyout、dialog）/ 4px（按钮、列表底板）/ 0px（相邻直边、贴靠最大化时）；“progressively rounded corners, nested elements and consistent gutters”。 | 借鉴：骨架用 4/8px；**反方**：Apple 玻璃是全胶囊（圆角=高度/2）。折中见 verdict。 | 全局几何 |
| S25 | https://learn.microsoft.com/en-us/windows/apps/design/controls/toggles | 系统规范·MS | 文本 | “Use a toggle switch for binary settings when changes become effective immediately”；标签一到两个词、尽量名词；默认 On/Off 标签尽量不换；需要“确认/下一步”才生效的用复选框。 | 借鉴：设置页“即时生效”用开关、“需应用”用复选。控件尺寸数值未取到，不写。 | 设置页 |

### C. 精致桌面产品（官网 / 文档页实图；**多为营销页，看不到设置页开关细节**，如实标注；本节与 E 节里的像素、圆角、字号数字均为我对 PNG 的**目测估计**，不是读 CSS 得到的）

| # | 原始链接 | 类别 | 查看方式 | 实际看到什么 | 借鉴 / 拒绝 + 理由 | 关联画面 |
|---|---|---|---|---|---|---|
| S26 | https://www.raycast.com/ | 产品·启动器 | 实图（`refs\p-raycast.png`） | 纯黑页面，只有一句大标题“Your shortcut to everything.”（粗无衬线，约 56px）+ 一行小说明 + 一个浅色“Download for Windows”按钮 + 等宽小字“Windows 10+ (x64 or ARM64) / Install via WinGet”。完全没有玻璃控件。 | 借鉴：克制——大标题 + 单按钮 + 等宽小字写系统要求，开屏可以这么安静。 | 开屏/首页 |
| S27 | https://www.raycast.com/windows | 产品·启动器（Windows 原生同类） | 实图（`refs\p-raycastwin.png`） | 黑底，巨大展示字“A New Start”（细长衬线式，带 halftone 颗粒影像）；一个深色半透明命令面板渐隐在文字下方（图标 + 灰色小字，面板边缘极淡，几乎无描边）；按钮=Microsoft Store 白徽章 + 深色描边“Watch Guide”（约 8–10px 圆角，1px 描边）；脚注等宽小字“v2.16.2.0 | Windows 10+ | Install via WinGet”。 | 借鉴：Windows 用户的“精致工具”参照是**深色、低对比描边、等宽小字脚注**，不是 Apple 式亮边玻璃。拒绝：颗粒影像（与制图线稿冲突）。 | 开屏、首页 |
| S28 | https://linear.app/ | 产品·效率 | 实图（`refs\p-linear.png`） | 黑底；首屏两行粗体标题；下面是产品截图：深色侧栏，12–13px 小字，选项 pill（Overview / Activity / Signals / Issues）选中项是**稍亮的灰填充，无高光无折射**；一个浮层输入框略亮于背景，边缘 1px 极淡描边。 | 借鉴：高密度深色里“选中 = 亮一档灰填充”足够，说明导航指示不必玻璃化；浮层只靠亮度差 + 1px 描边。 | 导航指示、浮层 |
| S29 | https://culturedcode.com/things/ | 产品·任务 | 实图（`refs\p-things.png`） | 浅灰蓝底，居中大图标（有质感的立体渐变）+ 产品名 + 一段正文 + 蓝色文字链“Watch Introduction Video”，奖项徽章。界面一概不出镜。 | 借鉴：品牌靠一个图标和留白。拒绝：作为控件参考（没有可看的控件）。 | 开屏 |
| S30 | https://cleanshot.com/ | 产品·截图 | 实图（`refs\p-cleanshot.png`） | 白底带极淡蓝紫渐变；标题中一个词变蓝；主按钮蓝色实心圆角约 6px，次按钮白底描边；下面是圆角大卡片放产品演示。无玻璃。 | 借鉴：主/次按钮形态（实心 + 描边）比任何玻璃都更清晰。 | 按钮 |
| S31 | https://www.craft.do/ （中文站） | 产品·笔记（中文） | 实图（`refs\p-craft.png`） | 中文首屏：天空 + 撕纸拼贴背景，大标题“属于你的笔记、任务与灵感空间”（约 40–44px，字重偏细的黑体，行距约 1.15，标点“、”在行内贴字）；顶部导航是**白色半透明浮动胶囊 + 背景模糊**，文字 13–14px：产品、畅想、社区、价格、学习、下载、登录，右侧黑色实心胶囊“免费试用 Craft”。产品截图里文档卡片是淡彩色边框的白卡。 | 借鉴：中文大标题可以用细黑体 + 紧行距；浮动胶囊导航是网页里唯一“玻璃”的地方。拒绝：拼贴背景。 | 中文排印、导航 |
| S32 | https://rectangleapp.com/ | 产品·窗口管理器 | 实图（`refs\p-rectangle.png`） | 白底，居中图标（深灰 + 蓝），产品名为细体大字“Rectangle”，只有一个描边胶囊“DOWNLOAD”；下半部分深色条带推 Pro。完全是文字与图标。 | 借鉴：同类工具的气质是“工具、免费、安静”。 | 首页定位 |
| S33 | https://magnet.crowdcafe.com/ | 产品·窗口管理器 | 实图（`refs\p-magnet.png`） | 整屏纯蓝底，一台**白色线稿笔记本**，屏幕里三块平铺窗口（每块左上角三个小圆点），线宽约 2px，窗口之间无间隙；下面白色粗体句子 + 小字。 | 借鉴：同类产品用“线稿 + 单色底”讲排布——与舞台层线稿方向一致（交给 line-motion 研究）。 | 舞台层邻域 |
| S34 | https://manytricks.com/moom/ | 产品·窗口管理器 | 实图（`refs\p-moom.png`） | 浅色页，顶部横幅是大 Sur 彩色壁纸，其上一个 macOS 窗口展示 Moom 的 **Palette**：一张密集的区域网格（缩略窗口图标选择），左侧是树状设置列表，细灰线、10–11px 小字，勾选框标准样式；整页衬线标题“Moom”。 | 借鉴：窗口管理器的设置页可以“密”；它没有任何玻璃，但有**直观的区域缩略图**。 | 设置页密度 |
| S35 | https://learn.microsoft.com/en-us/windows/powertoys/fancyzones（取长截图 `refs\p-fz-tall.png`） | 产品·窗口管理器（Windows 同类） | 实图 | 拖动窗口时的区域覆盖：**饱和蓝半透明块**覆盖被命中区域，区域中央一个很大的细字数字“1/3”；设置截图是 Windows 11 Settings 样式：一行展开卡片（标题 + 12px 灰色说明，右侧“On”文字 + **蓝色强调色填充的开关、白旋钮**），子项缩进、勾选框、下拉框；卡片 4px 圆角 + 1px 细线。 | 借鉴：Windows 用户已习惯的设置行样式（标题/说明/右对齐开关）——我们的设置页至少要与之不冲突。拒绝：饱和蓝块（遮挡内容）。 | 设置页、舞台层 |
| S36 | https://teenage.engineering/products/ep-133 | 产品·硬件厂商站 | 实图（`refs\p-te.png`，**极弱**） | 页面几乎全是浅灰底小写等宽/无衬线导航词（products / store / latest / finder）和线稿式浅灰图标；渲染不完整。 | 仅作“全小写 + 线稿图标”旁证，不据此下结论。 | 舞台层邻域 |
| — | https://www.diabrowser.com/ | 产品·浏览器 | **渲染失败**（只出了一个蓝色 logo 和三条默认链接，JS 未执行） | — | 不计入有效来源。 | — |

### D. 开源玻璃实现候选（#110 已查 Liquid Glass UI / rdev / shuding，不重查）

| # | 原始链接 | 类别 | 查看方式 | 实际看到什么 | 借鉴 / 拒绝 + 理由 | 关联画面 |
|---|---|---|---|---|---|---|
| S37 | https://github.com/VII-Cae/hyalite--liquid-glass （MIT；README + LICENSE） | 开源·SVG | 文本（README，原始链接 raw.githubusercontent.com/…/README.md） | **不用 WebGL**：为元素的实际尺寸与圆角算一张“透镜图”（R/G=位移，B=边缘光），喂给 SVG `feDisplacementMap`，由 `backdrop-filter: url(#id)` 折射“元素背后的实时像素”。技巧：①圆角 SDF；②斯涅尔定律（n=1.5，四分之一圆斜面）；③**斜率封顶**（>1 就“折叠”，同一背景出现两次）；④Chromium 位移采样是最近邻 → 阶梯锯齿，所以把位移拆成两趟 + 中间只在斜面环上做 1px 模糊；⑤方向取“略大圆角”的法线，避免角上出现脊；⑥色散以“像素通道分离”计（默认 1.6px，=0 省两趟）；⑦边缘光/内阴影单独写成 CSS inset box-shadow（Safari/Firefox 也能用，且比滤镜画的线更脆）；⑧Chromium 渲染、WebKit/Firefox 回退为 CSS；⑨性能：“每个带 backdrop-filter 的元素都是独立渲染面，少量可以，几百个不行”，作者**未给数字**；位图在主线程逐像素生成，近似尺寸共享同一张图。 | 借鉴（最贴合）：**WebView2 就是 Chromium，这条路径不用 DOM 快照、不用 WebGL 上下文，直接折射真实 DOM**，位移图 + 边缘光拆开写的结构值得照抄思路。拒绝：直接依赖（单文件 JS，维护方为个人）；“折叠”默认开（2.7）不适合小控件。 | 滑块透镜、分段透镜 |
| S38 | https://github.com/cadmium228/RefractGL （MIT；README） | 开源·WebGL | 文本 | 一个 WebGL2 上下文一次 draw 画所有玻璃；`<canvas>` 放在元素内部，点击/焦点/无障碍都保留；背景源可以是 **`<canvas>` 自己画的画面**（正是我们“本页自绘”的情形）；20 个材质预设，包含 `iosTinted`、`visionos` 与 **Windows Acrylic / Mica**；`bevelCurve` 1=直倒角、2=圆弧、≥4=平心陡边；`forced-colors: active` 时**直接隐藏玻璃层**；`prefers-reduced-transparency` 与 `prefers-contrast: more` 下玻璃变“致密深色”；`reducedMotion` 直接应用值；“no automatic degradation”（不会自动降级，要显式调 renderScale）；README 里给了 GTX 1650 的单窗格 GPU 时间表（我没有逐项抄）。 | 借鉴：退化策略（forced-colors 隐藏、reduced-transparency/contrast 变致密）；`bevelCurve ≥4`（边缘陡、中心平）；“背景可以是自绘 canvas”。拒绝：直接依赖（35KB 新库，成熟度未知）。 | 退化规则 |
| S39 | https://github.com/TiHxdvt/liquid-glass-webgl （MIT；README，中文） | 开源·WebGL（中文文档） | 文本 | 单文件 WebGL2；圆角矩形解析 SDF；**方向场取“加宽圆角”的梯度**（消掉角部中轴折痕），而“倒像深度”用真实边缘 SDF（等深线与可见边缘同心）；Schlick 近似边缘光；色散；“玻色”：浅/深色分别按透过率样本标定；README 里“注意”条目提醒圆角变化时两种 SDF 不能混用。 | 借鉴：两套 SDF 分工（方向 vs 深度）的踩坑记录，与 S37 的“略大圆角法线”互相印证；浅深色分别标定透过率。 | 光学细节 |
| S40 | https://github.com/ybouane/liquidglass （README 写 MIT；GitHub 搜索元数据显示“无许可证文件”） | 开源·WebGL | 文本 | npm 包 `@ybouane/liquidglass`，WebGL 着色器给任意 HTML 元素加折射/模糊/色差/光照；有在线 Demo。 | 拒绝：许可证说法不一致（README=MIT、仓库=无 LICENSE），**不能直接借鉴代码**；仅知其存在。 | — |
| S41 | https://kube.io/blog/liquid-glass-css-svg | 开源·文章 | 文本 | 从斯涅尔定律推导：表面函数 `f(距边距离)`，法线=导数旋转 −90°；四条剖面：凸圆 `y=√(1−(1−x)²)`、**凸“超椭圆” `y=⁴√(1−(1−x)⁴)`**（“Apple 偏爱”：过渡更柔、边缘看起来更薄）、凹、lip；位移被限制在 −128…127 px（每通道 8 位）；高光=“简单的边缘光，强度随法线与固定光向夹角变化”（默认 −60°）；放大镜用**两张**位移图（边缘折射 + 放大）；结论：“只有 Chromium 把 SVG 滤镜当 backdrop-filter”“改形状/尺寸几乎都要重建位移图（只有动画 `<filter>` 的 scale 之类不用）”“Electron 等 Chromium 运行时可用”。 | 借鉴：超椭圆剖面；**动画 scale 便宜、改尺寸贵** → 透镜“按住变大”应预烘 2–3 档位移图或拉伸同一张图，而不是每帧重建。 | 透镜动画 |
| S42 | https://github.com/tauri-apps/window-vibrancy （README） | 开源·窗口材质 | 文本 | Windows 函数表：`apply_acrylic`——“Windows 10 v1903+ 与 Windows 11 build 22000 上，调整大小/拖动窗口性能差”；`apply_blur` 在 22621+ 同样差；`apply_mica` 仅 Windows 11、**无性能备注**。（README 表里没有 Mica Alt 的条目；Mica Alt 是否经 `DWMSBT_TABBEDWINDOW` 提供，我没有核实。） | 借鉴：它是 Tauri 生态里把窗口材质接入的现成途径；**Acrylic 档确有已知拖动/缩放性能问题**，应在设置里写明。 | 窗口底档位 |

### E. 中文界面排印

| # | 原始链接 | 类别 | 查看方式 | 实际看到什么 | 借鉴 / 拒绝 + 理由 | 关联画面 |
|---|---|---|---|---|---|---|
| S43 | https://support.microsoft.com/zh-CN/Windows/Experience/Personalization/personalize-your-colors-in-windows | 中文·Windows 官方 | 实图（`refs\z-mszh.png`） | 页面标题“在 Windows 中个性化设置颜色”用**细字重（Light）微软雅黑**，约 32px；正文 14px 雅黑 Regular，行高约 1.6；小节标题“摘要”“颜色模式”用 Light 20px 灰黑；加粗仅用于“浅色、深色、自定义”这类词；按钮“打开颜色设置”蓝色实心。数字与英文（Windows 11、Microsoft 365）与中文之间**没有额外空格**，由字体自然适配。 | 借鉴：标题用 Light/Regular 的大字号、强调用少量 Bold；与 S23 的“YaHei UI 无 Semibold”互相印证。 | 全部中文界面 |
| S44 | https://ant.design/docs/spec/font-cn | 中文·设计规范 | 实图（`refs\z-antfont.png`）+ 文本 | 字体族：`-apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, 'Helvetica Neue', Arial, 'Noto Sans', sans-serif, emoji…`（先系统字体）；“基于电脑显示器阅读距离 50cm 与最佳阅读角度 0.3°，主字体**从 12 升到 14**”；数字纵向对比用 `font-variant-numeric: tabular-nums`；字阶 10 档（具体数值与行高我没有取到，不写）。 | 借鉴：14px 为中文主字号、数字用等宽数字。 | 设置页数值、滑块读数 |
| S45 | https://hyperos.mi.com/font/zh/ | 中文·系统字体（小米 HyperOS / MiSans） | 实图（`refs\z-misans.png`）+ 文本 | 满屏多语言字样；“MiSans 全球字体，600+ 语言、10 万+字符、20+ 书写系统；以简约/清晰、人文/易读、统一的视觉风格为原则；HyperOS 系统默认字体；免费商用”。页面是字样展示，没有 UI 字阶规范。 | 借鉴：确认“中文界面 = 一套多语言统一字体”的产品方向。拒绝：我们不加载网络字体，仅用系统字体。 | 字体策略 |
| S46 | https://developer.huawei.com/consumer/cn/doc/design-guides/font-0000001828772081（HarmonyOS Sans） | 中文·系统字体 | **文本也未取到**（页面要求 JS，抓回空壳）；仅有一次搜索摘要（可变字体、光学尺寸版本、覆盖 105 种语言），无法核对 | — | 不计入有效来源；字号层级未核实。 | — |

有效来源 **44 条**（A 12、B 13、C 10、D 6、E 3；S36 为弱证据、Dia 与 S46 失败不计）。每类 ≥2。

---

## 二、用户库：做得最好的 3 个细节 / 不适合直接用的 3 个理由

**最好的 3 个细节**
1. **“静止安静，按住才变玻璃”**（S02 S03 S05 S11）。开关/滑块静止是不透明白胶囊，按住才胀成清玻璃透镜；这与 Apple HIG 的唯一例外条款（S13）一字对应。悬停还有“宽高用不同频率的欠阻尼弹簧，错相摆动像水滴”（S11 physics.ts）——这是整个库最像“液体”的一个细节，比色散、焦散都重要。
2. **旅行的透镜折射标签文字**（S05）。选中指示从旧选项脱出、变清玻璃、掠过途经标签并放大它们、落成扁平胶囊。折射对象是文字，完全不依赖背景，是“不能折射桌面”前提下最站得住的玻璃用法。
3. **把成本和规则写进了产品**（S01 S09 S12）。静止零渲染、屏外不画、有预算脚本与晚帧阈值；规则页明确“玻璃给控件、面板用普通元素、一屏一个主按钮”。作者自己劝人少用玻璃。

**不适合直接用的 3 个理由**
1. **使用方式与我们的体系冲突**：依赖 beta 的 UI SDK + Tailwind v4 + React；“逐字复制、不得改引擎”；源码里仍有颜色字面量（engine 1、Switch 3、RangeSlider 4、glass-card 6），违反我们“界面不写死颜色和字号”（AGENTS 规则 11）；#110 已有结论。
2. **渲染模型是“DOM 快照当纹理”，有盲区**：它自己列出看不到的东西——阴影、`::before/::after`、conic 渐变、mask、旋转、CSS filter（S09）。我们的舞台层线稿与窗口叠层（SVG + 变换）正在这些盲区边缘；而且每个玻璃控件持有 canvas + 共享 WebGL 上下文。
3. **设计取向是 Apple 的**：全胶囊、iOS 开关比例、Apple 蓝/红、38px 圆角；Windows 11 的骨架是 4/8px 圆角、Segoe UI Variable / 微软雅黑 UI、1px 描边、Rest/Hover/Pressed 高度 2/2/1（S19 S23 S24）。无障碍上我只在查过的文件里看到 reduced-motion，没有 forced-colors / reduced-transparency（S11，未查全部文件）。

---

## 三、“自写小引擎”需要借鉴哪几个技巧

两条路，**优先走 A**：

**A. SVG 位移图 + `backdrop-filter: url(#id)`（Chromium=WebView2 原生）**——S37 S41，我自己用 Edge 无头跑通了一个自写版（见 `sketch\lens-honest.html`，两轮迭代见下）。需要的技巧：
1. 圆角 SDF 生成 R/G 位移图，128=不动；
2. 斜面剖面用**超椭圆** `y=⁴√(1−(1−x)⁴)`（S41），边缘陡中心平；
3. **斜率封顶 ≤1**，否则折叠出重影（S37；我第一轮用 `^8` + scale 34 就在右端出现了折叠伪影）；
4. 最近邻采样的阶梯：大位移拆两趟并在斜面环上做 1px 模糊（S37）——小控件可以不做，只限制位移量；
5. 边缘光/内阴影写成 **CSS inset box-shadow**，不要画进滤镜（更脆、可随主题令牌换色）；
6. 色散只在“按住的大透镜”上开，且 ≤1px；小控件关；
7. 位移图缓存：近似尺寸共享；**动画只改 `scale`（出现/消失），不改尺寸**；尺寸变化预烘 2–3 档（S41）；
8. 只在运动时渲染——CSS 路径天然如此（无 rAF 循环）。

**B. WebGL2 单上下文（RefractGL / 用户库路线）**：只在需要真色散、焦散、多层边缘镜像时才值得；代价是 DOM 快照盲区与持续上下文。**不建议首期做。**

---

## 四、对我们的设计含义（可执行）

1. **做：玻璃只覆盖“控件的交互态 + 瞬时浮层”；不做：窗口背景、侧栏、设置行、普通卡片。** 因为 Apple HIG“Don’t use Liquid Glass in the content layer，例外是滑块/开关被激活时”（S13），用户库自己写“glass on controls, plain panels”（S09），微软说 Acrylic 只用于瞬时界面、大面积背景不要用（S17）。
2. **做：滑块拇指、开关旋钮、分段选择器的移动指示，静止 = 磨砂实心白/深灰胶囊，按下/拖动 = 清玻璃透镜。** 因为静止时控件下面没有值得弯折的东西（S03 实图；S09“flat empty panel reads as a grey pill”），Apple“resting state stays quiet”（S14）。
3. **做：给透镜“下面有东西可折”——滑块轨道刻度、填充条、分段标签文字、读数数字都必须是本页自绘 DOM。** 因为我们不采桌面，折射对象只可能是本页像素（S37 S41 + 我的草图）；不做“折射壁纸/其他窗口”的任何暗示。
4. **做：出现/消失用折射强度（`feDisplacementMap scale` 0→N）+ 轻微放大，不用纯 opacity 淡入；不滑动。** 因为 Apple“materialize by modulating the light bending”（S14）、用户库弹层“只淡入并围绕中心放大、从不滑动”（S08）、kube.io 说动画 scale 不触发位移图重建（S41）。
5. **做：窗口底四档 + 纯色（纯白/纯黑）作为“风格选项”，Mica 默认；不做：把它们叫成严格的“性能档位”。** 因为 Mica 只采样一次壁纸且无已知拖动性能问题，Acrylic“GPU-intensive”且 Tauri 常用封装在拖动/缩放时性能差（S16 S17 S42）；但**控件玻璃的成本**（每个 backdrop-filter 是独立渲染面，S37）与窗口底成本是两个独立维度。设置页应分两项：窗口材质（纯色/Mica/Mica Alt/Acrylic）与控件光学（简化 / 完整折射）。
6. **做：所有设计先在“纯色回退”下验收——Mica/Acrylic 在窗口失活、透明效果关、节电、高对比时一律变纯色（S16 S17）。** 托盘工具的设置窗大部分时间是失活的；没有按纯色回退设计过，就会常驻“灰、脏”。
7. **做：骨架用 Windows 11 几何（窗口/浮层 8px，按钮与列表 4px，描边 1px），只有玻璃对象（旋钮、拇指、选中指示、透镜）用全胶囊；不做：整套 Apple 全胶囊 + 38px 圆角。** 因为 S24 的圆角层级 + S35 PowerToys 设置行是用户天天看的 Windows 语汇；Apple 的“同心圆角”原则（S08：外圆角 = 内圆角 + 内边距）仍然适用于嵌套。
8. **做：中文字体栈 `Segoe UI Variable Text, Microsoft YaHei UI`，字阶用 12/16、14/20、18/24、20/28、28/36，最小 12px Regular；标题层级用字号与灰度，不依赖 600 字重。** 因为 YaHei UI 只有 Light/Regular/Bold（S23），写 600 会被映射到 Bold，层级变粗笨；Craft（S31）与微软中文页（S43）都是“大字号 + 细/常规字重”做标题。数字用 `tabular-nums`（S44），滑块读数不抖。
9. **做：按下/拖动态在 Windows 里选“胀大 + 阴影变深”还是“高度降低”要显式决定：玻璃对象胀大（用户库/Apple），非玻璃对象按 Fluent 的 Pressed=1 降低高度（S19）。** 因为两套逻辑冲突，混用会出现一个控件按下变大、旁边按钮按下变小。
10. **做：高对比（forced-colors）直接隐藏玻璃层，用系统色 + 2px 描边；透明效果关 / reduced-transparency / prefers-contrast:more 时把透镜换成致密不透明磨砂；减动时弹簧停、状态变化 150ms 交叉淡化。** 因为 RefractGL 就是这么做的（S38），用户库只覆盖了减动且减动时 150ms 淡化（S04 更新记录）。（WebView2 是否暴露 `prefers-reduced-transparency`：**未验证**，需要自己的设置项兜底。）
11. **做：开屏里玻璃只扮演“一枚透镜扫过品牌线稿/字标一次”，≤700ms，可被任意键/点击打断，且热键与托盘在开屏开始前已注册；不做：整屏彩波（Sweep）与 2 秒品牌片。** 因为 Sweep 自己就写着“takes the whole screen for two seconds”“Not for every link”（S10），Fluent 顶层转场建议快速淡入（S22），Raycast 的开屏是一句话 + 一个按钮（S26）。
12. **做：一屏同时在“折射中”的玻璃对象 ≤3 个，其余用静止磨砂；不做：整页常驻 8 个以上 backdrop-filter。** 因为“每个都是独立渲染面，几百个不行”且作者不给数字（S37），我们没有任何自测数据；上限 3 是**保守假设，待实测**。
13. **做：方案预览卡片若要做玻璃，只在浮在“舞台层自绘线稿”之上时做（折射线稿），其余设置/教学卡片用不透明 `Layer` 填充 + 1px 描边 + 卡片高度 8 的阴影。** 因为用户库自己说平底上的玻璃卡片“nothing to bend”（S06），微软内容层用低透明纯色（S16 S19）。
14. **做：验收用“预算 + 晚帧数”，不凭观感。** 因为 S12 的做法（手机档 CPU 6× 降速、晚帧>25ms 计数、预算超标退出码 1）可复刻；我们当前**没有实测**，不能写“流畅”。
15. **不做：色散与焦散作为默认。** 因为用户库自己 dispersion 默认只有 0.12，SVG 路径下色散要多两趟位移（S37 说 `dispersion:0` 少两趟），中文细字被色散会出现彩边（我的判断，未做对比实验）。

---

## 五、反方意见（用户思路可能不对或代价过高）

1. **“开关、按钮、滑块全部做液态玻璃”大概率是错的投入。** Apple 自己只允许滑块和开关在被激活时变玻璃（S13），用户库也建议“dense form 里只给关键按钮玻璃”（S04）。设置页 30 个控件里常态是静止的，全套玻璃只会让页面“发灰、发糊”，而且玻璃按钮之间间距 <6px 还会融成一团（S04）。**更好：静止全部用清晰的实体控件，玻璃只在被触碰的 1 个控件上出现。**
2. **“Mica / Mica Alt / Acrylic 作为高低性能档位”会误导。** Mica ≠ 便宜档的“低配”，它是官方推荐的基底（S16）；Acrylic 是官方“不要用于大面积窗口背景”的材质（S17），且 Tauri 封装在拖动/缩放时已知性能差（S42）。而真正耗 GPU 的是控件上的折射，不是窗口底。把四项叠成一个单选“性能档”，用户选了 Mica 以为省电，实际控件玻璃照样在吃。**更好：材质是风格、控件光学是性能，两项分开。**
3. **“玻璃要与桌面壁纸/其他窗口产生折射反光”在本项目里不可能且不应暗示。** 我们不采集桌面（公共条款），Mica 只取一次壁纸色调、Acrylic 的模糊由 DWM 合成页面读不到（S16 S17）。任何看起来在折射壁纸的效果都是假的，一旦用户换壁纸就露馅。**更好：把预算花在“折射本页自绘内容”的真实性上。**
4. **Apple 式全胶囊会让 Windows 用户觉得“像 macOS 移植版”。** S24 的 4/8px 与 S35 的 Windows 设置行是他们的肌肉记忆；Raycast Windows（S27）、Linear（S28）这种被认为“精致”的工具走的是深色 + 极淡描边 + 小字，而不是亮边玻璃。
5. **中文细节会吃掉玻璃的收益。** 玻璃上叠 12–14px 中文，微软雅黑 UI 没有 Semibold（S23）、笔画细；折射/色散一旦碰到文字（尤其按住时的透镜掠过标签）就会糊（我没有做对照实验，属判断）。需要在真机 125%/150% 缩放下实测。
6. **“开屏动画也玻璃化”的收益最低、风险最高。** 开屏每次启动都看，累计时间成本；用户库的 Sweep 都建议“不要用于每个链接”（S10）。

---

## 六、没查到 / 没看到的（诚实清单）

- 用户库所有**悬停、按下、拖动、焦点**的真实画面：静态无头渲染触发不了，只有文档 + 源码常量；Lens、Menu、Popover、Select、Toast、Accordion 等页面只读了文字，没有渲染实图（只渲染了 Switch / Slider / Button / Tabs / Card / Checkbox / Dialog 七页）。
- 没有任何视频、没有任何帧序列；**没有**一条“视频@mm:ss”来源。
- 产品类（S26–S36）只看到官网/文档首屏，**看不到设置页、开关与滑块的细节**；仅 PowerToys 文档（S35）里有 Windows 11 设置行截图。Dia 渲染失败，HarmonyOS Sans 官方页取不到，飞书桌面端公开规范没找到。
- Windows 11“设置/快速设置”的 ToggleSwitch 精确尺寸和动效毫秒值没有取到；Fluent 2 Motion 页只有原则，没有数值。
- WebView2 的 `backdrop-filter:url(#svg)` 我只在**本机 Edge 无头（`--disable-gpu`，软件光栅）**跑通；真实 GPU 路径、WebView2 运行时版本差异、125%/150% 缩放下的表现、实际帧耗时：**均未测**。
- 0kzh/glisse（用户库 changelog 里引用的 MIT 项目）的 GitHub API 返回为空，仓库是否仍存在、许可证是否如 changelog 所述：**未核实**。
- window-vibrancy 的 Mica Alt（TABBED）支持情况：**未核实**。
- Ant Design 字阶数值与行高：**未取到**，上文没有引用。

## 七、本轮自写草图的两轮迭代（证据）

`sketch\lens-honest.html`（颜色全在顶部 CSS 变量，无网络请求）；`sketch\lens-honest.png` 为第 2 轮，`sketch\lens-honest-r1.png` 为第 1 轮。

- **第 1 轮**（位移图 `(1−depth)^8`、scale 34、斜面宽 0.9r）：左缘蓝色填充条被漂亮地弯成“喇叭口”，但右缘出现“[”形折叠伪影（同一刻度重复）。原因判断：斜率>1，对应 S37 的“折叠”。
- **第 2 轮**（`^4`、scale 22、斜面宽 1.0r）：左缘弯折更柔，右缘折叠**明显减轻但没有完全消失**；中心 1:1 不变形，边缘 ~3–5px 被弯折。结论：手写位移图可行，但要达到 S37 的无伪影水平需要“斜率封顶 + 两趟拆分”，这就是自写引擎的真实工作量。
- 五个底（Mica / Mica Alt / Acrylic 近似 / 纯白 / 纯黑）上，静止胶囊都读得出来；纯黑底上投影基本无效，是靠 1px 亮边与内亮线分离的。
- 本机渲染没有做真机缩放与 GPU 验证，仅是“能成立”的证据，不是效果定稿。
