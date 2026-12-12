# WinUI 3 + .NET 10 框架预研（任务 72）

2026-12-12 · [任务书](../tasks/72-winui-spike.md) · [Demo](../../scripts/spikes/winui-stage/)

**WinUI 3 适合继续评估设置界面。GPU 舞台可作为独立 Win32 组件评估。** Native AOT 首轮实验把托盘就绪中位数从 132.35 ms 降到 64.98 ms，空闲私有工作集从 31.94 MiB 降到 28.12 MiB。独立设置进程可回收窗口进程的私有工作集，首开和重开均约半秒。CPU 分层舞台的 4000 粒子样本消耗约 35–39% 单核，帧间隔 p95 为 9.25–9.98 ms。PR #101 的 Qt Quick 同时间轴样本为 19–26% 单核和 p95 7.71–8.88 ms，渲染的是字符精灵。GPU 舞台把 4000 粒子时的 Demo 单核 CPU 降到 4.4–6.5%，帧间隔 p95 增至 12.09–12.61 ms。默认无粒子时，GPU 舞台仅用 2.6–3.9% 单核，p95 为 5.42–5.74 ms。

## 架构与测量条件

- Windows 11 build 26300.9818，RTX 4080 Laptop，活动桌面 2560×1440、165 Hz。刷新率读自 `EnumDisplaySettingsW` 当前显示模式。WMI 的显卡属性在此机器返回 2560×1600、240 Hz，所以用它会错算掉帧阈值。
- Release x64，.NET SDK 10.0.403，Windows App SDK 稳定版 2.7.2，Windows SDK 22621。托盘、Win32 后端和舞台常驻于一个进程。设置窗口默认同进程，`--split-settings` 可开启独立进程实验。两种模式用相同的 WinUI 3 设置窗口实现。无 WebView2，也未引入 WinUIEx 或 CommunityToolkit。
- 托盘用 `Shell_NotifyIconW`，全局快捷键用 `RegisterHotKey`。进程入口启用 Per-Monitor V2。排布先保存 `WINDOWPLACEMENT` 和窗口矩形，再补偿 DWM 隐形边框，用一次 `SetWindowPos` 将可见边界放进工作区左 ⅓。应用若约束尺寸导致落位偏差，日志会写实际矩形并立即尝试还原。撤销核对进程和窗口类后恢复矩形与 `showCmd`。
- 默认舞台 `--stage cpu` 是独立的无激活 Win32 分层窗口，组合使用 `WS_EX_LAYERED`、`WS_EX_TRANSPARENT`、`WS_EX_NOACTIVATE`、`WS_EX_TOOLWINDOW`。预热时创建隐藏 HWND 和可复用的 32 位预乘 Alpha DIB，播放时 CPU 写线稿到 DIB，`UpdateLayeredWindow` 每帧提交整张 14.06 MiB 位图给 DWM。[Microsoft Win32 分层窗口说明](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#layered-windows)
- `--stage gpu` 在 `WS_EX_NOREDIRECTIONBITMAP`、`WS_EX_TOPMOST` 窗口上挂载 Windows.UI.Composition 视觉树，保留 `WS_EX_TRANSPARENT`、`WS_EX_NOACTIVATE`、`WS_EX_TOOLWINDOW`。预热时创建 HWND、可复用的 `CompositionSpriteShape` 和所需粒子。两条路线共享同一时间轴和线稿几何。粒子是 `SpriteVisual`，其位置和透明度由合成器从共有时钟计算，托管线程每帧只更新一次粒子时钟。使用 `CompositorController.Commit` 提交视觉树。[Win32 上的 Windows.UI.Composition](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/using-the-visual-layer-with-win32) · [CompositorController](https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.core.compositorcontroller)
- 舞台沿用 PR #101 的 6 秒时间轴，80 px 网格逐线铺开，0.6 秒丁字尺滑入，1.4 秒开始每边 0.55 秒描线，3.6 秒窗口幻影落下，4.4 秒撤尺，5.2 秒整体淡出。压测用固定随机种子，4000 条线段在 1.0–1.6 秒入场，各持续 4.2 秒。Qt Quick 的粒子是字符精灵，画面成本存在差异。动画结束隐藏 HWND 并停止派发下一帧。
- 测量脚本持有 `G:\Temp\awm-spike-measure.lock` 才启动隔离靶。靶窗口由独立 PowerShell 进程运行 WinForms 消息循环，避免测量轮询阻塞 `SetWindowPos`。Demo 以 `--fixture-pid` 启动，快捷键只允许动该进程的窗口。每轮用 `SendInput` 发送 F9 和 F10，读取 DWM 可见矩形对照，并检查舞台结束已隐藏。脚本收尾退出 Demo 和隔离靶并恢复原前台与光标。
- M1 以启动进程前的 QPC 到托盘图标添加成功为间隔，5 个全新进程，保留 Windows 文件系统缓存。M2 取进程启动 30 秒后的 `WorkingSetPrivate`，通过父进程 ID 累加样本中整棵进程树。内存与体积使用 MiB（1,048,576 字节）。
- M3/M5 的舞台计时点是 CPU 的 `UpdateLayeredWindow` 或 GPU 的 `CompositorController.Commit` 提交后 `DwmFlush` 返回。它包含合成等待，属于可重复的提交代理，无法定位每帧物理扫描到面板的时刻。M4 从 `WM_HOTKEY` 的窗口过程入口到目标窗口的一次 `SetWindowPos` 返回。M7 从打开请求到一次 `CompositionTarget.Rendered` 且设置 HWND 已可见。首帧事件触发后立即退订。[WinUI CompositionTarget](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.media.compositiontarget)
- M5 使用 #101 的 nearest-rank 百分位，超过 250 ms 的空档另计，掉帧阈值为 1.5 个刷新周期（9.09 ms），同时列出 25 ms 预算超出的次数。M6 期间的进程 CPU 时间增量除以墙钟时间，单核满载为 100%。GPU 取进程树各 GPU 引擎的 Windows 格式化性能计数并求和，采样精度为整数百分比，排除系统 DWM。舞台样本中 Demo 的应用逻辑和渲染在同一进程。

## 首轮 Release 实测（CPU 舞台）

| 指标 | Release JIT | Release Native AOT |
| --- | --- | --- |
| M1 启动到托盘就绪 | **132.35 ms**，五次 165.61 / 129.27 / 134.44 / 132.24 / 132.35 | **64.98 ms**，五次 311.44 / 61.21 / 62.36 / 64.98 / 72.19 |
| M2 空闲 Private Working Set | **31.94 MiB**，`WinUIStage` PID 31964 31.94 MiB | **28.12 MiB**，`WinUIStage` PID 29916 28.12 MiB |
| M3 预热热键到舞台首帧，10 次 p50 / p95 | **10.21 / 28.80 ms**。未预热首次 **41.15 ms** | 未验证此组性能，AOT 按任务只跑 M1/M2/M8 的正式采样 |
| M4 热键到 SetWindowPos 返回，10 次 p50 / p95 | **3.00 / 14.43 ms** | 未验证此组性能 |
| M5 帧间隔 | 2560×1440、165 Hz，详见逐轮表 | 未验证此组性能 |
| M6 CPU / GPU | 详见逐轮表，进程树仅一个应用进程 | 未验证此组性能 |
| M7 设置窗口 | 同进程 **186.46 / 50.53 ms**。独立进程 **565.32 / 534.43 ms**。内存详见下表 | 未验证此组性能 |
| M8 解压分发体积 | **156.92 MiB**（164,543,134 字节），含应用本地部署的 Windows App SDK。依赖 .NET 10 x64 Runtime，本机安装目录 10.0.14 占 76.32 MiB | **124.84 MiB**（130,904,001 字节），含应用本地部署的 Windows App SDK，无需另装 .NET Runtime。带调试 PDB 的完整 publish 目录为 147.38 MiB |

AOT 第一轮 311.44 ms，后四轮在 61.21–72.19 ms。该首轮异常值保留。

| M5/M6 场景 | 提交帧数 | 平均提交 fps | p50 / p95 / p99（ms） | >9.09 ms 次数 | >25 ms 次数 | CPU % | Demo 树 GPU % |
| --- | ---: | ---: | --- | ---: | ---: | ---: | --- |
| 0 粒子 · 1 | 815 | 135.5 | 7.37 / 9.36 / 12.04 | 77 | 0 | 39.0 | 0.0（4 点） |
| 0 粒子 · 2 | 822 | 136.9 | 7.03 / 9.33 / 12.00 | 66 | 0 | 31.5 | 0.0（4 点） |
| 0 粒子 · 3 | 822 | 136.9 | 7.40 / 9.33 / 12.01 | 65 | 0 | 33.6 | 0.0（4 点） |
| 4000 粒子 · 1 | 819 | 136.4 | 7.25 / 9.34 / 11.10 | 62 | 0 | 38.5 | 0.0（4 点） |
| 4000 粒子 · 2 | 822 | 136.8 | 7.19 / 9.25 / 12.51 | 51 | 0 | 35.4 | 0.0（4 点） |
| 4000 粒子 · 3 | 815 | 135.8 | 7.14 / 9.98 / 12.97 | 84 | 0 | 36.2 | 0.0（4 点） |

六轮均未出现 >250 ms 空档。0.0% 是此采样精度下 Demo 进程计数的观测值，DWM 的 GPU 工作另有归属。

| M7 设置模式 | 打开时私有工作集 | 关闭 10 秒后 | 变化 |
| --- | ---: | ---: | --- |
| 同进程 | **58.32 MiB**（仅 PID 26896） | **58.18 MiB**，同一进程 | 下降 0.14 MiB |
| 独立进程 | **70.00 MiB**（父进程 PID 10004 32.82，设置 PID 31144 37.18 MiB） | **33.05 MiB**，只剩父进程 | 下降 36.95 MiB |

两种模式均确认关闭后设置 HWND 销毁。同进程在完成 10 次舞台播放后打开设置，关闭窗口仅释放少量私有工作集。独立进程在新启动的托盘上测量，打开前为 27.69 MiB。首次和第二次使用不同子进程，两次关闭均正常退出。比较内存回收以每种模式关闭前后的差值为准。

## 补测

### GPU 舞台（M3、M5、M6）

初版启用无重定向、透明和禁用窗口样式后仍未穿透真实跨进程点击。当前 GPU 变体还启用 `WS_EX_LAYERED`，并调用 `SetLayeredWindowAttributes` 设全不透明的窗口级 Alpha。User32 因分层及透明样式跳过该窗口的输入命中，视觉内容和每像素透明度由 Composition 视觉树提供。补测读取隔离靶同一点的播放期间及结束后 RGB，同时验证真实 `SendInput` 点击到达、首帧和结束前台 HWND、窗口撤销和舞台隐藏。[Win32 分层窗口和命中](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#layered-windows)

正式样本使用 Release JIT，沿用 CPU 首轮的 2560×1440、165 Hz 活动显示模式及测量锁。M3 预热 10 次，p50/p95 为 **9.54 / 21.36 ms**。未预热首轮为 **51.48 ms**，包含新建无重定向 HWND、Composition 目标和预分配的线稿。提交时戳口径与 CPU 相同。

| M5/M6 粒子数 · 轮次 | 提交帧数 | 平均提交/秒 | p50 / p95 / p99（ms） | >9.09 ms 次数 | >25 ms 次数 | Demo 单核 CPU % | Demo 树 GPU % |
| --- | ---: | ---: | --- | ---: | ---: | ---: | --- |
| 0 · 1 | 1439 | 239.6 | 4.16 / 5.52 / 5.97 | 0 | 0 | 3.9 | 0.0（4 点） |
| 0 · 2 | 1440 | 239.9 | 4.20 / 5.42 / 5.87 | 0 | 0 | 2.6 | 0.0（4 点） |
| 0 · 3 | 1441 | 240.0 | 4.13 / 5.74 / 6.12 | 0 | 0 | 3.9 | 0.0（4 点） |
| 4000 · 1 | 842 | 140.2 | 6.62 / 12.09 / 13.79 | 263 | 0 | 6.5 | 0.0（4 点） |
| 4000 · 2 | 838 | 139.6 | 6.38 / 12.61 / 13.37 | 273 | 0 | 4.4 | 0.0（4 点） |
| 4000 · 3 | 827 | 137.8 | 6.53 / 12.54 / 13.82 | 286 | 0 | 5.5 | 0.0（4 点） |

无粒子时的约 240 次/秒是 `Commit` 与 `DwmFlush` 的返回频率，物理刷新率仍用 165 Hz。六轮均无 >250 ms 空档。M6 的 0.0% 取自应用进程树的整数 GPU 引擎计数器，DWM 执行的系统合成开销未归入该进程树，因此无法用这个数字估计整机 GPU 成本。

14 次 JIT 排布均验证了落位、撤销、舞台隐藏，首帧和结束时的前台 HWND 均是隔离靶。默认、4000 粒子两组的首轮均在实际透明舞台上发送点击并收到隔离靶回报。同一点颜色在播放期间为 RGB (24, 26, 94)，隐藏后恢复为 RGB (25, 25, 112)。Native AOT 另外对两组各跑一轮联通性检查，均通过舞台绘制、点击穿透、焦点和撤销检查。正式 JIT 数据为 `measure-20261212-011616.json`，AOT 联通性数据为 `measure-20261212-011747.json`。

### 进程树私有提交内存（M2）

同机另起 JIT 和 AOT 进程，采用原 M2 配置。默认 CPU 舞台已预热并隐藏，设置未打开，启动 30 秒后以同一组 Windows PerfProc 进程计数器记录 `PrivateBytes` 和 `WorkingSetPrivate`。每组进程树只有一个 Demo 进程，因此单进程明细与总和相同。原 M2 表保留初次实验的私有工作集，下面两列来自补测时的同一次采样。

| Release | 进程明细 | Private Bytes 私有提交 | Private Working Set 私有驻留 |
| --- | --- | ---: | ---: |
| JIT | `WinUIStage` PID 14652 | **78.88 MiB**（82,714,624 字节） | 32.13 MiB（33,689,600 字节） |
| Native AOT | `WinUIStage` PID 16052 | **73.21 MiB**（76,763,136 字节） | 28.21 MiB（29,577,216 字节） |

本机原始数据为调试目录中的 `measure-20261212-005751.json`。该次运行的 GPU 部分因隔离靶未能置前台停止，前面已独立完成两个 30 秒采样。GPU 使用后续运行结果。

### AOT 压缩体积（M8）

| 分发形态 | 压缩后 MB（十进制） |
| --- | ---: |
| WinUI Native AOT x64 ZIP | **52.48 MB**（50.05 MiB） |
| 现有 Python 单文件 EXE | 127.9 MB |
| DeskBox 安装包 | 约 37 MB |

Python 和 DeskBox 体积沿用任务给定的对照值。WinUI ZIP 对补测后的 Release 发布目录做 Deflate（`Optimal`），含 292 个分发文件，排除单独的 PDB。压缩前 131,176,289 字节，压缩后 52,482,056 字节。对 ZIP 中每个条目解压读取并与原文件逐项核对 SHA-256。ZIP 保存在 `scripts/spikes/winui-stage/out/WinUIStage-AOT-x64.zip`，需解压后运行。归档 SHA-256 为 `f07ec15bae484dda105d7b12a15a7c36943b81e3ca7bcd24f1354dacb0231e9f`。

## 设置材质与交互

M9 在彩色条纹隔离靶上比较材质。Mica 呈均匀深灰蓝，背后的条纹不透出，卡片能辨出 1 px 描边。WinUI 的 `DesktopAcrylicBackdrop` 清晰呈现经过模糊的条纹颜色，面板文字和控件仍可读。此路径在本机有效，PR #101 测过的 `DWMWA_SYSTEMBACKDROP_TYPE` Acrylic 路径当时未呈现可见模糊。

从自绘标题栏发送鼠标拖动，两种材质的窗口均横移 72 px。每步移动光标后等待一次 `DwmFlush`，24 步的 p50/p95 为 Mica 4.19/5.43 ms、Acrylic 4.09/5.09 ms。该样本没显示出明显的材质拖动差异，长时间真实鼠标拖动仍待人工复核。两张截图仅留在本机调试目录。

## 构建、复现和开发体验

本机已具备 VS 2022 Community 的 C++ x64 工具（MSVC 14.37.32822）、Windows SDK 22621 和 .NET 10 SDK（10.0.403）。本次用 NuGet 还原 Windows App SDK 和 Native AOT 编译器，无需新增 Visual Studio 工作负载。AOT 初次查找链接器因 PATH 缺 `vswhere.exe` 得到 MSB3073/123。将 Visual Studio Installer 目录加入当前 shell 的 PATH 后，原有 MSVC 就可完成链接。

以下命令在仓库根目录执行。

```powershell
$spike = 'scripts/spikes/winui-stage'
$env:Path += ";${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer"
dotnet publish "$spike/WinUIStage.csproj" -c Release --artifacts-path "$spike/obj/jit-release" -o "$spike/out/jit"
dotnet publish "$spike/WinUIStage.csproj" -c Release -p:PublishAot=true --artifacts-path "$spike/obj/aot-release" -o "$spike/out/aot"
pwsh -NoProfile -Sta -File "$spike/Measure.ps1"
pwsh -NoProfile -Sta -File "$spike/Measure.ps1" -StageOnly gpu -PrivateMemory
pwsh -NoProfile -File "$spike/Package-Aot.ps1"
```

`Measure.ps1 -Smoke` 缩短样本数和等待时间，用于联通性检查。正式样本文件 `measure-20261212-002228.json`、逐操作 TSV 及材质截图均位于 `%LOCALAPPDATA%\AdaptiveWM\debug\winui-stage\`。测量脚本遇到超时会停止当前测量并保留已完成的结果。快捷键为 **Ctrl+Alt+F9 / Ctrl+Alt+F10**。

- 首轮仓库检查 `uv run ruff format --check .` 和 `uv run ruff check .` 均通过。`uv run pytest -q` 为 1,674 passed、2 skipped、1 xfailed，`test_survey_ui.py` 发出 3 条 Qt 弃用警告。本次 C#/PowerShell 补测重新通过 Ruff、PowerShell 语法检查、两种 Release 发布及 GPU 真机检查。为给同机测量让出资源，补测未重复运行全量 pytest。
- M10 构建计时采用两套独立中间目录。已有 NuGet 缓存的首次 Release publish，JIT 10.19 秒，AOT 19.09 秒。同源无改动、跳过 restore 再 publish，JIT 7.26 秒，AOT 9.84 秒。首次引入依赖时另观察到 NuGet 还原约 29.6 秒，受下载缓存和网络影响。
- M10 首轮源码按物理行计（含空行与注释）为 C# 1,271 行（含 P/Invoke 测量夹具）、PowerShell 436 行、XAML 5 行（分段模板内嵌于 C#）、项目与 manifest XML 39 行。GPU 与压缩补测后为 C# 1,543 行、PowerShell 546 行。
- 非打包 `dotnet publish` 会漏掉已生成的应用 PRI。本机现象是托盘和热键能运行，打开 WinUI 设置时报找不到 `themeresources.xaml`。项目补了一条发布目标，把应用 PRI 放入 JIT 和 AOT 目录。仅看进程能启动会漏过这类分发问题。[Windows App SDK #6720](https://github.com/microsoft/WindowsAppSDK/issues/6720)
- 关闭最后一个 WinUI 窗口默认结束消息循环。同进程样例在首次激活设置后启用 `OnExplicitShutdown`，设置关闭时销毁 HWND，托盘仍运行。独立进程模式沿用窗口关闭即结束的默认规则，复用同一 EXE 与资源。应用宿主为子进程传入轻量的设置状态，正常关闭后读回，主托盘退出时也会收尾子进程。[WinUI DispatcherShutdownMode](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.application.dispatchershutdownmode)
- 设置页的常用控件、键盘导航和 Mica/Acrylic 可沿用 WinUI。分段控件只做了单选模板，三个开关中「跟随系统动画开关」接入系统动作偏好，另外两项保留为交互样例。平台成本集中在托盘、热键、DPI、撤销、分层舞台、标题栏拖动和进程生命周期，均需低层互操作或额外验证。后续增加设置字段比扩展高帧率舞台顺手，二者适合独立演进。

## 手动验收

- [x] 隔离 WinForms 靶实测落位与撤销。10 次预热排布均落到可见工作区矩形 `(0,0)–(853,1392)` 并复原。10 次都核对了舞台首帧和结束时的前台 HWND。第 1 次在舞台显示期间发真实鼠标点击，隔离靶收到点击。每次完成均验证舞台 HWND 隐藏。
- [ ] 记事本独立新窗口人工复核。系统记事本打开测试文件时恢复了原有标签页，脚本未能激活该窗口来新建独立窗口，因此仅关闭测试标签，未执行排布。复核时执行 F9，应立即落入工作区左 ⅓。动画期间点击记事本客户区，应继续收到输入，应用焦点保持在记事本。执行 F10，应恢复原始位置、尺寸与窗口状态。
- [ ] 排除路径人工复核。设置页在前台时按 F9，日志应写 `skip self`，设置页应维持原位。用 Win+T 把焦点交给任务栏，再按 F9，确认日志跳过 shell 和 taskbar 窗口。
- [ ] 通过托盘菜单人工复核「设置」「退出」、键盘导航和屏幕阅读器读出「关闭窗口」。脚本已验证两次重新打开及窗口销毁。
- [ ] 125% / 150% 系统 DPI、多显示器与最大化窗口的人工覆盖未验证。舞台已记录连续帧提交数据，完整动画的人工视觉复核仍待做。

## 移交本地 Windows Agent 验收提示词

> 在 `feat/72-winui-spike` 复核任务 72。按本报告的两条 `dotnet publish` 命令构建 JIT/AOT，再运行 `Measure.ps1` 和 `Measure.ps1 -StageOnly gpu -PrivateMemory`。以独立新建的记事本窗口分别用 `--stage cpu` 和 `--stage gpu` 验证 F9 落位、动画期间穿透和焦点、F10 还原。由托盘打开设置，分别核对 Mica、Acrylic、拖动、无障碍关闭按钮与退出清理。用 `--split-settings` 对照设置进程退出后的内存。系统 DPI 与多屏补测要记录物理目标矩形、实际 DWM 矩形及撤销结果。窗口操作改动限 `scripts/spikes/winui-stage/Native.cs` 和 `WindowArrange.cs`，界面与舞台改动限 Demo 内的设置与舞台文件，报告更新限本文件。合并前执行 `uv run ruff format --check .`、`uv run ruff check .`、`uv run pytest -q`。

## 第二轮 · 四窗切换坞（2026-12-12）

本轮保留前述数据，单独评估新增流程。基线 `1a4095e`，分支 `feat/72-winui-spike`，PR #102 继续作为预研，不合并。main 为 `827078e`。本机 Windows 11 26300.9818、交流电、165 Hz、主屏工作区 2560×1392，DPI 96，.NET SDK 10.0.403。正式数据只取独立启动的 x64 Release JIT，不挂调试器，无 WebView2。

### 输入与复现

夹具 v1.1 位于工作区外 `D:\02_工作与项目\窗口管理器-data\spike-fixtures\v1`，按 SHA256SUMS.txt 校验六项通过（targets 为 82c8ec84…ba35，tokens 为 71b5077c…db27）。驱动与程序均读同一份 JSON。右侧胶囊物理矩形 (2520,664,2560,728)，四行面板 (2352,600,2560,792)，行中心 y 为 630、674、718、762。100% 在本机实测，125% 和 150% 仅验证几何模拟，Windows 10、跨屏和运行中切换缩放待验。

`dock_check.py` 记下前台和指针，独占创建带身份的测量锁，检查 HWND、PID、类和夹具属性。每次移动靶前保存 WINDOWPLACEMENT 与矩形，结束时核对还原。结束或异常均清理本次成员并释放自己的锁。桌面被接管时停止自动输入。原始记录留在本机 `%LOCALAPPDATA%\AdaptiveWM\debug\winui-stage`。不要用第一轮 Measure.ps1 测本流程。


### 主流程与代价

- `StackController.cs` 只依赖有序 ID、版本、输入和外观状态。沿用旧版 WheelStepper 的带符号余量，激活请求与前台确认分开。合入时把 `DockDemo` 的四窗加载换成排布组提供者，保留版本检查，移除夹具属性、测试和采样入口。
- `DockNative.cs` 核验 PID、启动时刻、窗口类和夹具序号；切换前再次确认。普通 SetForegroundWindow 曾被拒；只关联前台线程时出现 B 自报 activated 而实际前台仍为 A。最终仅对核验的组内前台与目标线程临时 AttachThreadInput，在 finally 脱离，BringWindowToTop 后读取实际前台。接入任意应用前还要验证目标挂起、输入队列关联和权限边界。不能把靶窗结果外推到管理员窗口。
- `DockView`、`DockSurface`、`DockWindow` 用非激活分层 HWND、原有 DIB 与 GDI 绘字，透明圆角像素归零。STATIC 缺 SS_NOTIFY 时跨进程命中与窗口自身判定有差异，补上后恢复。展开和收起共享一个连续进度，速度倍率乘时长。系统关闭动画或手动减少动态时直达终点。默认极简、暗色、适中，闲置 55%。WinUI 复用 SettingsWindow，云母及玻璃走系统背板，分层坞用调色纯色降级。
- `DockPreview` 管理独立穿透小窗、DWM 原比例缩略图和 Windows.UI.Composition 强调线。停留 300 ms 才读取，保护时只显示图标。原胶囊区域不触发行预览，避免展开后静止的指针误预览 C。离开、切换、关闭及隐私变化均清理。全程原生，未接入 Web 或额外包。
- `StructureReader` 用 SDK 22621 的 x64 COM 方法表，读控制视图三层，证据不足且可下探再到五层，最多 96 个节点。只输出最多 12 组代表矩形。栏数只接受同层、足高、横向互不重叠且覆盖主体的两栏或三栏，不能证明缩窄后的布局。诊断进程互斥，单次 MTA 等待预算 300 ms，超时丢弃并退出。访问可能唤醒应用辅助功能，第三方应用的副作用未验证。

### JIT 安全和正确性

`flow4.txt`、`run-29476.tsv` 与靶事件交叉核对。初次只测基础链路，v1.1 在加入预览前已通过两种圆角真实点击、坞外滚轮、悬停不抢焦点、Tab 到达 B 和离开收起。第一次运行发现光标被接管，停止并清理。共享锁等待超过 30 秒多次让出，遇到前轮靶未退出也直接停止，主管清理后重跑。之后按轮换规则创建带身份的 wait 和 lock，先停靶再释放，每段不超过两分钟。

| 共用用例 | 观察的前台与选中 | 资源与结果 |
| --- | --- | --- |
| initial-order | A / A | A 收到 65，离开注销缩略图 |
| wheel-accumulate | A → B → A | 两次 −60 只切一次，+120 回退，胶囊无预览 |
| click-d-protected | D / D | D 收到 65，DWM、UIA 零调用，仅图标 |
| close-before-activate | C / C | B 移除，旧目标不再激活，继续关闭 D、A 后隐藏 |
| wheel-disabled | A / A | 设置中实点关闭，双向滚轮均无切换，重开恢复开关 |
| rapid-leave-reenter | A / A | 离开后可正常收起，无滞留 |
| preview-unavailable-fallback | A / A（注入） | B 创建返回失败，走图标分支，无有效句柄 |
| stale-callback-late | A / A（注入） | 旧组版本返回被拒，无资源分配 |
| hwnd-reused-new-process | A / A（注入） | 相同 HWND 换 PID 或启动时刻不通过身份校验 |
| activation-denied | A / A（注入） | 确认返回旧前台，余量不重放 |

实测额外给 B 临时加保护属性后立即释放已有 DWM 句柄，转为图标，finally 移除测试属性。收起和展开穿透点为 (2521,665) 与 (2353,601)。测试时 A 请求矩形 (1950,456,2590,936)，部分轮次实际外框 (1950,456,2605,1484)，点击以命中和靶事件判定，已还原 (40,40,680,520) 和 showCmd 1。未移动、缩放或关闭原有应用。

### JIT 延迟与结构读数

前几轮紧接启动或切换立即再次滚动出现漏收，原始脚本中三轮各遇一次超时。改用独立进程间隔 1 s，外部从启动计时，首次进入共用胶囊中心、检测宽度开始变化就发 −120，直到 B 成为前台。原版快速 5 ms 间隔加驱动开销仅记到 73/100 次，尽管最终为 A，仍属丢步。修复为进入时临时挂低级鼠标钩子，只接收在本窗命中且成功投递的滚轮，离开或禁用即卸载。切换时重启计时器以免继承空闲等待。极端的零间隔输入仍待验证。

`metrics5.txt`、`run-31064.tsv` 采用 nearest-rank。启动原始 202.82、203.79、190.69、189.21、208.55 ms，首个为本组首次，保留系统文件缓存。另一进程预热一次后，外部观察收起左缘外 2 px 的靶区像素第一次改变，30 次均完成展开与收起。GetPixel 轮询含桌面合成与采样开销，165 Hz 一帧约 6.06 ms，未校准物理出光误差。切换按驱动调用至前台确认计，含守卫与日志，约 1 ms 轮询。低速 75 ms 等待与突发 5 ms 等待分别前进 50、后退 50。慢速每步外部确认，突发核对 100 条内部成功回读的顺序和外部最终 A。

UIA 的 `run-29768.tsv` 中 A/B/C 首次和重复各为 43.12/9.03、23.32/14.42、14.09/7.52 ms，均取到 7 个节点。点选自己的外观页 `run-19420.tsv` 为 68.28/21.53 ms，28 节点。8 次均无法推断栏数，超时 0，D 跳过。单测注入阻塞，返回 timeout 且无迟到样本。没有人工栏宽基准和带真值的可评分状态。Antigravity 两栏、三栏各两种宽度，Windows Terminal 两种工作场景，Edge 视频和信息流均留给用户集中实测。


### 发布、录像与复测

工作区根目录运行第一轮的两条 publish 命令，仍需把 Visual Studio Installer 加到 PATH。启动点分别为 `scripts/spikes/winui-stage/out/jit/WinUIStage.exe` 与 `out/aot/WinUIStage.exe`（后者也相对同一 Demo 目录）。外部依赖同首轮，JIT 需要 .NET 10 x64 Runtime，AOT 不需要。运行 `Package-Aot.ps1 -Publish "$spike/out/jit" -Zip "$spike/out/Dock-jit.zip"`，另一份把 jit 换成 aot。均排除 PDB，以 Deflate Optimal 新建 ZIP 并逐项比对 SHA-256。JIT 331 文件，164,612,166 → 60,721,619 字节；AOT 292 文件，131,704,681 → 52,705,549 字节。

AOT 第一次进入设置触发 InvalidCastException，原生回调中异常导致退出。设置改为派发队列创建，保留具体 Presenter 和 Grid 对象，资源样式通过 WinRT As&lt;Style&gt; 投影，避免 AOT 基类对象强转失败。复测 `aot2.txt`，六个用例全部通过，额外实点云母、玻璃、减少动态、选择设置窗口分析，退出码 0。AOT 只验联通性，不参与排名。最终 JIT `finalflow.txt` 同样通过。v1.1 数据保留，停机恢复后又按 v1.2 校验 6/6（driver 05b18119…8d84，targets 25d0e599…8404），JIT `v12flow.txt` 六例及清理通过。此时工作区为 2560×1440，胶囊 (2520,688,2560,752)，不混入前述样本。

本地盲评录像 `%LOCALAPPDATA%\AdaptiveWM\debug\ab\demo-4724.mp4`，gdigrab 只录 (960,246) 起 1600×900 区域，以自有底板隔离，16.5 秒。请求 60 fps，ffprobe 报 39 fps、644 帧。按秒抽帧核对切换、B 缩略图、外观变更与 C 移除后切到 D，未做逐帧或人工连续流畅度评分。键盘去向用靶事件确认。录像和性能样本来自 AOT 兼容修复前的 JIT，后续复验覆盖功能，不据此宣称最终构建的性能完全相同。

### 常驻与开发成本

[脱敏结果表](../../scripts/spikes/winui-stage/results.csv) 的 evidence 是本机调试目录里的文件名或 out 中的 ZIP。UIA successes 表示结构读回成功，未知数见 value。启动中位 202.82 ms、最大 208.55 ms；展开 p50/p95 25.61/33.43 ms；切换前 30 次 3.47/6.53 ms，慢速全部 100 次 3.56/5.45 ms，慢速和快速均 100/100。

`resources1.txt` 每格为 Private Bytes / Private Working Set（MiB）。应用进程树只有主进程，诊断默认关闭。下表另列四个靶和 Python 观察端，不把 CIM 瞬时采样进程归给应用。

| 场景 | 应用 | A | B | C | D | 观察端 |
| --- | --- | --- | --- | --- | --- | --- |
| 收起 | 65.90/18.41 | 11.70/9.65 | 11.67/9.66 | 11.43/9.45 | 11.41/9.43 | 13.48/10.91 |
| B 实时预览 | 68.32/20.98 | 11.77/9.69 | 11.74/9.70 | 11.50/9.49 | 11.48/9.47 | 13.48/10.91 |
| 首开设置 | 101.58/39.46 | 11.77/9.69 | 11.74/9.70 | 11.50/9.49 | 11.48/9.47 | 13.48/10.91 |
| 第十次关闭后 30 秒 | 115.34/52.32 | 11.67/9.63 | 11.64/9.64 | 11.40/9.43 | 11.37/9.41 | 13.38/10.86 |

收起连续 30 秒单核 CPU 0.625%。每次设置关窗后 HWND 均销毁，句柄依次 1008、1005、1012、1014、1016、1025、1021、1026、1031、1039，30 秒后仍为 1033。缩略图注册和释放配对，但总句柄及内存有上升趋势，尚不能排除泄漏。单次持锁上限两分钟，未测五分钟同进程驻留。应用 GPU、DWM GPU 归属未采样，不能按零计。

`git diff --numstat 1a4095e..HEAD -- scripts/spikes/winui-stage` 按物理行统计（修改按删除加新增）。核心 +77/−0，原生适配 +472/−1（含预览、DIB 和 UIA），界面 +373/−9（含令牌、设置和视图），入口 +167/−5，测试及测量 +909/−0，表格 +31/−0。总计 +2029/−15。没有新增依赖。测量脚本 dock_check.py 超过 400 行以集中单次加锁、身份复核与 finally 清理，场景计时及录像已分离。窗口更新、录制和驱动长函数按单个状态周期或资源生命周期保留，未作为业务层提取。

本轮 12:34:46 开始，13:12:24 完成首段最终复测，约 38 分钟含锁等待。停机至 17:47:21 恢复，停机时段不计开发。前两次 JIT 发布等待各约 10 秒以上（异步返回未记精确时长），以后 JIT 发布及测试等待依次 7.94、5.74（编译失败）、7.25、7.42、7.09、7.02、7.26、7.52、7.12、6.88、7.18、6.95、7.87 秒，AOT 18.05、15.46、14.96、14.91 秒。按同一缺陷连续迭代合并计八组修复，分别为命中、激活、预览触发、点选按下时长、突发滚轮、空闲唤醒、AOT 投影、锁与清理。没有同口径 Agent 用量。

### 第二轮交付核对

2026-12-12 17:54:47 完成检查。第二段约 7 分钟，两段合计约 45 分钟，含构建、等待与验收。对照基线复核变更范围、COM 方法表、输入和释放路径，未另派执行者。Ruff format（232 文件）和 check 通过。pytest 仅运行一次，1673 passed、1 failed、2 skipped、1 xfailed，3 条 Qt 弃用警告，332.92 秒。tests/test_arrange_search.py:583 的 test_m10_latency_budget_n5_and_n8 实测八窗求解最快 397.37 ms，要求小于 300 ms。该求解器与测试均未修改，不归因于原型，也未越界修复或重跑。

[第二轮构建、复测命令与单窗诊断](../tasks/72-winui-spike.md#复现第二轮)。锁规则更新后无竞争时直接独占创建 lock，有竞争才写 wait 排队。单段结束先运行 targets.py stop 并核验退出，按本次身份删除锁。

## 移交本地 Windows Agent 验收提示词（第二轮）

> 在 feat/72-winui-spike 按任务书第二轮复核发布和四窗回归。只在 winui-stage 内分开处理界面、状态和 Windows 适配，文档限任务 72 与本报告。先核验焦点、穿透、保护、关闭和恢复，再查设置关窗资源趋势、用户准备的真实应用、不同 DPI 与多屏。仓库检查用 uv run ruff format --check .、uv run ruff check . 和 uv run pytest。单独跟踪正式求解器的八窗延迟问题。PR 仅供预研，不合并。

## 加赛：吸附在分组旁（2026-12-12）

开始时间 2026-12-12 19:24:07，结束时间 19:54:05（`date` 取时；本报告定稿后即提交，提交时刻相差数分钟）。

### 做了什么

- 新增纯函数 `DockPlacement.Compute`（`DockPlacement.cs`）：输入吸附模式、目标可见矩形（拿不到时为 null 并附原因）、工作区、成员数，以及由调用方按 tokens.json 逻辑值乘 DPI 换算好的胶囊/面板/预览物理尺寸与间隔；输出选中的一侧、原因、胶囊/面板/预览三个物理矩形。函数不读文件、不调 Win32。规则：优先右侧（间隔逻辑 8 px，与目标边框同口径于 tokens 预览间隔），胶囊与目标垂直居中并夹回工作区，面板自胶囊左缘向右、预览在面板右外侧；右侧放不下翻左侧镜像；两侧放不下、目标最大化/最小化/全屏、拿不到目标退回屏幕边缘（与原摆法逐像素一致）。全屏判定为可见矩形等于所在显示器 Screen 矩形（最大化先按 IsZoomed 拦截）。
- 动画统一为胶囊→面板矩形插值（`DockView.Bounds(place, progress)`）：屏幕边缘模式右缘不动、右侧吸附左缘不动、左侧吸附右缘不动，自然得到向外展开；绘制按吸附侧区分胶囊图标条在左/右（`DockView.Draw` 增加 `DockSide` 参数，行区让开胶囊条的逻辑镜像）。预览放置同理向外（`DockPreview.Place` 按侧），保护 D 的预览/UIA 零调用逻辑未动。
- 设置项“吸附位置”（屏幕边缘/分组旁）在外观页分段控件，切换即保存并 `Changed()` 立即重摆。既有外观项为会话内状态、不落盘；为满足“重启后保留”，只把这一项以单文件形式存入 `%LOCALAPPDATA%\AdaptiveWM\debug\winui-stage\dock-anchor.txt`（`AnchorStore`，StackController.cs），启动时读回。
- 跟随选轮询不选事件钩子：现有 DispatcherQueueTimer 本来就每 10 ms 刷新前台成员，分组旁时每帧多读一次目标可见边框（`DwmGetWindowAttribute` 9 号，`TargetInfo`），变化才重写分层窗口，拖动中连续跟随、不闪烁不残留；空闲间隔在分组旁模式收紧到 50 ms（上限 100 ms 内），300 ms 要求有充足余量。理由：省掉为单目标维护 `SetWinEventHook` 线程与重注册随成员切换的复杂度，复用既有刷新节拍。
- 调试约定：每次摆位变化后把 `{"pid":…,"capsule":[…],"panel":[…],"preview":[…]}` 原子覆盖写入 `%LOCALAPPDATA%\AdaptiveWM\debug\dock-rects.json`（同目录临时文件 + Move 覆盖），两种模式都写；成员不足 2 隐藏时删文件让 driver 回退默认几何。每次摆位写一行 `dock-place` 日志：目标成员与矩形、侧（右/左/屏幕边缘）、原因、三个结果矩形。

### 验收结果

- 纯函数单元测试：`WinUIStage.exe --stack-tests <夹具目录>` 退出码 0。表驱动 10 例覆盖右侧有空间、右侧不够翻左侧、两侧不够退回边缘、目标已最大化退回边缘、无目标退回边缘、边缘模式、上下夹紧（顶/底）、DPI 100/125/150% 换算，另含插值左缘/右缘不动两项；期望矩形经独立复算核对无误。首轮该测试抓到 1 个真 bug：摆位函数在目标不可用原因非空却仍传入矩形时未退回边缘，已修复（不可用原因优先判退），复跑通过。原有 Run/Geometry 用例同时通过，故障注入用例（隐私零调用、旧回调、句柄复用、拒绝不重试）仍在其中。
- 屏幕边缘模式夹具回归：driver `run` 的 initial-order、wheel-accumulate、click-d-protected、rapid-leave-reenter、close-before-activate 五个 real 用例通过（2026-12-12 19:40 本机实测，退出码 0，D 预览/UIA 仍为 0，证据 `anchor-check.txt`）。wheel-disabled 未测：用例需先在设置页关滚轮，而 UIA 脚本拉起的 pwsh 子进程被系统拒绝（WinError 5，本会话基础设施问题），脚本兜底跳过并记录；滚轮开关逻辑本次未改，留待人工补验。
- 分组旁真机自测（模式经设置文件预置并重启坞确认生效；设置页分段控件的 UIA 实点同样被上述 pwsh 问题阻断，留待人工补验。每步以独立脚本按同一摆位规则复算期望并与 `dock-rects.json` 逐矩形核对）：
  1. `stack 600 300 900 600` 后 `driver.py dock-rects` 输出 `{"source": "dock-rects.json", "rects": {"capsule": [1501, 564, 1541, 628], "panel": [1501, 500, 1709, 692], "preview": [1717, 500, 2017, 680]}}`，与独立复算一致（目标可见右缘 1493 + 间隔 8）；`click-row B` 后 `expect-foreground B` 通过，再 `wheel -120` 切到 C 通过。
  2. `stack 1500 300 900 600` 后输出 `{"capsule": [1459, 564, 1499, 628], "panel": [1291, 500, 1499, 692], "preview": [983, 500, 1283, 680]}`，右侧放不下翻左侧，与复算一致。
  3. `maximize` 后输出 `{"capsule": [2520, 688, 2560, 752], "panel": [2352, 624, 2560, 816], "preview": [2044, 624, 2344, 804]}` 退回屏幕边缘；`restore` 后回到第 2 步左侧矩形。另杀坞重启后仍为分组旁矩形，确认设置保留。
  4. 跟随计时（`stack` 命令返回后轮询 `dock-rects.json` 胶囊与复算期望一致之时刻，交替 600,300 / 700,400）：首轮 9 次成功样本 [43.8, 1.5, 1.6, 1.6, 1.5, 27.7, 5.4, 1.7, 1.6] ms，第 10 次在 2 s 内未更新；从坞日志定位根因——写 `dock-rects.json` 的 `File.Move` 撞上 driver 高频读的共享冲突抛 `UnauthorizedAccessException`，且失败时已记 key 不再重试。修复（Move 重试 3 次、失败不记 key 次 tick 自动重试）后复测 10/10 成功，样本 [24.5, 5.9, 1.7, 1.8, 1.7, 1.7, 16.6, 1.6, 1.6, 1.5] ms，中位数 1.7 ms、最大值 24.5 ms（2026-12-12 19:48 复测）。多数样本约 1.6 ms 是因为更新在 `driver.py` 子进程（uv 启动耗时）运行期间已完成，命令返回时文件多已是新值。
- 仓库检查：`uv run ruff format --check .` 通过（233 文件），`uv run ruff check .` 通过（首轮验收脚本首行注释 1 处 E501，已缩短后复跑确认）；`uv run pytest -q` 两轮均为 1 failed、1673 passed、2 skipped、1 xfailed（321.49 s），唯一失败是既有 `test_m10_latency_budget_n5_and_n8`（n=8 最快 384.32 ms > 300 ms 预算，第二轮报告已记录跟踪，本次未触碰求解器与该测试）。

### 计时与记录

- 开始 19:24:07，结束 19:54:05，墙钟约 30 分钟；pwsh 商店版更新锁定/同容器互斥的间歇不可用约 15 分钟（约 19:28–19:44 多次拉起拒绝、19:46 恢复），按主管口径不计入 90 分钟，其余含两轮 pytest 约 11 分钟。主体提交 8ff8f4c 改动 11 文件 +821/-22（暂存时点 `git diff --cached --stat` 取数）。
- 编译与修复轮数：JIT 发布第 1 轮一次通过；纯函数测试首轮失败 1 次（摆位退回条件 bug：不可用原因非空时应优先退回），修复 1 轮后通过；真机跟随第 10 次超时定位为写文件共享冲突后不重试，修复 1 轮（重试+失败不记 key）后复测 10/10 通过。验收脚本自身另有两轮问题（控制台 GBK 编码、UIA 子进程启动被拒未兜底）各修复 1 轮，不计入产品代码修复。期间本会话 shell 的 pwsh 启动多次被系统拒绝（os error 5，商店版 PowerShell 更新与应用容器互斥），只能在间歇可用窗口执行命令，如实记录在此；该停用时段约 15 分钟不计入工时。
- 已知问题：跟随为 50 ms 轮询（分组旁空闲间隔），CPU 增量未单独计量；全屏判定用“可见矩形等于显示器 Screen 矩形”近似，无边框全屏若矩形略小于屏幕可能不退回；预览在摆位侧放不下时仅平移夹回工作区，可能与面板重叠（规则只按面板宽判放不下）；吸附间隔复用 tokens 预览间隔（逻辑 8 px），tokens.json 无独立键；多显示器与 125%/150% 真机未测（纯函数已覆盖换算）。
- 本项改动最费劲的地方：摆位纯函数本身最快，费时的是真机链路前置条件——设置页分段控件的 UIA 定位、`driver.py click-row` 需 dock 已展开、守卫改以 dock-rects.json 为准后的时序，以及反向摆法下展开动画前半程胶囊条占位的镜像细节。框架侧（既有 Segments、DispatcherQueueTimer、DWM 互操作）基本直接复用；另有本会话 pwsh 启动间歇被系统拒绝（os error 5），每轮验证都要等启动窗口，放大了实测成本。
