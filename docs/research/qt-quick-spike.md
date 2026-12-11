# Qt Quick / QML 技术预研报告（任务 70）

2026-12-11 · 原型在 `scripts/spikes/qtquick/`，任务书见 [70-qtquick-spike.md](../tasks/70-qtquick-spike.md)。本文所有数字都来自本机实测，做不到的项写“未验证”。

> 方向修正（主管，2026-12-11）：取消“额度面板”样例，改为 A 界面层样例（设置页“排布动画”分区）+ B 舞台层压力测试（全屏制图动画，Qt Quick 对比 QPainter）。本报告按修正后的口径写。

## 0. 结论（先看这里）

| 问题 | 结论 |
| --- | --- |
| 舞台层选 Qt Quick 还是 QPainter | **推荐 Qt Quick**，但要处理好冷启动：同一段动画（2560×1440、4000 字符），Qt Quick CPU 约 25 %（单核），QPainter 约 58 %；Qt Quick 对 DWM 合成节奏几乎无影响，QPainter 的全屏分层窗口使 DWM 帧间隔 p95 从 5.3 ms 升到 6.8 ms。代价是创建到首帧约 300 ms（QPainter 约 46 ms），需要常驻预热引擎或让开场先淡入。两者在本机都稳过 60 fps 预算，**QPainter 在这台 RTX 4080 机器上是“够用但吃 CPU”**，弱机器上风险更大。 |
| 界面层是否值得上 Qt Quick | **暂不迁移**（保持 Widgets + QPainter + 同样的 DWM 材质）。Fluent 控件能直接用，QML 复刻一屏也顺利，但收益只是“控件更原生”，换来的是第二套 UI 栈和约 +9 % 包体；材质（Acrylic）问题与是否 Qt Quick 无关。等舞台层落地、Qt Quick 已在进程里之后，再评估设置页要不要迁。 |
| 总建议 | **部分采用**：舞台层（全屏动画浮层）用 Qt Quick，界面层继续 Widgets。包体增量按裁剪后的 +8.7 %（+11.2 MB）预算；不裁剪的话 +97 %（+124 MB），**必须在 spec 里裁**。 |

## 1. 测试环境

- 机器：RTX 4080 Laptop（驱动 621.47），2560×1440，显示器刷新 164.958 Hz，系统缩放 100 %。
- Windows 11 内部版本 **26300**（比较新的预览版，见 §4 的材质发现）；PySide6 **6.12.1**（Qt 6.12.1）；Python 3.12.14。
- 渲染后端：默认 Direct3D 11；用 `QSG_RHI_BACKEND=opengl` 对比 OpenGL；`QT_QUICK_BACKEND=software` 测软件渲染兜底。
- 所有性能测量在用户日常桌面（Orca、浏览器等同时开着）下进行，数字含这些背景噪声；每个关键场景重复 3 次。

## 2. 界面层样例（问题 1、2、5）

内容：自绘无边框标题栏（最小化 / 关闭）、胶囊分段控件“关闭 / 简洁网格 / 制图拟物”（弹簧滑块）、速度档“快速 / 适中 / 华丽”、三个开关行、1 px 描边大圆角卡片、“写入 Python”按钮。颜色字号全部来自 `SpikeUi/Tokens.qml` 单例（舞台层线稿颜色也在里面），其他 QML 无颜色/字号字面量。

- **Fluent 控件**：PySide6 6.12.1 自带 `FluentWinUI3` 样式，`QQuickStyle.setStyle("FluentWinUI3")` 即可直接用 `Switch`（开关行用的就是它，没有自绘），配合 `styleHints().setColorScheme(Dark)` 得到深色配色。**没有分段控件**，胶囊分段控件仍是自绘（63 行 QML）。Fluent 样式缺的控件会回退到 Fusion，所以打包必须带上 Fusion 样式。
- **共存**：同一进程里 `QApplication` + `QQmlApplicationEngine` + 一个 Widgets 伙伴窗口并存，无异常（`--with-widget`）。
- **Python ↔ QML**：`QObject` 暴露为 context property，属性/信号/槽均可用；点击“写入 Python”后日志 `[spike] clicked: N`，QML 里“Python 计数 N”同步更新。
- **退出顺序坑**：Python 先回收桥对象再销毁引擎，会刷出 4 条 `Cannot read property ... of null` 警告；用 `shiboken6.delete(engine)` 先析构引擎即可（见 `SpikeApp.shutdown`）。

