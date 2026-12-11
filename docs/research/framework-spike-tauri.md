# 框架预研 · Tauri 2（任务 71）

2026-12-12 · Demo 在 `scripts/spikes/tauri-stage/`，任务书见 [71-tauri-spike.md](../tasks/71-tauri-spike.md)。所有数字来自本机 Release 构建的自动化实测（`scripts/measure.ps1`），做不到的写“未验证”。与任务 72（WinUI 3）同口径，汇总由主管写。

## 0. 结论（先看这里）

| 项 | 数据 |
| --- | --- |
| M1 冷启动到托盘 | 中位数 **52 ms**（5 次：58 / 52 / 43 / 51 / 101） |
| M2 常驻内存（舞台层预热，设置未开） | **81.9 MB**（进程树 7 个进程）；预热 + 隐藏时压低（`warm-low`）**8.3 MB**；按需创建 **1.6 MB** |
| M3 热键 → 首帧（预热） | p50 **5.4 ms** / p95 24.8 ms（第 1 次 24.8，之后 5–9 ms）；`warm-low` p50 8.9 / p95 21.0；**按需创建 p50 544 / p95 573 ms** |
| M4 热键 → SetWindowPos | p50 **3.2 ms** / p95 12.9 ms |
| M5 帧间隔（165 Hz） | 无粒子与 4000 粒子 p50 均 6.1 ms、p95 6.2 ms；4000 粒子 p99 最差 12.1 ms，掉帧 2–21 次/990 帧 |
| M6 CPU / GPU | 无粒子 CPU **10–12 %**；4000 粒子 CPU **56–61 %**（单核 = 100 %）；GPU（进程树计数器）≤ 0.8 % |
| M7 设置窗口 | 预热后首开 **165 ms**，再开 154 / 164 ms；冷启动（进程里无 WebView2）**574 ms**；开时 +28 MB，关 10 s 后回落到 +6 MB |
| M8 体积 | 单个 exe **3.3 MB**（前端已嵌入）；另需系统 WebView2 运行时 **约 1.15 GB**（本机 158.0.4370.61，Win11 自带 / 常驻） |

补测（§8）：**WebGL 变体 4000 粒子 CPU ≈15 %（Canvas2D ≈58 %）；提交内存 warm 190 MB / warm-low 166 MB（8 MB 只是工作集）；点击穿透与前台不变已实测通过。**

一句话判断：**Tauri 在“舞台层预热常驻 + 设置窗口”这套场景下性能完全够用（首帧 5 ms、无掉帧、体积 3.3 MB），代价是预热状态下 82 MB 的 WebView2 进程树，必须用 `MemoryUsageTargetLevel` + 隐藏可见性把空闲内存压到 ~8 MB；前端自由度最高，后端（Rust + windows crate）能写但互操作代码量不小。**

## 1. 做了什么

- Rust 后端（`src-tauri/src`，约 620 行）：托盘（Tauri `tray-icon`）、全局热键（自己的线程 + `RegisterHotKey`，不用插件，原因见 §6）、前台窗口排布与撤销栈（`windows` crate）、舞台层窗口管理、设置窗口 + Mica/Acrylic（`window-vibrancy`）。
- 前端（`src`，约 305 行 TS/TSX + 66 行 CSS）：舞台层 **Canvas2D**（`index.html`，不带 React）；设置窗口 React + TypeScript（`settings.html`），令牌集中在 `src/settings/tokens.css`（舞台层线稿色在 `src/tokens-stage.ts`），组件里没有颜色/字号字面量。
- 测量脚本（`scripts/*.ps1`）：自己生成靶窗口（WinForms，橙红底色）、`SendInput` 发 `Ctrl+Alt+F11/F12/F10`、进程树内存 / CPU / GPU、测量互斥锁。**发热键前强制核对前台 hwnd 等于靶窗口 hwnd，不一致立即中止。**
- 舞台层选型：**Canvas2D，没用 PixiJS / WebGL**。动画是少量矩形 + 4000 个字符精灵，Canvas2D 的 `drawImage` + 预渲染图集就够；PixiJS 会多 ~400 KB 前端体积与一层抽象，而这次测到的瓶颈（4000 粒子时 JS 主线程约 60 % 单核）更像是逐粒子 `globalAlpha` + `drawImage` 调用本身，换 WebGL 批绘大概能压下去，但**未验证**。
- 三种舞台策略用 `--stage-mode warm | warm-low | ondemand` 切换：
  - `warm`：启动即建隐藏窗口，只 `hide/show`；
  - `warm-low`：同上，隐藏时 `ICoreWebView2Controller.IsVisible=false` + `ICoreWebView2_19.MemoryUsageTargetLevel=LOW`，显示前恢复；
  - `ondemand`：热键时现建窗口，动画结束 `destroy`。
