# 窗口最优尺寸：设计规范、排版学与主流网站实测

Dec 5, 2026 · @Yutian

## 结论速览

不存在一个对所有软件都最好的长宽比，黄金分割也没有可靠实证；好的窗口尺寸 = 想要的布局档位的最低断点 + 一点余量，再用该应用的饱和宽度封顶，高度按内容类型单独决定。官方规范和实测网站都支持这一点：所有大厂都用“按宽度分档”的断点体系，所有实测网站在某个宽度之后都不再增加有效内容，只加两侧留白。

- **宽度看断点，不看比例。** 断点集中在 600/640、768、840、1000–1024、1200、1280、1400–1440、1600 附近（单位：有效像素，100% 缩放下等于物理像素）。
- **饱和宽度是天然上限。** 文字/信息流/代码托管类网站在约 1200–1320 px 视口后饱和（微博约 1200、X 约 1265、GitHub 约 1312）；图片/视频网格类在 1728–2300 px 饱和（小红书 1728、B站首页约 2300）。
- **浏览器的通用档位**：1280 px 视口覆盖大多数文字类网站的饱和点；1440 px 让 B站首页和小红书都进入 5 列档；再宽只对视频播放页和图片网格有意义。
- **高度分三类**：滚动内容（信息流、文档、聊天）没有断点，高度按协调长宽比定：宽窗 16:10、窄窗竖向 1:√2、中间平滑过渡，终端 3:2（见“按协调长宽比定高度”一节）；固定内容（对话框、设置页）取“刚好没有竖向滚动条”的最小高度；视频页的高度和宽度是绑定的，按播放器 16:9 + 上下固定栏算出来。
- **对算法的含义**：探测不该“靠边缩边打分”，而应先扫宽找出断点和饱和点，再按应用类型选档位，最后按类型规则定高度。具体规则表和流程在文末。

## 官方设计规范

各大厂都没有给“最佳窗口比例”，给的都是按宽度分档的断点，加上每档该用几个窗格、几列栅格。微软和谷歌都明确说：按窗口尺寸而不是屏幕/设备来决定布局；谷歌还说宽度通常是唯一需要看的维度，因为纵向可以滚动。

&#91;embedded content: 各体系官方文档与 npm 源码（2026-12-05 读取）；HarmonyOS 的 xl 1440 来自一多断点文档，GridRow 默认只到 lg\]