## 3. 验收用例

| # | 结果 |
| --- | --- |
| 1 | [x] `uv run python scripts/spikes/qtquick/main.py` 弹出无边框圆角窗口；控制台 QML 警告 0 条（修掉退出顺序问题后）。 |
| 2 | [x] 三种材质（脚本切换 + 桌面截图）无黑底、无圆角漏底、无白边。[ ] 按键 1/2/3 路径**未人工按键验证**（`_KeyFilter` 已实现，截图流程走的是同一个 `set_material`）。失焦：一次 `active=False` 的 Mica Alt 截图与激活时颜色一致，未做更细的失焦对比。 |
| 3 | [x] `measure.py` 输出 JSON，场景 `idle / slider / drag / spring / stage-qquick / stage-qpainter`，见 §5、§6。idle 场景 `frames=0`（见下）。 |
| 4 | [x] 通过 UIA `Invoke` 点击后 Python 日志 `clicked: 1`，且 UIA 里文本变为“Python 计数 1”（`uia_check.py`）。 |
| 5 | [x] 体积表见 §7。 |
| 6 | [x] UIA 实测见 §8：`Accessible.name` 可见。 |

## 4. Acrylic + QQuickWindow 共存（问题 1）

做法：`Qt.FramelessWindowHint`、`color: "transparent"`、`QQuickWindow.setDefaultAlphaBuffer(True)`；`backdrop.py` 用 ctypes 设 `DWMWA_SYSTEMBACKDROP_TYPE`（Acrylic=3 / Mica=2 / Mica Alt=4）、`DwmExtendFrameIntoClientArea(-1)`、`DWMWA_WINDOW_CORNER_PREFERENCE=2`、`DWMWA_BORDER_COLOR=NONE`、暗色标题栏属性。

- 无边框 + 透明清屏 + 圆角在 D3D11 与 OpenGL 后端下都正常，**没有黑底、白边、圆角漏底**；DWM 圆角与 QML 卡片 12 px 圆角贴合，窗口外有系统阴影。
- 拖动（见 §5.3）：材质对拖动几乎无影响。
- DPI：本机系统缩放 100 %，实测通过。**150 % 用 `QT_SCREEN_SCALE_FACTORS=1.5` 模拟**（Qt 层缩放，不是系统缩放，不改动用户的显示设置），圆角与材质正常；真正的系统 150 % 与混合 DPI 多屏**未验证**。
- **重要发现：这台机器（build 26300）上 `DWMSBT_TRANSIENTWINDOW`（Acrylic）没有可见的模糊/透色。** 在面板正后方放红黄绿蓝白竖条的测试窗口，用桌面截图与 Windows Graphics Capture 两种方式取像，Acrylic 区域是均匀的 `(51,51,53)`，不随背后颜色变化；Mica 为均匀 `(25,25,27)`（Mica 本来取壁纸，符合预期）。同一窗口改走旧路径 `SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND)` 则能看到明显的模糊与透色。试过不延伸边框、`Qt.Tool` 标志，均无变化。**这是 DWM / 系统版本行为，与 Qt Quick 还是 Widgets 无关**（`effects.py` 的 Mica 同理）；需要在稳定版 Win11（如 24H2 正式版）上复核，才能决定产品用哪条路径。
- Windows 10 回退路径：`--legacy` 在 Win11 上**演练**了 Accent 路径（含 `SetWindowRgn` 裁圆角，边缘无抗锯齿），可正常显示与测量；**真正的 Win10 机器未验证**。

## 5. 界面层性能（问题 3，原“额度面板”场景改为设置页样例）

刷新率 165 Hz，所以 6.06 ms 是一帧；60 fps 预算是 16.7 ms。`dropped` 指间隔 > 1.5 × 刷新周期（9.1 ms）的次数，`over_60fps_budget` 指间隔 > 25 ms 的次数。

### 5.1 D3D11（10 s / 场景）