- 其他参数：`--particles N`、`--metrics <jsonl>`、`--material mica|acrylic|none`（测量用）。`Ctrl+Alt+F10` 打开设置窗口，仅为让测量脚本能自动打开（托盘菜单同样能开）。

## 2. 测试环境

RTX 4080 Laptop，2560×1440，显示器实际刷新约 **165 Hz**（`requestAnimationFrame` 间隔 6.1 ms；与 #101 记录的 164.958 Hz 一致。**WMI `CurrentRefreshRate` 报 240，与实测不符，未采用**）；Windows 11 build 26300；Rust 1.100.1；Node 24.15；WebView2 158.0.4370.61；Tauri 2.13.0、wry 0.58、window-vibrancy 0.8、`windows` 0.62。测量在日常桌面（Orca、浏览器同时开着）下进行，持有 `G:\Temp\awm-spike-measure.lock`；与任务 72 互斥。

## 3. 测量明细

### M1 冷启动到托盘

进程创建前取墙钟 → 应用在托盘创建后写 `tray_ready` 时间戳。5 次：57.7 / 52.2 / 42.7 / 51.3 / 100.8 ms，中位数 52.2 ms（第一次含冷磁盘缓存，最后一次 100 ms 为偶发抖动）。启动路径里舞台窗口是托盘之后才建的，所以托盘就绪不含 WebView2 初始化。

### M2 常驻内存（启动 30 s 后，Private Working Set，`Win32_PerfFormattedData_PerfProc_Process.WorkingSetPrivate`）

| 策略 | 合计 MB | 明细（MB） |
| --- | --- | --- |
| `warm`（预热常驻） | **81.9** | 主进程 5.7；msedgewebview2 ×6：32.9 / 2.1 / 19.0 / 6.9 / 3.2 / 12.1 |
| `warm-low`（隐藏 + 低档） | **8.3** | 主进程 5.8；msedgewebview2 ×6：0.4 / 2.1 / 0 / 0 / 0 / 0 |
| `ondemand`（按需创建，空闲时无窗口） | **1.6** | 只有主进程 1.6，WebView2 进程全部不存在 |

注意：`warm-low` 的下降是 **工作集被回收（trim），不是进程被销毁**：6 个 WebView2 进程仍在，下一次显示要把页面换回来。提交内存（commit）和 GPU 显存未测。

### M3 热键 → 舞台层首帧（`WM_HOTKEY` 到页面第一次 `requestAnimationFrame` 回调，同机墙钟，10 次）

| 策略 | p50 ms | p95 ms | 10 次明细 |
| --- | --- | --- | --- |
| `warm` | **5.4** | 24.8 | 24.8, 5.1, 5.3, 5.9, 6.1, 8.6, 5.5, 5.3, 5.4, 5.2 |
| `warm-low` | 8.9 | 21.0 | 21.0, 8.9, 9.5, 8.3, 12.4, 9.2, 7.0, 9.2, 7.3, 8.2 |
| `ondemand`（每次都是“未预热”） | **544** | 573 | 573, 547, 544, 547, 538, 529, 556, 544, 555, 542 |

- 口径含义：起点 = 热键线程取到 `WM_HOTKEY`；终点 = rAF 回调内取时间。此口径含 SetWindowPos（M4）、显示窗口、Tauri 事件 IPC。另记了第二次 rAF（首帧内容已提交的上界），p50 分别为 8.9 / 15.0 / 549.5 ms。
- **预热每次约多出 3.5 ms 的代价来自 `warm-low`**（恢复可见性与内存档位），第一次（≈21–25 ms）是首次从隐藏到显示的一次性开销。
- “未预热的首次”：按需创建没有“首次比后续慢”的现象（每次都是现建，WebView2 浏览器进程因此也每次重启），所以 10 次全部可视为未预热，p50 544 ms。预热策略下进程刚启动 ~0.6 s 内热键会因页面未加载而被跳过（日志记“窗口尚未预热完成”，实际更严谨的做法是排队，Demo 未做）。