| 体系 | 跨过断点时布局怎么变 | 内容宽度 / 窗口尺寸建议 |
| --- | --- | --- |
| [Windows 应用](https://learn.microsoft.com/en-us/windows/apps/design/layout/screen-sizes-and-breakpoints-for-responsive-design) | 小/中/大三档；NavigationView 默认在中档收成图标条、大档展开窗格。[响应式手段](https://learn.microsoft.com/en-us/windows/apps/design/layout/responsive-design)：重新定位、调整大小、重排、显示/隐藏、替换、重构 | 尺寸用 4 的倍数；无统一最大宽度 |
| [Material 3 / Android](https://developer.android.com/develop/adaptive-apps/guides/use-window-size-classes) | 紧凑、中等宽：一次一个窗格；扩展宽起：列表+详情并排。[规范布局](https://developer.android.com/develop/adaptive-apps/guides/canonical-layouts)：辅助窗格中等宽 50/50、扩展宽 70/30；信息流每列至少 180dp | 高度也分三档：紧凑 <480、中等 480–900、扩展 ≥900dp |
| [Apple HIG](https://developer.apple.com/design/human-interface-guidelines/windows) | 无数值断点（iPad 只有 compact/regular 两档）；“不要按设备类型决定布局” | 初始尺寸尽量少空白；窗口形状要贴合内容（Keynote 宽、Safari 高）；给每个窗口设最小和最大尺寸；超大时内容[水平居中](https://developer.apple.com/design/human-interface-guidelines/layout)；系统提供限制正文行宽的 readable 布局指南 |
| Fluent UI Web（v8） | 6 档，覆盖手机到 1920 桌面 | — |
| Ant Design / Arco / Bootstrap | 24 或 12 列栅格，按档改每块占几列 | Bootstrap 容器最大宽 540/720/960/1140/1320 |
| TDesign | 档位整体偏大，最高档面向 1880+ 大屏 | — |
| HarmonyOS 一多 | [栅格](https://gitcode.com/openharmony/docs/blob/master/zh-cn/application-dev/ui/arkts-layout-development-grid-layout.md)默认列数 xs 2 / sm 4 / md 8 / lg 12（API 20 起） | 与 Material 共用 600/840 两个分界 |
| GitHub Primer | 页面容器随档位封顶 | 容器 768/1012/1280；浮层宽 192–960 |
| Tailwind CSS 4 | 移动优先，按档追加样式 | 正文排版类限制约 65 字符行宽 |

对本项目最有用的三点：一是断点处布局会离散跳变（窗格数、栅格列数、导航形态），所以“好尺寸”应落在某一档的起点之上；二是几乎每个体系都有容器最大宽度，超过就只加留白；三是 Apple 直接把“初始尺寸少空白、形状贴合内容”写进了规范，和本项目目标一致。

## 排版学：行长、栅格与比例

正文栏宽有可靠依据，约 560–780 px（16 px 字号）；窗口整体比例没有。实测网站的正文栏正好落在这个区间：X 600、微博 642、GitHub README 838（含内边距）。

| 依据 | 建议 | 换算成像素（16 px 字号） |
| --- | --- | --- |
| Bringhurst《The Elements of Typographic Style》 | 西文每行 45–75 字符，66 字符最理想 | 约 360–600 px 纯文字 |
| [WCAG 1.4.8（AAA）](https://www.w3.org/WAI/WCAG22/Understanding/visual-presentation) | 每行不超过 80 字符，中日韩文不超过 40 字 | 中文 40 字 = 640 px |
| [中文排版规范（W3C clreq 讨论引用）](https://lists.w3.org/Archives/Public/public-i18n-archive/2023JulSep/0477.html) | 书籍正文每行约 17–40 字；不少于 10 字；横排不超过 48 字 | 中文 25–40 字 = 400–640 px |
| [Dyson 屏幕阅读综述](https://stu.westga.edu/~ssynan1/literacy/Dyson.pdf) | 屏幕上长行（到约 100 字符）读得更快；55 字符的理解率高于 100 字符（Dyson & Haselgrove 2001） | 速读可放宽到约 800 px，精读收在 600 px 左右 |

- **栅格**：Müller-Brockmann《Grid Systems in Graphic Design》奠定的模块化栅格，在网页上落成 12/24 列栅格加最大容器宽度（Bootstrap 1320、Primer 1280）。它决定的是“内容怎么分栏”，不是窗口比例。
- **间距单位**：微软要求尺寸取 4 的倍数，Material 用 4/8dp 网格。算法里宽度候选值也可以按 8 px 取整，避免半像素模糊。
- **黄金分割**：Fechner（1876）报告过对 1:1.618 矩形的偏好，但后来的复核（[Green 1995, Perception 24:937](https://www.yorku.ca/christo/papers/goldrev3.htm) 等）发现结果高度依赖实验方法，偏好不稳定。没有证据说明它对软件窗口或阅读效率更好，不建议作为规则。
- **真正有实证的比例**只来自内容本身：视频 16:9（或 4:3）、正文行长、卡片的固定宽高比。窗口比例应当由这些推出来，而不是反过来。

给算法的直接推论：文字类窗口的“内容宽”目标是一栏 600–780 px；再加上导航栏、侧栏等固定窗格，就是该应用的合理最小宽度。

## 主流网站实测

6 个站点、8 个页面全部呈现同一结构：几个离散档位 + 一个饱和宽度，没有“越宽越好”的页面。文字/信息流/代码类在 1200–1320 px 饱和，图片网格在 1728 px 左右，B站首页和视频播放页要到 2200 px 以上才饱和。

&#91;embedded content: 2026-12-05 在你电脑上的 Claude 内置浏览器（Chromium）实测：同源 iframe 或视口仿真逐档改宽，读 DOM 尺寸；X、微博为未登录页；YouTube 播放页饱和点由 2560 宽时的居中边距推算\]

| 页面 | 类型 | 推荐视口宽（紧凑 / 舒适） | 说明 |
| --- | --- | --- | --- |
| B站首页 | 视频网格 | 1120 / 1440 | 1440 刚进 5 列档，卡片最小、信息密度最高；更宽只是卡片放大 |
| 小红书发现页 | 图片瀑布流 | 1216 / 1440 | 规律是卡片宽超过约 251 px 就加一列 |
| YouTube 频道页 | 视频网格 | 1216 / 1440 | 1313 处左导航展开，反而挤回 2 列，是典型“断点之后先变差”的陷阱 |
| B站 / YouTube 播放页 | 视频播放 | 见“高度”一节 | 宽度和高度绑定，单看宽度没有意义 |
| X 个人页 | 文字信息流 | 720 / 1100 | 正文固定 600，右栏只是推荐和搜索 |
| 微博首页 | 文字信息流 | 900 / 1216 | 正文固定 642 |
| GitHub 仓库页 | 代码托管 | 1012 / 1312 | 容器 1280 封顶；代码文件页另算，长行代码受益于更宽 |

推荐值 = 档位起点 + 16 px 左右余量（防滚动条、缩放误差导致掉档）。通用结论：**未知网站默认 1280–1312 px 视口**，覆盖所有实测文字类站点的饱和点；**图片/视频网格站 1440 px**；超过 1728 px 只有视频播放页和 B站首页还在利用宽度。

换算到 Edge 窗口外框：外框宽 ≈ 视口宽 + 左右不可见边框（Win11 各约 7–8 px），外框高 ≈ 视口高 + 标签栏和地址栏（约 80–90 px，开收藏夹栏再加约 30 px）。精确值应在运行时测：用 DwmGetWindowAttribute 取可见外框，再取子窗口 Chrome\_RenderWidgetHostHWND 的客户区，两者相减就是浏览器外壳占用。

## 内容宽度曲线：按类型归纳

把 13 个网页和 2 个桌面应用的“有效内容宽度—窗口宽度”画在一起，只出现四种形状。窗口宽度带来的收益，就是曲线贴着对角线上升的那一段；曲线变平以后，多出来的宽度只是留白。

&#91;embedded content: 2026-12-05 在你电脑上的 Claude 内置浏览器实测（同源 iframe / 视口仿真，未登录）；微信、Antigravity 来自你同日运行 tier\_probe 的日志\]

| 类型 | 代表 | 横向滚动下限 | 封顶（饱和）窗口宽 | 算法取值 |
| --- | --- | --- | --- | --- |
| 固定版心：搜索、社区、文档 | 百度、掘金、MDN、微博、X、GitHub | 百度 1260、微博 872 | 1240–1450 | 封顶点；不超过 1312 |
| 宽版心阅读：百科、长文 | 维基百科、少数派 | 无 | 1600–1920（中间有平台） | 第一个平台起点：维基 1440、少数派 1280 |
| 网格/电商：随宽扩展 | 京东、淘宝、B站首页、小红书 | 京东 1164、B站 1100 | 1728 到超过 2560 | 不看封顶，看列数档位（如 5 列）起点 |
| 桌面应用：不封顶 | 微信、Antigravity | 微信约 752、Antigravity 双栏约 772 | 无，内容区随窗口线性拉伸 | 只看窗格档位下限 + 余量，高度按比例规则 |

两点推论：一是封顶点集中在 1240–1450，和 [StatCounter 2026 年 11 月数据](https://gs.statcounter.com/screen-resolution-stats/desktop/worldwide/)一致：桌面分辨率第一名是 1920×1080（32.2%），其次是 1536×864（8.9%，即 1920 屏 125% 缩放）和 1366×768（7.2%），网站版心必须能装进这些宽度。二是桌面应用没有饱和点，所以对它们“越窄越好，只要不掉档”是对的，这正是你这次探测把微信收到 768、Antigravity 收到 788 的原因。

## 权威研究补充

- **大屏和多屏的收益真实存在，但来自“同时看到更多窗口”，不是单个窗口变大。** 微软研究院 [Czerwinski 等 2003](https://microsoft.com/en-us/research/wp-content/uploads/2016/02/interact2003-productivitylargedisplays.pdf) 比较 15 英寸 1024×768 与 3072×768 宽屏，多任务完成时间从 127 s 降到 116 s，约 9% 的提升。
- **屏幕越多，单个窗口占满整屏的时间越少。** [Hutchings 等 2004](https://facstaff.elon.edu/dhutchings/papers/hutchings2004exploring.pdf) 记录了 40 名 Windows 用户：多屏用户直接点击窗口切换约 80%，单屏用户 65%；屏幕越多，整屏被一个窗口占用的比例越低。这支持本项目的方向：单窗口取够用的最小档位，把空间留给能力 B 的多窗口排布。
- **行长**：[Baymard](https://baymard.com/blog/line-length-readability) 建议正文每行 50–75 字符，引用 Emil Ruder 的 50–60 字符；与前文 Bringhurst、WCAG 的结论一致。
- **首屏**：NN/g 眼动数据显示 57% 的浏览时间在首屏（见“高度”一节）。

## 高度：影响因素与规则

高度几乎没有断点，宽度才有；高度取决于内容是不是在滚动。谷歌的说法最直接：大多数应用只看宽度分档即可，因为纵向可以滚动。唯一的例外是视频播放页，它的播放器同时受宽和高限制，高度必须和宽度一起算。

### 影响高度的因素

- **内容滚不滚动**：信息流、文档、聊天、代码是滚动内容，高度越大一屏看到越多，但没有跳变点；设置页、对话框、计算器是固定内容，存在“刚好放下”的最小高度，再高就是空白。
- **固定栏开销**：Win11 标题栏约 32 px；Edge 标签栏 + 地址栏约 80–90 px；应用自己的顶栏、底部输入框、终端状态行也要扣掉。2560×1440、任务栏在底部时，工作区高约 1392 px。
- **媒体的固定比例**：16:9 播放器、小红书 3:4 图片、竖屏视频 9:16。比例固定时，宽和高只能二选一作为约束，另一边是算出来的。
- **首屏**：[NN/g 2018 眼动数据](https://www.nngroup.com/articles/scrolling-and-attention/)（1920×1080 屏）显示 57% 的浏览时间落在首屏、74% 落在前两屏。所以第一屏能完整放下多少信息单元，比总高度更重要。
- **信息单元高度**：卡片一行（B站 224–307 px）、终端一行（约 19–20 px）、消息气泡。高度最好是“固定栏 + 整数个单元”，避免最后一行被切一半。
- **最小可用高度**：Material 把高度 <480dp 定为“紧凑”，此时应用开始隐藏顶栏；YouTube 播放器最小高度也设为 480。窗口视口不宜低于约 480–500 px。
- **多窗口叠放（能力 B）**：上下叠两个窗口时每个约 696 px 高，仍高于 480 的紧凑线，适合两个信息流或终端上下排列。

### 视频播放页：高度跟宽度绑定

两站都按“播放器高 ≤ 视口高 − 固定开销”来缩放播放器：B站固定开销 318 px（顶栏 + 标题区 + 播放器下方工具栏），YouTube 是 116 px（读自页面 CSS 变量：顶栏 56 + 间距 12 + 下方 48）。视口比这矮，播放器就跟着变小、两边留白；比这高，多出来的只是下方滚动内容。

| 视口宽 | B站播放器（宽×高） | B站刚好的视口高 | YouTube 播放器（16:9） | YouTube 刚好的视口高 |
| --- | --- | --- | --- | --- |
| 1200 | 723×407 | 725 | — | — |
| 1400 | 923×519 | 837 | 960×540 | 656 |
| 1600 | 1123×632 | 950 | 1105×622 | 738 |
| 1920 | 1382×777 | 1095 | 1337×752 | 868 |

B站播放页的理想视口比约 1.67–1.75，YouTube 约 2.1–2.2（右侧推荐栏更宽、下方开销更小）。换成 Edge 窗口高还要再加约 85 px。YouTube 1400/1600 两行的播放器宽来自宽度实测，高度按 16:9 推算；1920 行是 16:9 视频直接实测。

### 可落地的高度规则

1. **滚动型**（网页信息流、文档、IDE、聊天、终端）：默认取工作区全高，做成“整列”；紧凑模式下取视口 ≥ 900 px（Material 扩展高度档），并按信息单元取整。
2. **固定型**（设置、对话框、工具窗口）：从高往低扫，取“刚好没有竖向滚动条”的最小高度 + 8 px。
3. **视频播放页**：视口高 = 播放器高(视口宽) + 站点固定开销；未知视频站按 16:9 播放器 + 约 200 px 估算，再用探测校正。
4. **终端**（Claude Code / Codex）：至少 40 行，窗口高 = 行数 × 行高 + 标签栏和标题栏。
5. **下限**：任何类型的视口高不低于 480 px；上限为工作区高。

## 按协调长宽比定高度

高度不拉满屏幕，改为“探测出的宽度 ÷ 协调比例”：宽窗（≥ 1440）用 16:10，窄窗（≤ 800）用竖向 1:√2，中间平滑过渡；终端用 3:2；视频播放页仍用播放器绑定公式。这一节取代上一节和规则表里“工作区全高”的默认做法，全高保留为可选风格。

### 各比例的依据

| 比例 | 宽 ÷ 高 | 依据 | 适合 |
| --- | --- | --- | --- |
| 黄金比 | 1.618 | 偏好实证很弱：McManus（1980、2010）发现群体偏好很弱、个人偏好稳定但分成“近方形”和“细长”两派（[综述见 PMC4937063](https://pmc.ncbi.nlm.nih.gov/articles/PMC4937063)）；[Stieger & Swami 2015](https://iscience.uni-konstanz.de/2015/02/27/stieger-s-swami-v-2015-time-to-let-go-no-automatic-aesthetic-preference-for-the-golden-ratio-in-art-pictures-psychology-of-aesthetics-creativity-and-the-arts-9-91-100/) 未找到自动偏好 | 不单独用；16:10 与它只差 1% |
| 16:10 | 1.6 | VS Code 打开工作区时默认 1440×900（[源码](https://github.com/microsoft/vscode/blob/main/src/vs/platform/window/common/window.ts)）；比 16:9 多显示几行代码、多一段网页文字（[Tom's Hardware 对比](https://www.tomshardware.com/news/3-2-aspect-ratio-screens-best-for-productivity)） | 宽窗、多栏 IDE、网格网页 |
| 16:9 | 1.778 | 视频和电视标准；visionOS 默认窗口 1280×720 | 只用于视频本身，做窗口偏扁 |
| 3:2 | 1.5 | VS Code 空窗口默认 1200×800；同一对比里 3:2 比 16:9 多显示 7 行代码 | 终端、中等宽度窗口 |
| 4:3 | 1.333 | VS Code 辅助窗口 1024×768；[Electron 默认](https://www.electronjs.org/docs/latest/api/structures/base-window-options) 800×600；Chromium 在竖屏上把默认高度设为宽 × 3/4 | 对话框、小工具 |
| 1:√2 | 0.707 | ISO 216 纸张（A4）比例，对折后比例不变，是最熟悉的竖向阅读版心 | 竖向窄窗：聊天、单栏信息流、窄 IDE |
| 9:16 | 0.5625 | 手机竖屏 | 桌面上太细长，不建议 |

对照：浏览器厂商自己的默认是“半屏整列”。[Chromium 源码](https://github.com/chromium/chromium/blob/main/chrome/browser/ui/window_sizer/window_sizer.cc)在 16:9/16:10 宽屏上默认宽 = 工作区一半 − 15、高 = 工作区高 − 20，在你的 2K 屏上约 1265×1372。所以全高也是成熟做法，适合作为可选风格。Windows Terminal 默认 120 列 × 30 行（[文档](https://learn.microsoft.com/en-us/windows/terminal/customize-settings/startup)），约 1.9:1，对 Claude Code 这类 TUI 偏矮。

### 规则

```latex
r(W)=\begin{cases}0.707 & W\le 800\\ 0.707+\dfrac{W-800}{640}\times 0.893 & 800<W<1440\\ 1.6 & W\ge 1440\end{cases}\qquad H=\operatorname{clamp}\big(\operatorname{round}_8(W/r(W)),\;600,\;H_{\text{工作区}}\big)
```

&#91;embedded content: 规则参数见上方公式；宽度来自 2026-12-05 你在本机跑的 tier\_probe 结果\]

1. **通用**：按上式算高度。窄窗得到竖向版心，宽窗得到 16:10，中间不会出现高度跳变；所有结果落在约 900–1130 px，不贴任务栏。
2. **终端**：H = W ÷ 1.5，再检查至少 40 行，不够就加高。
3. **视频播放页**：继续用播放器绑定公式。B站的结果换算成窗口恰好约 1.55–1.6，和 16:10 一致。
4. **固定内容**：取最小无竖向滚动高度，不套比例。
5. **吸附（可选）**：结果与工作区 2/3（928）或 1/2（696）相差 3% 以内就吸过去，方便能力 B 上下拼排。
6. **风格开关**：协调比例（默认）/ 整列全高 / 自定义比例。黄金比就是把 1.6 换成 1.618，差别不到 10 px。

## 给算法的规则表

每类应用先定“要保住的布局”，宽度取该布局档位的起点 + 16 px，不超过饱和上限；高度按上一节的类型规则。数值是 2560×1440、100% 缩放下的视口/客户区像素；标“估算”的是按排版规则推出、未在你的电脑上实测的，应以新探测的结果为准。

| 应用 / 站点类型 | 要保住的布局 | 宽度（紧凑 / 默认） | 饱和上限 | 高度规则 |
| --- | --- | --- | --- | --- |
| 浏览器：文字信息流（X、微博、新闻） | 正文栏 + 一侧栏 | 900 / 1216 | 约 1312 | 工作区全高 |
| 浏览器：图片/视频网格（B站首页、小红书、YouTube 列表页） | 目标列数（默认 5 列） | 1216 / 1440 | 1728（小红书）、约 2260（B站） | 工作区全高 |
| 浏览器：视频播放页（B站、YouTube） | 播放器 + 推荐栏 | 1400 / 1600 | 约 2230–2310 | 按播放器绑定表；B站 1600 宽配 950 高，YouTube 1600 宽配 738 高 |
| 浏览器：代码托管、文档站（GitHub） | 主内容 + 侧栏 | 1012 / 1312 | 约 1312；代码文件页可到 1400+ | 工作区全高 |
| 浏览器：未知网站 | 不丢栏 | 1024 / 1280 | 1312（超过需探测证明有新增内容） | 工作区全高 |
| 终端（Claude Code、Codex） | 不折行、TUI 不错位 | 100 列 / 120 列（约 1240 px，按 10 px 字宽） | 约 160 列，再宽 TUI 不受益 | 至少 40 行 |
| IDE（Antigravity） | 编辑区 + 文件树 + Agent 面板 | 估算 1200（两栏）/ 1600（三栏） | 估算 1920 | 工作区全高 |
| 聊天（微信） | 图标栏 + 会话列表 + 聊天区 | 估算 800 / 1000 | 估算 1200 | 全高或 ≥ 700 |
| AI 桌面应用（Claude 桌面版） | 侧栏 + 对话栏（正文 600–780）+ 产物面板 | 估算 1100（两栏）/ 1600（三栏） | 估算 1920 | 工作区全高 |
| 固定内容（设置、对话框、工具窗） | 内容不被裁切 | 最小无横向滚动宽度 + 8 | 同左 | 最小无竖向滚动高度 + 8 |

三条贯穿所有类型的约束：不允许出现横向滚动条；不允许比用户起始布局少一个窗格或一列（呼应你定的“多栏不许塌缩”硬约束）；宽高都按 8 px 取整。

## 建议的新探测流程

把“靠边缩边打分”换成“先测结构，再查规则”：扫宽找出布局签名的跳变点和饱和点，再按类型选档。面积惩罚只在同一档位内部起作用（取档位起点），不再跨档比较。

1. **识别类型**：进程名 + 窗口类 + 标题；Edge 再按域名（标题里的站名，或 UIA 读地址栏）；分不出时再问 VLM。已知站点直接用内置预设（本文实测表），跳过第 3–4 步。
2. **记录起点签名 S0**：在用户当前尺寸上取布局签名。
   - 栏数：UIA 一级 Pane / Group / Document 的个数和横向位置。
   - 列数：截图的竖向投影，数内容列之间的空隙。
   - 内容宽：非背景像素的左右边界。
   - 有没有横向滚动条。
   - 浏览器的测量区域只取 Chrome\_RenderWidgetHostHWND（网页视口），不含标签栏。
3. **扫宽找断点**：高度固定为工作区高，宽度按候选阶梯从宽往窄走：2304、1920、1728、1600、1440、1366、1280、1216、1100、1024、960、840、768、640（视口宽，换算成窗口宽）。每步取签名，签名变化的地方二分到 8 px。约 14 步 + 每个断点 3–4 步，按每步 0.4–1 s 估计一次 10–20 s，只在首次做。
4. **找饱和点**：在签名不变的区间里看内容宽是否跟着窗口宽变。内容宽不变、只有两侧留白在长，就是已饱和；饱和点 = 内容宽刚停止增长的窗口宽。
5. **选档位**：目标签名默认等于 S0（不降级用户当前布局），用户也可按应用设目标（如 B站首页要 5 列）。宽度 = 该档起点 + 16 px，夹在“类型最小宽”和“饱和点”之间。
6. **定高度**：按类型规则。滚动型取全高（紧凑模式 900）；固定型从高往低二分到“刚好没有竖向滚动条”；视频页按绑定公式；终端按行数。
7. **验证并缓存**：应用尺寸后再取一次签名，必须等于目标签名且没有横向滚动。缓存键 = 进程 + 窗口类 +（Edge）域名 +（终端）标题规则；把整张断点表和饱和点一起存下，之后切换档位不用再扫。

两个可选增强：一是做一个只读的 Edge 扩展，直接读网页的 CSS 媒体查询得到断点（我实测 B站就是这样拿到的：1100、1140、1300、1367、1400、1560、1701、2060、2200），网页类可以不试探；二是加一个热键，在相邻档位之间切换（例如 4 列 ↔ 5 列）。

## 局限与待验证

- 网站实测在 Claude 内置浏览器（Chromium 内核，与 Edge 相同）里完成；X、微博、小红书、YouTube 都是未登录状态，登录后侧栏和推荐模块可能让断点前后移动几十像素。
- 微博右栏出现点只知道在 1100–1200 之间，X 右栏出现点只知道在 1000–1078 之间，没有二分。
- YouTube 播放页的饱和点由 2560 宽时的居中边距推算；YouTube 首页未登录时不出卡片，没测到。
- 桌面应用（Claude 桌面版、Antigravity、微信、Windows Terminal）没有在你的电脑上拉窗口实测，规则表里标了“估算”。为了不动你正在用的窗口，这部分建议直接用新探测流程第 3 步去扫。
- Edge 外壳高度（约 80–90 px）和边框宽度是经验值，需要运行时按“窗口外框 − 网页视口”实测。

## 来源

- [Microsoft：Screen sizes and breakpoints](https://learn.microsoft.com/en-us/windows/apps/design/layout/screen-sizes-and-breakpoints-for-responsive-design) · [Responsive design techniques](https://learn.microsoft.com/en-us/windows/apps/design/layout/responsive-design)
- [Android：Use window size classes](https://developer.android.com/develop/adaptive-apps/guides/use-window-size-classes) · [Canonical layouts](https://developer.android.com/develop/adaptive-apps/guides/canonical-layouts)
- [Apple HIG：Windows](https://developer.apple.com/design/human-interface-guidelines/windows) · [Layout](https://developer.apple.com/design/human-interface-guidelines/layout)
- [OpenHarmony：栅格布局 GridRow/GridCol](https://gitcode.com/openharmony/docs/blob/master/zh-cn/application-dev/ui/arkts-layout-development-grid-layout.md)
- npm 源码（2026-12-05 下载读取）：antd 6.7.2、@arco-design/web-react 2.66.19、tdesign-react 1.19.0、@primer/primitives 11.10.0、bootstrap 5.3.9、tailwindcss 4.3.5、@fluentui/react（v8）
- [W3C WCAG 2.2 SC 1.4.8 Visual Presentation](https://www.w3.org/WAI/WCAG22/Understanding/visual-presentation)
- [W3C clreq：Best line length 讨论](https://lists.w3.org/Archives/Public/public-i18n-archive/2023JulSep/0477.html)
- [Dyson：屏幕阅读的版式研究综述](https://stu.westga.edu/~ssynan1/literacy/Dyson.pdf)
- [Green 1995：All That Glitters（黄金分割偏好研究综述）](https://www.yorku.ca/christo/papers/goldrev3.htm)
- [NN/g：Scrolling and Attention](https://www.nngroup.com/articles/scrolling-and-attention/)
- 网站实测：bilibili.com、youtube.com、x.com、weibo.com、xiaohongshu.com、github.com，2026-12-05