| 场景 | frames | p50 ms | p95 ms | p99 ms | dropped | 60 fps 预算超出 | CPU % | GPU % |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| idle | **0** | — | — | — | 0 | 0 | 0.6 | 0.0 |
| slider（每 0.5 s 切一次） | 1566 | 6.06 | 6.46 | 6.60 | 0 | 0 | 7.7 | 0.6 |
| spring（持续弹簧） | 1649 | 6.07 | 6.42 | 6.60 | 0 | 0 | 10.2 | 0.6 |
| drag（SetWindowPos 逐帧 + 持续动画） | 1531 | 4.47 | 9.64 | 9.99 | 126 | 0 | 14.7 | 0.6 |

### 5.2 OpenGL

| 场景 | frames | p50 ms | p95 ms | p99 ms | dropped | CPU % |
| --- | --- | --- | --- | --- | --- | --- |
| idle | 0 | — | — | — | 0 | 0.2 |
| slider | 1568 | 6.06 | 6.38 | 6.56 | 0 | 9.1 |
| spring | 1649 | 6.06 | 6.36 | 6.66 | 2 | 10.0 |
| drag | 1533 | 5.24 | 9.14 | 9.99 | 85 | 22.3 |

### 5.3 拖动与材质

单纯移动窗口**不会触发 Qt Quick 重绘**（`frames=0`，由 DWM 合成），所以拖动场景同时开持续弹簧动画作最坏情况；另用 `SetWindowPos + DwmFlush` 的返回间隔衡量合成节奏（`move_p95_ms`）：

| 材质 | move p95 ms |
| --- | --- |
| Acrylic（系统 backdrop） | 5.86 |
| 无材质 | 5.70 |
| Mica | 5.79 |
| 旧 Accent Acrylic（`--legacy`） | 5.70 |

材质对拖动节奏的影响在噪声内。拖动场景的 `dropped` 看起来多，是因为拖动期间帧间隔在 ~4 ms 与 ~9.6 ms 间交替，平均仍 > 150 fps，最大 ~10 ms，离 16.7 ms 预算很远。

### 5.4 静止时渲染循环

idle 场景（对真实鼠标透明，避免光标划过触发悬停重绘）：预热 1 s 后 10 s 内 `frames=0`，CPU 0.2–0.6 %。**渲染循环确实停下**。一个坑：应用或切换材质之后会有约 1 s 的稳定帧，所以测量前预热 1 s；另外鼠标悬停在带 `hoverEnabled` 的控件上也会触发重绘，这是预期。

## 6. 舞台层压力测试（B，决定选型）

### 6.1 实现

同一条时间轴（6 s）：网格逐条绘入（80 px 一格，33+19 条）→ 丁字尺从上边滑入对齐 → 铅笔逐边描出左 1/3 目标矩形（轻微抖动）→ 字符海（2000–5000 个小字符，约 1 s 内涌出、飘移、渐隐）→ 幻影落入 → 工具撤出整体淡出。动画结束后渲染必须停。

- ① **Qt Quick**（`Stage.qml` + `stage_qquick.py`）：`Window` 全屏，标志 `Tool | Frameless | StaysOnTop | TransparentForInput | DoesNotAcceptFocus`；所有元素用一个时间 `t` 的声明式绑定驱动；网格/尺/笔是 `Rectangle`；字符海是 `ParticleSystem + ImageParticle`（字符图集做精灵，字符持续轮换像字符海闪烁）。
- ② **QPainter**（`stage_qpainter.py`）：`QWidget`，窗口标志与 `overlay.py` 一致（穿透、不抢焦点），`WA_TranslucentBackground`，`QTimer` 按刷新率驱动 `update()`，`paintEvent` 里画网格、尺、笔、幻影，字符海逐字 `drawPixmap`。结束后停表。

两个实现遇到的坑（也是评估依据）：

