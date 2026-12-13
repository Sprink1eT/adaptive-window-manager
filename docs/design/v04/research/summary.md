# 研究汇总（2026-12-13）

三份一手研究，本文只汇总结论和它们落到了定稿的哪个画面。逐条来源、查看方式与时间点见原文件：

| 研究 | 负责 | 原文件 | 来源数 | 看过的实图 / 视频 |
| --- | --- | --- | --- | --- |
| 跨领域艺术指导 | 审美总监（本人） | [director-notes.md](director-notes.md) | 15 | 13 张网页实图（`research\refs\`），无视频 |
| 液态玻璃控件与精致桌面产品 | 二级 v04-optics（Sonnet 5.5 high） | [../optics/research.md](../optics/research.md)、[control-matrix.md](../optics/control-matrix.md)、[verdict.md](../optics/verdict.md) | 44 | 约 20 张实图（`optics\refs\`），无视频；用户库的动态只读到文档与源码常量 |
| 抽象制图影像、窗口连续性 | 二级 v04-line-motion（Codex GPT-6.2 Sol high） | [../motion/research.md](../motion/research.md)、[principles.md](../motion/principles.md)、[alternatives.md](../motion/alternatives.md) | 38 | 8 条视频按时间点取帧（Studio Dumbar 4 条、FancyZones GIF、DOMUS、DEX 等），其余实图或文本 |

**没有找到用户记忆中的那部宣传片**，三份研究都没有假装找到。最接近“线先立起空间骨架、细节随后补全”这种质感的是 Blow Factory × I-AM 的 DOMUS 片段（motion #36，看过 00:00–00:05 的取帧），只借原则，不借画面。

## 十条结论，和它们在定稿里的位置

1. **用户库的玻璃是“运动中显形”。** 静止的开关、滑块几乎是平的白胶囊，拖动、穿越轨道时才鼓成透镜（我看过 switch / slider / tabs 的实图并读了参数，optics S02–S05 读了源码常量）。→ 定稿控件：静止磨砂白，按住 / 拖动 / 切换时透镜鼓起、按速度拉伸（`final/glass.js`）。
2. **平涂底上的透明玻璃只是一颗灰胶囊**（用户库 layout 规则原话，optics S09）。我们不采桌面、Mica 又是不透明的，所以每个玻璃控件下面必须有我们自己画的东西。→ 定稿概念“玻璃量具”：滑块是刻度尺，开关轨道刻着记号，分段选择器折射的是标签文字本身。
3. **玻璃只在控件层，内容层不透明**（Apple HIG Materials，optics S13；WWDC25 219 讲稿 S14；用户库自己的规则 S09）。→ 面板、设置行、卡片都是不透明面；每屏只留一个玻璃主按钮，其余按钮是实体描边（optics 矩阵“最容易做廉价的地方”）。
4. **Mica / Mica Alt / Acrylic 作为“性能档位”不成立。** 微软文档说 Mica 只采样一次壁纸，Acrylic 吃 GPU、不建议做大面积背景，而且三者在失活、透明效果关、节电时都会变纯色（optics S16、S17、S42）。→ 设置拆成“窗口背景”（纯白 / 纯黑 / Mica / Mica Alt / Acrylic）和“控件光学”（平面 / 轻玻璃 / 完整折射）两项，后者才是流畅度开关。
5. **网页里的真折射只能折射本页像素。** optics 用 SVG 位移滤镜跑通了一版透镜（`optics\sketch\lens-honest`），并发现手写位移图会出折叠伪影。→ 定稿走更稳的路线：镜片内放一份与轨道对齐的克隆再整体放大，镜体先铺不透明底，只看得到折射后的像（第 3 轮修掉了标签重影，见 decision.md）。
6. **制图感来自有语义的线宽与对齐，不来自道具本身**（ISO 128 / GB/T 4457 线型，motion #07–#09；绘图仪器教材 #10–#11）。→ 定稿每种线只表达一件事：发丝线 = 图纸，细实线 = 至多 3 条构造线，点线 = 原位，1.5px 虚线 = 预览，2px 实线 = 已执行，剖面线 = 内容受保护。
7. **追踪窗口靠固定编号 + 少量对应线**（FancyZones 索引 #15、GNOME / Mission Control 的类别与实例区分 #16、#18；我看过的 Ikeda datamatics 对应线 D11）。→ 会话编号全程不变；对应线只给主窗口和最容易串线的同应用两窗。
8. **日用要快**：每天几十次，视觉稳定上限 240 ms 起点（motion principles，WCAG 2.3.3 #28、Fluent timing #29）。→ 定稿日用：临界阻尼 ω=40 + 10 ms 错峰，按同一积分器计算最后一窗约 0.235 s 落定（**计算值，未真机测**）。
9. **工具只在教学里登场一次**（motion principles“是否登场工具”）。→ 丁字尺、三角板、铅笔只出现在完整演示的第一次构造里；取消后重开、换方案都不再出现。
10. **隐私窗从源头就没有内容**（Signal Screen Security #31、Android setRecentsScreenshotEnabled #32、SetWindowDisplayAffinity #34）。→ 数据层里隐私窗没有任何内容字段，舞台只画剖面线、盾牌、编号和名称；自检里有一条专门检查。

## 被否掉的方向性建议（来自研究，供用户知情）

- 用户库 Sweep 当开屏（optics S10：它自己写“占满屏 2 秒、不适合每个链接”）→ 否；开屏改为 0.8 s 透镜扫刻度、任意键跳过。
- 镜头推拉、透视（motion：日用会丢坐标；DEX #37 只借“抽象交回实物”一次）→ 否；固定机位，屏幕边就是参照物。
- 截图缩略图做幻影（motion“内容与隐私”表）→ 否；按应用类型画结构骨架，字只裁不缩。