### M4 热键 → SetWindowPos 完成（含取前台、读 DWM 边框、压撤销栈）

`warm`：p50 3.2 / p95 12.9 ms（首次 12.9，其余 2.4–6.3）；`warm-low` p50 3.0 / p95 4.3；`ondemand` p50 3.1 / p95 3.9。三种策略一致，说明与舞台层无关。

### M5 / M6 动画帧间隔、CPU、GPU（`warm`，每档 3 次，6 s 动画，刷新 164.96 Hz，掉帧阈值 9.09 ms）

| 档 | 帧数 | p50 | p95 | p99 | 掉帧 | CPU %（单核=100） | GPU % |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 无粒子 ×3 | 990 / 990 / 990 | 6.1 | 6.2 | 6.2 | 0 / 0 / 0 | 9.7 / 10.6 / 11.6 | 0 / 0 / 0 |
| 4000 粒子 ×3 | 988 / 985 / 969 | 6.1 | 6.2 | 6.2 / 6.3 / 12.1 | 2 / 5 / 21 | 57.1 / 61.4 / 55.9 | 0.2 / 0.7 / 0 |

- 帧间隔是页面 rAF 间隔，**透明全屏窗口（2560×1440，Canvas2D）稳定跑到显示器刷新率**；与 #101 对比：Qt Quick 4000 字符 CPU 约 25 %、QPainter 约 58 %，**Tauri Canvas2D ≈ 58 %（与 QPainter 同档，约为 Qt Quick 的 2.3 倍）**。无粒子时 10–12 %。
- GPU%：用 `\GPU Engine(*)\Utilization Percentage` 对进程树 pid 求和（含 WebView2 GPU 进程）。≤ 0.8 %，与 #101 同量级；DWM 合成本身的开销不在内，和 #101 一样不单独统计。
- “渲染循环必须停”：动画结束页面不再请求 rAF，并清空画布、隐藏窗口。结束后 2 s 再量 5 s 的空闲 CPU：大多数次为 0 %，偶发 0.3–4.7 %（一次 `warm` 无粒子的后台收尾，一次 4000 粒子 0.31 %），**页面帧数在动画结束后为 0（rAF 计数停在 6 s），空闲偶发 CPU 属于 WebView2 隐藏后的收尾，不是渲染循环**。该判断依据是帧计数与 CPU 采样，未用 ETW 逐帧验证。
- 第一次全量测量曾误用 WMI 的 240 Hz 算掉帧阈值，掉帧数偏高，已按 164.96 Hz 重测，上表为重测值。

### M7 设置窗口

| 场景 | 打开→可见 ms | 内存（进程树 MB） |
| --- | --- | --- |
| 预热状态，空闲 | — | 84.3 |
| 第 1 次打开 | **165.5** | 112.6 → 关闭 10 s 后 90.2 |
| 第 2 次打开 | **153.8** | 112.8 → 90.1 |
| 第 3 次打开 | 163.9 | 111.4 → 91.5 |
| 冷启动（`ondemand`，进程里没有 WebView2） | **573.9** | 89.2 → 关闭 10 s 后 **4.1** |

“可见”= 页面连续两次 rAF 后 Rust 收到通知并 `show()`（窗口先隐藏建出，避免白闪）。关闭即 `destroy`；预热状态下回落约 22 MB，仍比打开前高 6 MB（共享的 WebView2 浏览器进程缓存）；若进程里没有其他 WebView，关掉后回到 4.1 MB（所有 WebView2 进程退出）。

### M8 分发体积