- Qt Quick：`ImageParticle` 上限 16383 个粒子，ParticleSystem 按 `emitRate × 寿命` **预估**数量，超了就整个不显示（只在控制台报一条 warning）；要给 `Emitter` 设 `maximumEmitted`。`Sprite.randomStart` 不会让每个粒子选不同字符，改用持续轮换。
- QPainter：**PySide6 的 `drawPixmapFragments` 只接受单个 `PixmapFragment`，无法批量传列表**，等于用不了 Qt 的批量绘制，只能 4000 次 `drawPixmap`（Python→C++ 调用）；逐粒子渐隐要逐次 `setOpacity`，更贵，所以 QPainter 版字符海是**整体渐隐**（视觉上比 Qt Quick 版少一层细节，已是对它有利的简化）。

### 6.2 结果（4000 字符，D3D11，每种实现各 3 次）

| 指标 | Qt Quick（3 次） | QPainter（3 次） | 基线（无浮层） |
| --- | --- | --- | --- |
| 帧数（≈6 s 动画） | 993 / 993 / 993 | 904 / 917 / 919 | — |
| 帧间隔 p50 ms | 6.06 / 4.96 / 5.06 | 6.16 / 6.11 / 6.11 | — |
| 帧间隔 p95 ms | 7.71 / 8.62 / 8.88 | 10.49 / 10.09 / 9.87 | — |
| 帧间隔 p99 ms | 8.65 / 9.63 / 10.63 | 15.28 / 15.13 / 15.09 | — |
| 掉帧（> 9.1 ms） | 9 / 17 / 35 | 77 / 61 / 67 | — |
| 60 fps 预算超出（> 25 ms） | 0 / 0 / 0 | 0 / 0 / 0 | — |
| 进程 CPU %（单核=100） | 25.6 / 18.8 / 25.5 | 57.5 / 57.8 / 58.0 | — |
| GPU %（本进程，typeperf） | 1.3 | 无采样（≈0，走 CPU 光栅） | — |
| **创建→首帧 ms**（接近冷启动） | **307 / 297 / 340** | **46 / 49 / 47** | — |
| 动画结束后 0.3 s 起的帧数 | **0** | **0** | — |
| DWM 合成间隔 p50 / p95 / p99 ms | 4.14–4.20 / 5.37–5.52 / 5.87–5.97 | 4.23–4.25 / 6.71–6.92 / 7.46–7.72 | 4.28 / 5.29 / 5.85 |
| 点击穿透 / 不抢焦点 | 是 / 是 | 是 / 是 | — |

QPainter 帧间隔取每次 `paintEvent` 开始时刻（含上一帧 `UpdateLayeredWindow` 提交耗时）；Qt Quick 取 `frameSwapped`。两者口径不同但都包含提交成本。

### 6.3 不同字符数、后端

| 配置 | p50 | p95 | p99 | CPU % | 首帧 ms |
| --- | --- | --- | --- | --- | --- |
| Qt Quick 2000 字符 | 4.80 | 8.69 | 9.03 | 7.2 | 304 |
| QPainter 2000 字符 | 6.09 | 12.13 | 15.32 | 51.8 | 37 |
| Qt Quick 5000 字符 | 5.00 | 8.65 | 10.67 | 24.5 | 290 |
| QPainter 5000 字符 | 6.13 | 11.18 | **17.72**（越过 16.7 ms） | 56.8 | 52 |
| Qt Quick 4000，OpenGL | 6.06 | 6.60 | 7.02 | 26.8 | 312 |
| Qt Quick 4000，**软件渲染** | 15.99 | 18.22 | 21.30 | 12.4 | 44 |

- Qt Quick 的 CPU 随字符数基本不涨（粒子在 GPU），QPainter 的 CPU 一直在一个核的一半以上。
- 软件渲染兜底（远程桌面 / 无 GPU）下 Qt Quick 约 60 fps、p99 21 ms，能退化到可用。
- **点击穿透与焦点**：用 `WindowFromPoint` 在浮层下方的探测窗口上取点，两种实现都命中探测窗口（浮层被穿透）；浮层创建前后前台窗口不变。窗口扩展样式：`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED`（`0x80800a8`）。**用真实鼠标点击验证未做**（会打扰用户操作），以命中测试代替。
- **其他窗口是否卡顿**：以独立进程循环 `DwmFlush` 作为“别人的窗口看到的合成节奏”：Qt Quick 浮层下与无浮层基线几乎重合，QPainter 全屏分层窗口使 p95 +1.5 ms、p99 +1.7 ms——仍在 16.7 ms 内，不会肉眼卡顿，但它是 CPU 光栅 + 每帧提交整幅 14 MB 位图的代价。
- 颜色：舞台层是低透明线稿，目测两种实现外观一致（网格、尺、铅笔矩形、字符海）；QPainter 版字符没有逐个渐隐。

