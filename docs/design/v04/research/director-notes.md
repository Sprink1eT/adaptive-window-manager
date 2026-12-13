# 审美总监亲看记录（跨领域，2026-12-13）

查看方式：`实图` = 我用无头 Edge（swiftshader 软件渲染）把公开网页本身渲染成 PNG 后逐张看过，文件在 `research\refs\`（仅本机研究证据，不进任何样片）；`文本` = 只读了文字。没有看任何视频本体，下表不含视频时间点。用户记忆里的宣传片没有找到，不做猜测。

| # | 原始链接 | 查看方式 | 实际看到什么 | 借鉴 / 拒绝 | 关联画面 |
| --- | --- | --- | --- | --- | --- |
| D1 | https://liquidglass.onemorethink.dev/docs/switch | 实图 `lg-switch.png` + 文本 `switch.md` | 静止时就是一个 iOS 式白色圆钮 + 蓝色轨道，几乎没有“玻璃”；文档写明“knob swells into a clear lens **while it crosses the track**”，`lensScale 1.55`、`refraction 26`、`knobBounce 0.3`，减动时直接跳。文档站自身用 1px 发丝线分栏，四角有圆形对位点 | **借鉴核心思想：玻璃是“运动中显形”的状态，不是静止装饰**。拒绝它的固定蓝 `#3291FF` 与 `color` 不接受 CSS 变量（违反令牌规则） | 设置页开关、首页“排布方式”开关 |
| D2 | https://liquidglass.onemorethink.dev/docs/slider | 实图 `lg-slider.png` + 文本 `slider.md` | 静止是白色小药丸拇指；按住后“opens into a wide lens”，折射轨道与填充，随速度挤压拉伸（`motionStretch 3`），松手弹回；数值像机械鼓一样滚动（GlassCounter） | **借鉴**：按住才开镜、速度形变、数字滚鼓。**改造**：我们给镜片下面放刻度尺，让它“有东西可折射” | 设置页滑块（动画速度、压暗强度） |
| D3 | https://liquidglass.onemorethink.dev/docs/tabs | 实图 `lg-tabs.png` + 文本 | 白色药丸选中块在灰色槽里；示例上方大号数字“52.1 km”，选中块在切换时“travels as a glass lens” | 借鉴：选中块移动时才是透镜；大数字 + 小控件的构图 | 方案切换胶囊、导航指示 |
| D4 | https://liquidglass.onemorethink.dev/docs/layout.md | 文本 | 关键规则：玻璃给控件，面板是普通元素；**“Over a flat, empty panel it reads as a grey pill”**（平涂底上透明玻璃只是一颗灰药丸）；行高 40/48；两颗玻璃按钮间距 < 6px 会融成一体，≥ 8px | **全盘采纳**“控件玻璃、面板不透明”；并据此得出：Mica/纯色底上玻璃控件必须自带可折射的刻度、文字或图形 | 全部界面层 |
| D5 | https://liquidglass.onemorethink.dev/docs/button | 实图 `lg-button.png` + 文本 | clear 与 tinted 两种；`pull`：按住拖向邻居会融合；Promise 期间按钮保持 pending | 借鉴 tinted 作为平涂底上的默认；拒绝融合拖拽（桌面工具里是噱头） | 首页主按钮 |
| D6 | https://liquidglass.onemorethink.dev/llms.txt | 文本 | 组件“一个动词一个”：press / travel / flow / drag / hold / slide / flip / tick / stretch / open / unfold / rise / arrive / turn | **借鉴命名法**：给我们每类控件定一个动词，动效只表达这个动词 | 控件动效规格 |
| D7 | https://teenage.engineering/products/ep-133 | 实图 `te-ep133.png` | 顶部导航每项配一个**单一线宽的线描小物件**（四叶花、盒子、方框、放大镜 + 电话拨盘）；超大空心描边字“K.O.II”；日文片假名用唯一的橙色 | **借鉴**：工具（尺、三角板、铅笔）只用一种线宽的几何线描，不做阴影材质；全场一个强调色；中英混排的克制 | 舞台工具造型、开屏字标 |
| D8 | https://linear.app | 实图 `linear-home.png` | 深色底，大标题两行，药丸按钮，下方是真实产品截图叠层 | 借鉴：首页以“真实产品画面”为主角，而不是插画；拒绝通篇暗黑营销感 | 首页构图 |
| D9 | https://vercel.com/geist/grid | 实图 `vercel-geist-grid.png` | 网格作为正式组件：发丝线、强调黄、无填充单元 | 借鉴：网格是“可度量的版面”，线要对齐像素；不做满屏密网格 | 舞台底网格、开屏 |
| D10 | https://www.raycast.com | 实图 `raycast-home.png` | 纯黑底，居中大字，一道斜向红蓝光痕粒子 | 拒绝：发光光痕与我们“大隐于市”冲突；借鉴下载区的等宽小字说明 | 无（反例） |
| D11 | https://www.ryojiikeda.com/project/datamatics/ | 实图 `ikeda-site.png` | 黑底白线；右上图：上方一排数据格到下方一排之间用**直线扇形连接**，只有一条红线、一条蓝线被单独标出；导航全用细线与小字 | **重要借鉴**：“旧位置 → 新位置”的**对应线**是追踪窗口最清楚的图形语言；一次只高亮一条 | 方向 C、定稿的追踪线 |
| D12 | https://en.wikipedia.org/wiki/Massimo_Vignelli | 文本（视口内未见地图图片） | 维基正文：1972 年纽约地铁图“为清晰牺牲地理准确”，45°/90° 线路 | 借鉴原则：示意图可以牺牲真实路径换清楚；用于方案预览缩略图 | 方案预览卡、方向 C |
| D13 | https://en.wikipedia.org/wiki/Light_table | 实图 `lighttable-wiki.png` | 正文：灯箱是均匀背光的半透明台面，用来审看底片、描图；配图是一张大灯箱桌，台面整片发白光，边上放着几个红色小物件（图注未说明是何物，我不推断为放大镜） | 借鉴为方向 B 的隐喻：背光台面让“窗口变成待审的底片”；放大镜是我自己的补充，非来源所示 | 借鉴为方向 B 的隐喻：灯箱 + 玻璃放大镜 | 方向 B |
| D14 | https://support.microsoft.com/en-us/windows/snap-your-windows-885a9b1e-a983-a3b1-16cd-c531795e6241 | 实图 `win-snap-ms.png` | Win11 Snap 浮出层：一组布局缩略图，每个是 2–4 个灰色区块，指针所在区块变深 | 借鉴：用户已熟悉“布局缩略图 = 方案”，我们的 Top-3 方案卡沿用这种读法，但标出窗口编号 | 方案预览卡 |
| D15 | https://developer.apple.com/design/human-interface-guidelines/materials | 文本（检索摘要） | Liquid Glass 是控件 / 导航的浮层，内容层用标准材质；App 背景建议用标准材质而非 Liquid Glass；滥用于自定义控件会分散注意 | 采纳：窗口底用 Mica / Mica Alt / Acrylic / 纯色，玻璃只在控件层 | 材质分层 |

## 我的结论（进入方向构思前）

1. **用户库的“好看”来自运动，不来自静止。** 静止的开关、滑块几乎是平的；显形发生在“拖、按、穿越”的 200–400 ms 里。所以我们的控件静止要非常干净，玻璃留给手指在动的那一刻。
2. **玻璃必须有东西可折射。** 我们不能折射桌面，而 Mica / 纯色底是平的，所以每个玻璃控件下面要有我们自己画的“刻度、数字、线”。这自然导向一个统一概念：**玻璃量具**。滑块是一把刻度尺，开关轨道刻着两档标记，方案胶囊下是三张小图。透镜放大的是刻度，这正好也是制图台的语言。
3. **追踪窗口靠“对应线 + 编号气泡”，不靠工具道具。** Ikeda 的对应线和工程图的零件序号气泡（引出线 + 圆圈编号）是同一件事：一眼看出谁到哪里去。
4. **工具（尺、铅笔）是一次性登场的演员，不是常驻家具。** TE 的线描说明它们可以极简到一种线宽；但每天几十次的排布里，它们只该在“完整演示”出现。