- `awm-tauri-spike.exe`：**3 457 536 字节（3.3 MB）**，前端 `dist/` 已通过 `custom-protocol` 嵌进去，release 配置 `opt-level="s"`、LTO、`strip`、`panic=abort`。没有其他需要分发的文件。
- 运行时依赖：**系统 WebView2 Evergreen 运行时**（Win11 自带；本机 158.0.4370.61，目录约 **1151 MB**，是系统共享的，不随应用分发）。Win10 无运行时需引导安装（evergreen bootstrapper 约 1.5 MB，**未测**）。
- 没有做安装包 / 签名，**未验证**。

### M9 材质（Win11 build 26300）

截图在 `%LOCALAPPDATA%\AdaptiveWM\debug\tauri-{mica,acrylic,none}.png`（未提交）。窗口无边框 + 透明 WebView，`window-vibrancy` 应用材质：

- **Mica**：可见，深灰近纯色（暗色主题下的 Mica），无黑底、无白边，窗口圆角与系统阴影正常，卡片 14 px 圆角、1 px 描边正常。
- **Acrylic**：可见，且**确实透出背后的橙红色靶窗口并带模糊**，与 #101 在这台机器上 DWM 系统 backdrop 的 Acrylic 不透色的发现不同——`window-vibrancy` 的 Acrylic 走的是旧的 `SetWindowCompositionAttribute` accent 路径，所以能工作（和 #101 的 `--legacy` 结论一致）。代价：这条路径文档外（非公开 API），后续系统版本可能变。
- **None**（透明窗口 + 半透明玻璃色）：只有设计令牌的半透明灰，看到背后窗口，无模糊。
- **拖动是否卡顿**：**未验证**。自动化没有可靠的拖动输入手段；渲染循环不跑时 DWM 合成与窗口移动无关，真机请手动拖动设置窗口两种材质各 10 s 复核。

### M10 开发体验

| 项 | 数据 |
| --- | --- |
| 代码行数 | Rust 620（`src-tauri/src` 6 个文件）；TS/TSX 305；CSS 66；PowerShell 279（测量与靶窗口） |
| 工具链安装 | `winget install Rustlang.Rustup --scope user` **失败**（“找不到适用的安装程序”，约 57 s 后退出）；改用官方 `rustup-init.exe -y --default-toolchain stable --profile minimal`，下载 3 s、安装 **164 s**（rustc 1.100.1）；`npm install` 数秒 |
| 首次构建 | `cargo build --release`（含全部依赖 ~400 crate）**108 s**；`npm run build`（tsc + vite）**1.9 s** |
| 增量构建 | 只改 Rust：**48–103 s**（LTO + `opt-level=s` 要重新链接整个二进制；机器上另一个任务同时在编译时偏慢）；只改前端要重新嵌入，同样触发 Rust 重编。开发期用 `tauri dev`（未试）才有热更新 |
| 编译警告 | 初版 2 条（未用变量、未用 `BOOL`），已清 |

遇到的坑：

1. **Windows 下在主线程回调里同步建窗口会死锁**（Tauri 文档），设置窗口因此在新线程里建、舞台层按需创建用 `run_on_main_thread`。
2. **关掉最后一个窗口默认退出进程**，托盘常驻必须在 `RunEvent::ExitRequested` 里 `prevent_exit()`。
3. **全屏透明穿透窗口不能只靠 Tauri 选项**：不抢焦点要自己加 `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`；穿透用 `set_ignore_cursor_events(true)`。
4. WebView2 的可见性与内存档位 `ICoreWebView2_19::SetMemoryUsageTargetLevel` 不在 Tauri API 里，要 `with_webview` 拿到原生控制器，依赖 `webview2-com` 与 `windows` crate 版本必须和 Tauri 内部用的一致（0.39 / 0.62）。
5. `requestAnimationFrame` 的时间要与 Rust 比，只能用 `performance.timeOrigin + now()` 的墙钟，精度够用（亚毫秒）。
6. PowerShell 脚本里：`powershell -File` 传 `-Only M1,M2` 会变成一个字符串；中文脚本必须 UTF-8 **带 BOM**，否则 Windows PowerShell 5.1 按 ANSI 读崩；`Start-Process -WindowStyle Hidden` 会把子进程的 WinForms 窗体也隐藏；`FindWindow` 在本环境返回 0，改用 `Process.MainWindowHandle`。