### 6.4 判断

1. 数据上 **Qt Quick 更稳更省**：p99 低约 5 ms、CPU 少一半以上、不拖慢 DWM、字符数涨到 5000 也不吃力。
2. **QPainter 也能过 60 fps**（本机 p99 约 15 ms），所以“不引入 Qt Quick”也是一个可接受的选择——前提是舞台层按 2000 字符以内设计、接受整体渐隐，并且愿意在弱机器上靠 `rich_motion()` 降档兜底。
3. 选 Qt Quick 要解决的真问题是**冷启动首帧约 300 ms**（引擎/D3D 设备初始化）：常驻预热一个隐藏引擎、或开场第一拍先做不依赖引擎的淡入，才不会让“按下排布快捷键”感觉发黏。这点本预研**没有验证预热后的效果**。

## 7. 安装包体积（问题 4）

构建方式：把 `scripts/AdaptiveWM.spec` 复制到草稿目录（把两处 `SPECPATH` 相对路径改成绝对路径），命令与 `docs/current/packaging.md` 一致：`uv run --locked --with "pyinstaller==6.22.3" pyinstaller --clean --noconfirm --distpath <草稿> --workpath <草稿> <spec>`。引入 QtQuick 的变体只改了三处：入口换成一个先 `import PySide6.QtQml, QtQuick(, QtQuickControls2)` 再调用 `wm.app.main()` 的包装脚本；`datas` 加原型的 QML；在 `Analysis` 之后追加一段按名字前缀过滤 `analysis.binaries/datas` 的“白名单/黑名单”。**构建产物都在草稿目录，没有进仓库。**

| 变体 | exe 字节数 | 相对基线 | 占比 |
| --- | --- | --- | --- |
| 基线（现状 `wm` 入口） | 127,944,360 | — | — |
| 引入 QtQuick，**不裁剪** | 252,378,317 | +124,433,957 | **+97.3 %** |
| 裁剪：只 QtQuick（无 Controls） | 134,168,004 | +6,223,644 | +4.9 % |
| 裁剪：+ Controls Basic 样式 | 136,006,739 | +8,062,379 | +6.3 % |
| 裁剪：+ Controls FluentWinUI3 + Fusion 回退 + Particles（本原型实际所需） | 139,134,117 | +11,189,757 | **+8.7 %** |

- 不裁剪时 PyInstaller 的 PySide6 钩子把整个 `qml/` 与所有 Qt 模块都带上：`Qt6WebEngineCore.dll` 约 204 MB（未压缩）、Qt Quick 3D / 3D / Multimedia / Charts / DataVisualization / VirtualKeyboard / Location 等。基线本来就带 `Qt6Quick.dll`、`Qt6Qml.dll`（共 12 MB），所以真正新增的是 QtQuick 的 pyd、插件与 QML。
- 裁剪做法：黑名单 DLL 前缀（`Qt6WebEngine*`、`Qt6Quick3D*`、`Qt63D*`、`Qt6Multimedia*`、`Qt6Charts*`、`Qt6DataVisualization*`、`Qt6Graphs`、`Qt6Location`、`Qt6Positioning`、`Qt6Sensors*`、`Qt6VirtualKeyboard`、非所需的 `Qt6QuickControls2*` 样式等），并对 `PySide6/qml/` 做白名单（`QtQml/`、`QtQuick/` 直属文件、`Window/`、`Layouts/`，按需 `Controls/Basic|FluentWinUI3|Fusion|impl`、`Templates/`、`Particles/`）。
- 还能再省：`PySide6/translations` 比基线多约 1.9 MB，可只留 zh_CN；`opengl32sw.dll`（20 MB）基线已有，若确定不需要软件渲染兜底可以另行评估（软件渲染兜底正是 §6.3 里 Qt Quick 在无 GPU 下仍可用的原因，建议保留）。
- **冻结后运行验证**：裁剪后的“Fluent + Fusion + Particles”变体可以启动原型并加载界面层样例、三种材质截图正常。第一次裁剪漏带 Fusion 样式时 QML 加载失败，说明裁剪后必须跑一遍真机。**舞台层（Particles）在冻结后的运行未验证**，只确认了 Particles 的 DLL 与 QML 目录已进包。

