# WinUI 3 + .NET 10 框架预研（任务 72）

2026-12-12 · [任务书](../tasks/72-winui-spike.md) · [Demo](../../scripts/spikes/winui-stage/)

**WinUI 3 适合继续评估设置界面。当前 CPU 分层舞台不构成整套重写的性能理由。** Native AOT 把托盘就绪中位数从 132.35 ms 降到 64.98 ms，空闲私有工作集从 31.94 MiB 降到 28.12 MiB。4000 粒子的舞台仍消耗约 35–39% 单核，正式样本的帧间隔 p95 为 9.25–9.98 ms。PR #101 的 Qt Quick 同规格时间轴样本为 19–26% 单核和 p95 7.71–8.88 ms，且它需要处理的舞台粒子为字符精灵。WinUI 独立设置进程可回收窗口进程的私有工作集，但首开和重开均约半秒。

## 架构与测量条件

- Windows 11 build 26300.9818，RTX 4080 Laptop，活动桌面 2560×1440、165 Hz。刷新率读自 `EnumDisplaySettingsW` 当前显示模式。WMI 的显卡属性在此机器返回 2560×1600、240 Hz，所以用它会错算掉帧阈值。
- Release x64，.NET SDK 10.0.403，Windows App SDK 稳定版 2.7.2，Windows SDK 22621。托盘、Win32 后端和舞台常驻于一个进程。设置窗口默认同进程，`--split-settings` 可开启独立进程实验。两种模式用相同的 WinUI 3 设置窗口实现。无 WebView2，也未引入 WinUIEx 或 CommunityToolkit。
- 托盘用 `Shell_NotifyIconW`，全局快捷键用 `RegisterHotKey`。进程入口启用 Per-Monitor V2。排布先保存 `WINDOWPLACEMENT` 和窗口矩形，再补偿 DWM 隐形边框，用一次 `SetWindowPos` 将可见边界放进工作区左 ⅓。应用若约束尺寸导致落位偏差，日志会写实际矩形并立即尝试还原。撤销核对进程和窗口类后恢复矩形与 `showCmd`。
- 舞台是独立的无激活 Win32 分层窗口，组合使用 `WS_EX_LAYERED`、`WS_EX_TRANSPARENT`、`WS_EX_NOACTIVATE`、`WS_EX_TOOLWINDOW`。预热时创建隐藏 HWND 和可复用的 32 位预乘 Alpha DIB，播放时 CPU 写线稿到 DIB，`UpdateLayeredWindow` 提交给 DWM。此方案直接实现跨进程鼠标穿透，也避免 WinUI 设置窗口的关闭生命周期影响舞台。每帧提交整张 14.06 MiB 位图。它测的是可用的 CPU 分层路线，DirectComposition 或 GPU 形状绘制的表现仍待测。[Microsoft Win32 分层窗口说明](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#layered-windows)
- 舞台沿用 PR #101 的 6 秒时间轴，80 px 网格逐线铺开，0.6 秒丁字尺滑入，1.4 秒开始每边 0.55 秒描线，3.6 秒窗口幻影落下，4.4 秒撤尺，5.2 秒整体淡出。压测用固定随机种子，4000 条线段在 1.0–1.6 秒入场，各持续 4.2 秒。Qt Quick 的粒子是字符精灵，画面成本存在差异。动画结束隐藏 HWND 并停止派发下一帧。
- 测量脚本持有 `G:\Temp\awm-spike-measure.lock` 才启动隔离靶。靶窗口由独立 PowerShell 进程运行 WinForms 消息循环，避免测量轮询阻塞 `SetWindowPos`。Demo 以 `--fixture-pid` 启动，快捷键只允许动该进程的窗口。每轮用 `SendInput` 发送 F9 和 F10，读取 DWM 可见矩形对照，并检查舞台结束已隐藏。脚本收尾退出 Demo 和隔离靶并恢复原前台与光标。
- M1 以启动进程前的 QPC 到托盘图标添加成功为间隔，5 个全新进程，保留 Windows 文件系统缓存。M2 取进程启动 30 秒后的 `WorkingSetPrivate`，通过父进程 ID 累加样本中整棵进程树。内存与体积使用 MiB（1,048,576 字节）。
- M3/M5 的舞台计时点是 `UpdateLayeredWindow` 提交后 `DwmFlush` 返回。它包含合成等待，属于可重复的提交代理，无法定位每帧物理扫描到面板的时刻。M4 从 `WM_HOTKEY` 的窗口过程入口到目标窗口的一次 `SetWindowPos` 返回。M7 从打开请求到一次 `CompositionTarget.Rendered` 且设置 HWND 已可见。首帧事件触发后立即退订。[WinUI CompositionTarget](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.media.compositiontarget)
- M5 使用 #101 的 nearest-rank 百分位，超过 250 ms 的空档另计，掉帧阈值为 1.5 个刷新周期（9.09 ms），同时列出 25 ms 预算超出的次数。M6 期间的进程 CPU 时间增量除以墙钟时间，单核满载为 100%。GPU 取进程树各 GPU 引擎的 Windows 格式化性能计数并求和，采样精度为整数百分比，排除系统 DWM。舞台样本中 Demo 的应用逻辑和渲染在同一进程。

## Release 实测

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
```

`Measure.ps1 -Smoke` 缩短样本数和等待时间，用于联通性检查。正式样本文件 `measure-20261212-002228.json`、逐操作 TSV 及材质截图均位于 `%LOCALAPPDATA%\AdaptiveWM\debug\winui-stage\`。测量脚本遇到超时会停止当前测量并保留已完成的结果。快捷键为 **Ctrl+Alt+F9 / Ctrl+Alt+F10**。

- 仓库检查 `uv run ruff format --check .` 和 `uv run ruff check .` 均通过。`uv run pytest -q` 为 1,674 passed、2 skipped、1 xfailed，`test_survey_ui.py` 发出 3 条 Qt 弃用警告。
- M10 构建计时采用两套独立中间目录。已有 NuGet 缓存的首次 Release publish，JIT 10.19 秒，AOT 19.09 秒。同源无改动、跳过 restore 再 publish，JIT 7.26 秒，AOT 9.84 秒。首次引入依赖时另观察到 NuGet 还原约 29.6 秒，受下载缓存和网络影响。
- M10 源码按物理行计（含空行与注释）为 C# 1,271 行（含 P/Invoke 测量夹具）、PowerShell 436 行、XAML 5 行（分段模板内嵌于 C#）、项目与 manifest XML 39 行。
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

> 在 `feat/72-winui-spike` 复核任务 72。按本报告的两条 `dotnet publish` 命令构建 JIT/AOT，再运行 `Measure.ps1`。以独立新建的记事本窗口验证 F9 落位、动画期间穿透和焦点、F10 还原。由托盘打开设置，分别核对 Mica、Acrylic、拖动、无障碍关闭按钮与退出清理。用 `--split-settings` 对照设置进程退出后的内存。系统 DPI 与多屏补测要记录物理目标矩形、实际 DWM 矩形及撤销结果。窗口操作改动限 `scripts/spikes/winui-stage/Native.cs` 和 `WindowArrange.cs`，界面与舞台改动限 Demo 内的设置与舞台文件，报告更新限本文件。合并前执行 `uv run ruff format --check .`、`uv run ruff check .`、`uv run pytest -q`。