需要写底层互操作的地方：前台窗口排布、DWM 边框补偿、撤销栈、`RegisterHotKey` 消息循环、窗口扩展样式、WebView2 内存档位——**约 360 行 Rust（win32 / hotkey / stage 三个文件）**，全部是 `windows` crate 的 unsafe 调用，类型安全程度比 `ctypes` 好、比 C# 的 P/Invoke 稍啰嗦（要手动构造 `RECT`、`MONITORINFO`、字符串缓冲区）。

“后续加功能是否顺手”：界面层与舞台层（TS）迭代很顺手，热更新与生态（组件、动画库）都是 Web 一线水平；后端新增 Win32 功能每次都要查 `windows` crate 的特性开关（`Cargo.toml` 里按模块列 feature）并写 unsafe，编译慢（48 s+）是日常摩擦。**`src/` 里 Python 现有的 UIA / 截图 / 视觉模型这些能力在 Rust 里没有同等成熟的库，重写成本要单列评估**（本次未评估）。

## 4. 手动验收（交真机复核）

自动化已覆盖（靶窗口是 WinForms 窗体，不是用户窗口）：

- [x] 热键后靶窗口从 `[700,200,1600,900]` 落到工作区左 1/3（`[0,0,853,1392]`，2560 / 3 = 853，高度扣任务栏）；`Ctrl+Alt+F12` 后还原到原矩形，日志 `showCmd=1 结果=成功`。
- [x] 动画期间前台窗口仍是靶窗口（热键 1 s 后核对 hwnd 未变）。
- [x] 日志格式：`时间 排布 hwnd=0x… 进程=… 原矩形=… 目标矩形=… 落位后可见=… 结果=成功|跳过 原因=…`，在 `%LOCALAPPDATA%\AdaptiveWM\debug\tauri-spike.log`。

**需要用户真机确认（未自动化）：**

- [ ] 用记事本作真实目标：落在左 1/3、撤销还原（含窗口被最大化时的路径：先 `ShowWindow(SW_RESTORE)`，撤销再 `SW_SHOWMAXIMIZED`——这条没测）。
- [x] 舞台层期间鼠标点击能穿透（补测，见 §8.1）。
- [ ] 前台是桌面 / 任务栏 / 最小化窗口 / 本程序自己的窗口时只写日志不动：这四条分支靠代码，未逐一触发，只触发过“没有前台窗口以外”的正常路径与一次“排布到自己工具的控制台”（见 §5）。
- [ ] 拖动设置窗口的流畅度（M9）。
- [ ] 分辨率之外的 DPI：本机缩放 100 %，**150 % / 混合 DPI 未验证**。

## 5. 已知问题与事故说明

- **误动窗口一次**：脚本调试早期，靶窗口因 `powershell -File` 被执行策略拦截没有启动，脚本当时没有“前台必须是靶窗口”的检查，`Ctrl+Alt+F11` 作用在了当时的前台窗口——我自己这个工具会话的 `pwsh.exe` 控制台窗口（hwnd `0x2095c`，原矩形 `[260,140,1320,885]`），日志为“成功”；之后 `Ctrl+Alt+F12` 撤销时该窗口已不存在，日志为“跳过 原因=窗口已不存在”。不是用户的窗口。此后脚本加了强制检查：`Set-TargetForeground` 失败或前台 hwnd ≠ 靶窗口 hwnd 立即抛错中止，不再发热键。
- 预热窗口页面未加载完时（启动后约 0.6 s 内）热键会被跳过，没做排队。
- 舞台窗口固定建在主显示器；热键目标在另一块显示器时动画位置不对（未处理，单屏 Demo）。
- 函数超长：`win32::arrange_left_third` 约 47 行（> 40，< 60，是“取窗口→压栈→落位→日志”的一条线，未再拆）；其余函数 ≤ 40 行，单文件最长 206 行。
- `warm-low` 的 6 个 WebView2 进程仍在，只是工作集被 trim；系统内存紧张或被压缩后行为未测。
- `tauri dev` 热更新、安装包、代码签名、自动更新：未做。

## 6. 取舍说明