## 8. 无障碍（UIA，问题 5 / 用例 6）

`uia_check.py` 隔离启动原型，用 `uiautomation` 遍历 UIA 树（实测，Windows 11 + PySide6 6.12.1）：

- `Accessible.name` **全部可见**：窗口“设置面板”（Pane）、“最小化”“关闭”（Button，带 Invoke）、“动画风格”“速度”（RadioButton 容器）、各分段项“关闭 / 简洁网格 / 制图拟物 / 快速 / 适中 / 华丽”（Button，带 Invoke）、三个 Fluent `Switch` 以 CheckBox 角色出现并带我们设的名字、“写入 Python”（Button）、“Python 计数 N”（Text，随属性更新）。15 个节点，预期的 10 个名字全部命中。
- `Accessible.onPressAction` 接到的 UIA `Invoke` 能回调到 Python（`clicked: 1`）。
- 与 Widgets 一样，AutomationId 是祖先类名拼接（`QApplication.Panel_QMLTYPE_…`），不唯一，定位请用 `Name`。设置页里“关闭”既是标题栏按钮又是动画风格选项，UIA 里重名，正式实现时要给标题栏按钮取不同的无障碍名（如“关闭窗口”）。
- 未验证：屏幕阅读器（Narrator）朗读体验；分段控件的选中状态（`checked`）在 UIA 里的表现；舞台层按任务 60 要求对 UIA 隐藏（Raw）的做法。

## 9. 与现有 Widgets 界面共存（问题 5）

- 进程内 `QApplication` + `QQmlApplicationEngine` + Widgets 窗口并存无问题；QML 窗口与 Widgets 窗口各自独立。
- 舞台层的 QPainter 浮层、Widgets 探测窗口与 Qt Quick 引擎也可在同一进程里创建（界面层窗口 + 舞台层 + 探测窗口同时存在的长时间稳定性未专门测）。
- 代价：多一套 QML/Qt Quick 运行时（§7）、多一种线程模型（渲染线程 vs 主线程；本原型的 Python 绑定都在主线程）、退出时需要先析构引擎。

## 10. 未验证与已知限制

- Windows 10 真机（只在 Win11 上用 `--legacy` 演练了 Accent 路径）。
- 系统级 150 % 缩放与混合 DPI 多屏（只做了 Qt 层 1.5 倍模拟；舞台层多显示器覆盖未做）。
- 稳定版 Win11 上 Acrylic 的真实模糊表现（本机 build 26300 上看不到）。
- 冻结后的舞台层（Particles）运行、预热引擎后的首帧延迟、真实鼠标点击穿透、Narrator、全屏独占游戏下浮层行为。
- 帧统计以 `frameSwapped` / `paintEvent` 为准，不是屏幕上看到的实际帧（没有外接高速摄像）；GPU 占用为 typeperf 粗略值，QPainter 版无 GPU 引擎采样。

## 11. 复现

```powershell
uv run python scripts/spikes/qtquick/main.py --with-widget            # 界面层样例，按 1/2/3 切材质
uv run python scripts/spikes/qtquick/measure.py --seconds 10 --scenario ui
uv run python scripts/spikes/qtquick/measure.py --seconds 9 --scenario stage-qquick --particles 4000 --shot
uv run python scripts/spikes/qtquick/measure.py --seconds 9 --scenario stage-qpainter --particles 4000
uv run python scripts/spikes/qtquick/uia_check.py
$env:QSG_RHI_BACKEND = "opengl"   # 换后端；QT_QUICK_BACKEND=software 为软件渲染
```

stage 场景请单独跑一个场景，进程里没有预热过的引擎，`first_frame_ms` 才接近冷启动。截图只写 `%LOCALAPPDATA%\AdaptiveWM\debug\qtquick-spike\`，未提交。