- 热键：用 `windows` crate 自己 `RegisterHotKey` + 独立线程消息循环，而不是 `tauri-plugin-global-shortcut`。原因：M3 的起点要在收到 `WM_HOTKEY` 的那一刻取，插件会多一层事件转发；代价是自己写 ~35 行 Win32。生产里用插件更省事，起点误差预计在亚毫秒到数毫秒，**未对比**。
- 托盘：用 Tauri 自带 `tray-icon`，够用。
- 材质：`window-vibrancy`（Mica 与旧路径 Acrylic）；没直接调 DWM API。

## 7. 复现

```powershell
cd scripts/spikes/tauri-stage
npm install; npm run build
cd src-tauri; cargo build --release --features custom-protocol; cd ..
# 自动化测量（持有 G:\Temp\awm-spike-measure.lock）；-Only 可选 M1,M2,M3,M5,M7,M7cold
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\measure.ps1 -Only M1,M2,M3,M5,M7,M7cold -Out result.json
# 冒烟（靶窗口 + 一次排布与撤销）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke.ps1
```

## 8. 补测（主管复核后追加，同一分支）

补测用的是**修过一处缺陷后的新二进制**（§8.1），所以补测里重跑的 canvas M3（warm）p50 为 6.9 ms，比 §3 的 5.4 ms 略高：同一套代码、不同时间的机器负载差异，量级不变；§3 其余数字用旧二进制测得，未重测。

### 8.1 鼠标穿透与前台不变（`scripts/clickthrough.ps1`，只点测量脚本自己的靶窗口）

流程：靶窗口置前台 → `Ctrl+Alt+F11` → 动画 2 s 时：取前台 hwnd、枚举本进程可见窗口、在靶窗口中心用 `WindowFromPoint` 取点、`SendInput` 发一次真实左键点击（靶窗口 `MouseDown` 写文件）→ 动画结束后再取前台 hwnd。两种渲染器各一次：

| 渲染器 | 舞台窗口（2 s 时可见） | WindowFromPoint 命中 | 靶窗口收到点击 | 前台 hwnd 前 / 中 / 后 |
| --- | --- | --- | --- | --- |
| Canvas2D | 2560×1440，扩展样式 `0x80801b8` | **靶窗口**（点 426,700） | **是**（`click 425,669`） | 不变 |
| WebGL | 同上 | **靶窗口** | **是** | 不变 |

- **发现并修掉一个缺陷**：第一次补测时舞台窗口扩展样式是 `0xc0138`，**缺 `WS_EX_NOACTIVATE`、`WS_EX_TOOLWINDOW`，还多了 `WS_EX_APPWINDOW`**——`show()` 之后 tao 把建窗时设的样式改回去了。当时点击仍能穿透、前台也没变（`WS_EX_TRANSPARENT` 在，且前台锁帮了忙），但“不抢焦点 / 不进 Alt+Tab”其实没保证。修法：显示前后各设一次（`apply_no_activate`），修后样式 `0x80801b8`（含 NOACTIVATE / TOOLWINDOW / TRANSPARENT / TOPMOST，无 APPWINDOW）。
- 限制：只测了前台为靶窗口的情形；点击的是靶窗口中心，没测舞台层覆盖在别的应用上的点击；本机 DPI 100 %，`WindowFromPoint` 坐标未做 DPI 换算。

### 8.2 M2 补提交内存（Private Bytes，进程树之和；括号为各进程 `工作集(专用)/Private Bytes`，MB）

| 策略 | Private WS 合计 | **Private Bytes 合计** | 明细（主进程；6 个 msedgewebview2） |
| --- | --- | --- | --- |
| `warm` | 82.4 | **190.5** | 5.7/7.6；32.7/43.9，2.1/3.6，19.1/94.4，7.1/12.2，3.2/7.8，12.5/21.0 |
| `warm-low` | 8.2 | **166.1** | 5.7/7.7；0.4/35.9，2.1/3.6，0/77.3，0/12.0，0/7.8，0/21.8 |
| `ondemand` | 1.6 | **2.1** | 1.6/2.1；无 WebView2 进程 |

结论：**`warm-low` 的 8 MB 只是工作集被回收；提交内存仍有 166 MB，只比 `warm` 的 190 MB 少 24 MB（约 13 %）**。要说“舞台层预热后常驻内存”，诚实数字是 **82 MB（工作集）/ 190 MB（提交）**，`warm-low` 把物理内存压力降下来，但并没有把进程和它们的提交量去掉。只有 `ondemand` 真正回到 2 MB，代价是 M3 544 ms。

### 8.3 `warm-low` 隐藏 5 分钟后再显示（M3；各 2 轮，每轮重启后空等 300 s）

| 轮次 | 首帧 ms | 第二帧 ms | 显示前 WS / PB | 显示后 WS / PB |
| --- | --- | --- | --- | --- |
| 1 | 30.5 | 36.2 | 42.5 / 171.1 MB | 47.0 / 240.6 MB |
| 2 | 31.0 | 33.2 | 45.0 / 173.5 MB | 47.8 / 258.9 MB |

- 对照：`warm-low` 短暂隐藏后（§3）p50 8.9 ms。**空闲 5 分钟后首帧约 30 ms（修缺陷前的二进制先测过一次，两轮 20.3 / 19.9 ms；两批都在 20–31 ms 量级）**，慢 2–4 倍，仍远低于 100 ms 预算；显示一次后提交内存回升约 70–85 MB。
- 注意 `warm-low` 在 5 分钟时工作集已回到 42–45 MB（§3 在 30 s 时为 8 MB）：WebView2 即使在低档下也会逐步把页面带回，8 MB 不是稳态。

### 8.4 WebGL 变体（`--renderer gl`，Canvas2D 保留为默认 `--renderer canvas`）

选型：**原生 WebGL2 实例化绘制，没用 PixiJS**。图元只有 ~60 个矩形和 4000 个同图集的字符精灵，一个 `drawArraysInstanced` 画全部矩形、一个画全部粒子即可；粒子的飘移、淡入淡出、字符轮换全部在顶点着色器里按时间 uniform 算，每帧 CPU 只上传矩形数据（~480 B）+ 几个 uniform。PixiJS 会多出约 400 KB 前端体积与一层场景图，而这里不需要场景管理；代价是自己写 ~150 行着色器与缓冲区代码（`src/stage-gl.ts`）。与 Canvas2D 版的唯一差异：铅笔的 ±0.12° 抖动没做（每条边最多 ≈4 px 偏移）。着色器在页面加载时编译（预热）。截图见 `%LOCALAPPDATA%\AdaptiveWM\debug	auri-gl-stage.png`（未提交）。

**M3（warm，10 次）**：p50 **6.9 ms** / p95 16.4 ms（首次 16.4，其余 5.9–7.8）；同批 Canvas2D p50 6.9 / p95 15.0——**首帧与渲染器无关**（瓶颈在窗口显示与 IPC，不在绘制）。M4 p50 2.7 ms。

**M5 / M6（刷新 164.96 Hz，每档 3 次）**：

| 档 | 帧数 | p50 / p95 / p99 ms | 掉帧 | CPU %（单核=100） | GPU % |
| --- | --- | --- | --- | --- | --- |
| WebGL 无粒子 | 990 ×3 | 6.1 / 6.2 / 6.2 | 0 / 0 / 0 | 11.6 / 13.4 / 12.7 | 0 / 0 / 0 |
| WebGL 4000 粒子 | 990 / 990 / 989 | 6.1 / 6.2 / 6.2 | 0 / 0 / 1 | **13.3 / 12.6 / 18.4** | 1.1 / 0 / 0.8 |
| （对照）Canvas2D 4000 粒子 | 988 / 985 / 969 | 6.1 / 6.2 / 6.2–12.1 | 2 / 5 / 21 | 57.1 / 61.4 / 55.9 | 0.2 / 0.7 / 0 |

结论：**WebGL 把 4000 粒子的 CPU 从 ≈58 % 降到 ≈15 %（约 1/4），p99 稳在 6.2 ms，掉帧基本为 0；粒子数几乎不影响 CPU（无粒子 12 % → 4000 粒子 15 %）**。GPU 利用率（进程树计数器，含 WebView2 GPU 进程）仍 ≤ 1.1 %，与 Canvas2D 同样是“看不出来”的量级。GPU% 的口径与 #101 / 任务 72 一致，但计数器只统计到 GPU 引擎时间，DWM 合成不在内。
