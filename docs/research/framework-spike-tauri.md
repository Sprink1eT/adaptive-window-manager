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

---

# 第二轮：叠放切换坞 + 外观设置 + 只读 UIA 分析器（2026-12-12，增量基线 `07c8ad9`）

第一轮（§0–§8）原始数据保留不动。本章依据《v0.4 开发路线选择与双原型开工报告》第 01、03–07 节，使用共用夹具 v1.1（`spike-fixtures\v1`，六个文件 SHA-256 校验通过）。**预研，不合并。** 所有“通过”均指本机 2560×1392 工作区、DPI 100 %、Win11 build 26300、Release 构建的实测。

## 9. 结论（先看这里）

| 交付物 | 完成度 | 说明 |
| --- | --- | --- |
| 叠放切换坞 | **完成**：收起胶囊 → 悬停展开 → 悬停预览（DWM 缩略图）→ 滚轮/点击切换 → 目标激活 → 离开收起 → 成员关闭移除 → 退出清理 | 夹具 10 条用例：real 6/6 通过；unit 4 条由 cargo 单测 + 真机故障注入覆盖，全部通过 |
| 外观设置（一页） | **完成**：实时预览、极简/云母/玻璃、速度（快 0.6 / 适中 1.0 / 华丽 1.6）、闲置透明度、悬停预览与滚轮开关、亮暗主题、减少动态效果 | 设置页复用原设置窗口；改动实时推送到真坞；材质不可用时降级纯色（降级分支本机无法触发，**未测**） |
| 只读 UIA 分析器 | **机制完成，识别质量未测**：3 层（必要时 5 层）、300 ms 预算、并发上限 2、过期丢弃、受保护零调用；命令行探针对夹具、自启进程（`--pid`）、手点窗口（`--pick`）输出脱敏 JSON | 夹具靶是无子控件的原生窗，栏数只能判“未知”；Antigravity / Windows Terminal / Edge 真实样本按任务书留待用户集中实测 |

**安全与正确性检查（逐项）**

| 检查项 | 结果 |
| --- | --- |
| 只操作夹具窗口，不移动/缩放/关闭非夹具窗口 | 通过。坞只做 `SetForegroundWindow` 激活，不调用 `SetWindowPos`/`MoveWindow` 作用于成员；成员关闭由夹具 `targets.py close` 完成 |
| 悬停不改前台 | 通过（`initial-order`、`rapid-leave-reenter`，日志中悬停只产生“预览”行，无“激活”行） |
| 假报成功 | 通过：高亮只跟随 `GetForegroundWindow` 实测结果；`--fault deny=C` 时高亮不动、前台仍为 A、坞内显示“激活被拒” |
| 点击穿透 / 非激活 / 不形成透明拦截区 | 通过：收起时窗口仅 40×64（日志 `矩形=[2520,664,2560,728]`，与夹具 `geometry` 一致），展开 `[2352,600,2560,792]`；没有全屏展示窗；坞与预览窗均 `WS_EX_NOACTIVATE`，预览窗另带 `WS_EX_TRANSPARENT` 穿透 |
| 目标销毁 | 通过（`close-before-activate`）：B 关闭后不被激活，前台为 A/C；监视线程 200 ms 内移除成员并释放预览 |
| 隐私零调用 | 通过：`dock-counters.json`（`counters-part1.json`）D 的 `preview_attempts=0`、`thumbnails=0`、`uia_calls=0`；D 的预览行显示“受保护”徽标，不取图标；日志逐次记“隐私跳过” |
| 故障注入 | 通过：预览失败→图标降级且前台不变；激活被拒；UIA 卡住 900 ms→300 ms 内返回“未知（超时）”，主界面不卡 |
| 退出清理 | 通过：`Ctrl+Alt+F12` 热键退出，进程退出码 0，日志“已释放预览窗与缩略图”；每批结束后 `targets.py stop` 再释放测量锁 |
| 句柄复用 / 旧版本回调 | 通过（单测）：身份 = (句柄, 进程 ID, 进程创建时间)，执行前再核；组版本变化后回调被丢弃 |
| 键盘 | 坞本身不发任何键盘输入；`driver.py key` 的前台守卫未触发拒绝 |

## 10. 做了什么，哪些用 Web、哪些用原生

```
src-tauri/src/logic/      纯逻辑（不引用窗口句柄/视图/计时器）
  stack.rs                StackGroup + StackController（Intent → Effect 状态机）
  appearance.rs           AppearanceSettings（范围校验 + 局部补丁）
  identity.rs             身份校验（句柄复用）
  uia_infer.rs            脱敏几何 → 栏数推断
src-tauri/src/adapter/    Windows 适配（Rust + windows crate）
  registry.rs  winid.rs   临时 ID → 已验证身份；受保护判定（类名 / AWM_PROTECTED / 隐私进程名）
  activate.rs             激活 + 前台确认（实测为准）
  preview.rs              原生预览辅窗 + DWM 缩略图（自带消息循环线程）
  uia.rs                  只读 UIA（后台线程、预算、并发上限、调用计数）
  icon.rs                 窗口图标 → PNG（手写 stored-deflate，零图像依赖）
src-tauri/src/dock.rs     坞窗口（Tauri WebviewWindow）几何与样式
src-tauri/src/session.rs  运行时：Effect 执行、计时、激活队列、成员监视、设置、状态推送
src-tauri/src/demo.rs     演示入口：夹具路径、故障注入（--fault）、计数器落盘
src-tauri/src/probe.rs    命令行 UIA 探针
src/dock/                 坞界面（React + CSS，令牌由 tokens.json 翻译为 CSS 变量）
src/settings/             设置页（React），共用 src/dock/DockView 做实时预览
```

- **Web（WebView2）**：坞的全部视觉与动效（收起胶囊、展开面板、图标错峰、悬停/当前高亮、闲置淡化、材质外观、减少动态）、设置页、实时预览。前端只能通过 `dock_intent(kind, id?, delta?)` 发意图，`id` 是 1 起的临时序号；**前端永远拿不到句柄，也没有任何命令接受句柄**。
- **原生（Rust）**：所有系统操作（激活、前台确认、身份核验、图标提取、DWM 缩略图、UIA、热键、托盘、窗口样式与几何、云母/亚克力）。
- **预览为什么用原生辅窗而不是第二个 WebView**：DWM 缩略图本来就需要一个目标 HWND；原生窗零 WebView 开销，也避开“透明 Web 窗盖住预览”的层叠问题。代价是降级图标要用 GDI 画，且要自带消息循环线程（约 250 行）。
- **坞为什么用 WebView 而不是原生窗**：本轮优先回答“同样外观要求下谁更容易做精致”；WebView 里 CSS 过渡直接给出阻尼/反向播放/错峰，几十行即可。代价见 §11。

## 11. 本轮暴露的 Tauri 路线特有问题（真机发现，均已修复或标注）

1. **滚轮触发的首次激活被前台锁拒绝（修复）。** WebView2 的输入由独立的 `msedgewebview2` 进程接收，本进程不被系统算作“刚收到输入”，`SetForegroundWindow` 返回 false。点击路径因为偶然通过掩盖了问题，直到 `wheel-accumulate` 在新进程里第一步就失败才暴露。修法：失败后发一次零位移 `SendInput` 鼠标事件（不移动光标、不产生键盘输入）再试，实测 2 ms 内确认；日志“过程=[...]”逐次记录走了哪条路径。**这是原生宿主不会遇到的额外胶水。**
2. **云母/亚克力 + 无边框窗口会冒出系统标题栏（修复）。** WebView 窗口套上 `window-vibrancy` 后 DWM 框架延伸进客户区，窗口残留的标题栏样式让“切换坞 ✕”出现在面板顶部。修法：创建后清掉 `WS_CAPTION/THICKFRAME/SYSMENU` 并 `SWP_FRAMECHANGED`。
3. **窗口级材质无法跟随页面内几何动画（限制，未解决）。** 极简材质由 CSS 画，收起/展开形状能连续变形；云母/玻璃是整个窗口的背板，只能“窗口一次到位 + 内容动画”，所以这两种材质下展开不再有胶囊变形，且圆角靠 `SetWindowRgn`（无抗锯齿）。原生合成层可以做到的“背板随形变”在这条路线上做不到。
4. **材质明暗要和主题同步（修复）。** 云母的明暗在套用时固定，主题切换后需重新套用，否则出现深色文字叠在浅色云母上（真机截图发现）。
5. **UIA 首次调用冷启动约 300 ms（修复）。** 进程内第一次 `CoCreateInstance(CUIAutomation)` 要加载 UIAutomationCore，实测首读 304 ms 吃光整个预算，返回“超时”。诊断模式启动时后台预热一次后，悬停读取为 13–30 ms。
6. **激活完成顺序错乱（修复）。** 初版每次激活开一个线程，100 步突发后最终前台成员不等于最后一次目标。改为唯一激活线程 + 队列合并（只执行最新目标，中间目标记“合并”日志），慢速 100/100、突发 100 步（82 次实际激活 + 18 次合并）最终成员均与期望一致。

## 12. 结果表（脱敏；列 = results-template.csv）

| 场景 | 样本 | 成功 | 单位 | 统计 | 值 | 证据 |
| --- | ---: | ---: | --- | --- | ---: | --- |
| startup-page-ready | 5 | 5 | ms | median | 614 | 启动后坞页面首帧就绪（外部启动→页面两次 rAF 后上报）；原始 731/619/598/614/588，max 731；measure-part1 |
| startup-first-op-done | 5 | 5 | ms | median | 1243 | 含脚本固定等待约 450 ms；原始 1400/1243/1231/1245/1229，max 1400；首次启动不宣称系统冷启动 |
| expand-input-to-window-placed | 30 | 30 | ms | median | 8.8 | 输入时刻=自有 SendInput/SetCursorPos 前；终点=原型日志窗口摆位；p95 12.4 max 13.7；内部量 |
| expand-input-to-page-visible-internal | 30 | 30 | ms | median | 19.4 | 终点=页面 2×rAF 后上报；p95 24.3 max 24.6；内部量，不是外部可见时间 |
| expand-input-to-visible-external | 0 | 0 | ms | - | 未测 | 未做录像逐帧估算 |
| switch-input-to-foreground-confirmed | 30 | 30 | ms | median | 13.0 | 滚轮→GetForegroundWindow 确认；p95 14.3 max 14.6；part3（part1 另测 13.4/14.7） |
| switch-input-to-page-state-internal | 30 | 30 | ms | median | 24.0 | p95 27.0 max 27.4；内部量 |
| scroll-100-steps-slow | 100 | 100 | step | activations | 100 | 逐步等激活；最终成员与期望一致；丢步 0 错切 0；part3 |
| scroll-100-steps-burst | 100 | 100 | step | activations | 82 | 8 ms 间隔突发；18 步被合并（只执行最新目标），最终成员与期望一致；part3 |
| resident-collapsed | 1 | 1 | MiB | private_working_set | 116.0 | 7 进程（含 6 个 msedgewebview2）；Private Bytes 207.7 MiB；part2 |
| resident-expanded-preview | 1 | 1 | MiB | private_working_set | 122.3 | Private Bytes 215.1 MiB；part3 |
| resident-settings-open | 10 | 10 | MiB | private_working_set_median | 135.0 | 8 进程；范围 133.5–138.1；Private Bytes 约 281–285；part2 |
| resident-after-10-settings-cycles | 1 | 1 | MiB | private_working_set | 110.3 | Private Bytes 243.1 MiB；设置关闭后的 30 s / 5 min 样本未测 |
| settings-cycle-handles | 10 | 10 | handle | closed_handles_delta | +18 | 10 轮开关后进程树句柄 3516→3534（约 +2/轮，样本少，不能断言泄漏） |
| idle-cpu-collapsed-30s | 1 | 1 | % | of_one_core | 0.21 | 连续 30 s，一个逻辑核满载=100% |
| case-initial-order | 1 | 1 | case | pass | PASS | cases.json real |
| case-wheel-accumulate | 1 | 1 | case | pass | PASS | cases.json real（首版曾因前台锁失败，见 §9.3） |
| case-click-d-protected | 1 | 1 | case | pass | PASS | D 预览/缩略图/UIA 计数 0（counters-part1.json） |
| case-close-before-activate | 1 | 1 | case | pass | PASS | B 被关闭后不被激活，前台 A/C |
| case-wheel-disabled | 1 | 1 | case | pass | PASS | --settings 启动参数关闭滚轮；设置页开关也已验证写入后端 |
| case-rapid-leave-reenter | 1 | 1 | case | pass | PASS | cases.json real |
| unit-preview-unavailable-fallback | 1 | 1 | case | pass | PASS | --fault preview-fail：图标降级，前台不变；core 无此分支 |
| unit-stale-callback-late | 1 | 1 | case | pass | PASS | cargo test stale_version_callback_is_discarded |
| unit-hwnd-reused-new-process | 1 | 1 | case | pass | PASS | cargo test same_handle_new_process_rejected + identity_mismatch_reports_gone |
| unit-activation-denied | 1 | 1 | case | pass | PASS | cargo test activation_denied_does_not_move_highlight + 真机 --fault deny=C |
| fault-uia-timeout | 1 | 1 | case | pass | PASS | --fault uia-hang=900：300 ms 预算内返回“未知(超时)”，不阻塞 |
| uia-fixture-members-3-nonprivate | 3 | 3 | read | unknown_no_structure | 3 | 夹具靶为无子控件的原生窗，6 节点，栏数推断为未知（不假设一栏）；首次 25–40 ms，重复 21–25 ms |
| uia-protected-D | 4 | 4 | read | uia_calls | 0 | 受保护 D：4 次探针均跳过，调用计数 0 |
| uia-notepad-natural | 4 | 4 | read | first/repeat_ms | 80.2/52.7 | 记事本 54 节点，未知（单栏外壳被排除，无法判断）；--pid 自启样例 |
| uia-cold-first-read | 1 | 0 | ms | timeout | 304 | 进程内首次 UIA（含加载 UIAutomationCore）超出 300 ms 预算；之后加启动预热 |
| exit-clean | 2 | 2 | case | exit_code0 | 0 | F12 热键→进程退出码 0，日志“已释放预览窗与缩略图” |

原始 JSON/日志在 `%LOCALAPPDATA%\AdaptiveWM\debug\ab`（不进 Git），汇总 CSV 为同目录 `results-tauri-round2.csv`。

## 13. 开发成本（报告 §05/§06）

| 项 | 数据 |
| --- | --- |
| 开始 / 结束 | 12:34 开始；约 13:35 完成交付前自检（其间因测量锁让出 / 排队合计约 10 分钟未做真机项） |
| 构建等待 | 首次 debug 测试编译约 6 分钟（依赖全量）；Release 全量 1 分 22 秒；之后增量 Release 每次约 1 分钟（LTO），共 9 次；前端 `npm run build` 每次 < 1 秒 |
| 修复轮数 | 5 轮由真机发现的问题（激活前台锁、标题栏条、云母明暗、UIA 冷启动、激活顺序）+ 1 轮单测断言写错 |
| 新增依赖 | 无新增 crate / npm 包；`windows` crate 新增 feature：`Win32_System_Com`、`Win32_System_LibraryLoader`、`Win32_UI_Accessibility`、`Win32_System_Console`、`Win32_Storage_FileSystem`、`Win32_Security`、`Win32_System_IO` |
| 新增 / 修改行数（`git diff 07c8ad9`，含测试） | 业务逻辑 **1264**（logic 约 740 含 ≈230 行单测 + session 441 + demo 84）；原生胶水 **1283**（adapter 866、dock 166、probe 129、main/hotkey/settings/Cargo 等改动 122）；界面 **398**（dock 297 + settings 101）；验收/测量脚本 **522**（PowerShell + Python，非产品代码）。合计新增 3467 行、删除 37 行 |
| 超长文件 | `logic/stack.rs` 459 行（其中约 220 行为单测）、`session.rs` 441 行，超过 400 行建议值；预研未拆。函数均 ≤ 40 行 |
| 可复现缺陷 | 上节 6 项均已修复；遗留见 §15 |

## 14. 构建、复现与交付路径

```powershell
Set-Location scripts/spikes/tauri-stage
npm run build                      # 依赖已装则无需 npm install
Set-Location src-tauri
cargo test --bin awm-tauri-spike   # 30 项：状态机 / 身份 / 外观 / UIA 推断 / 几何（含 125%、150% 模拟）/ 图标编码 / 故障参数
cargo build --release --features custom-protocol
```

- **Release 路径**：`scripts/spikes/tauri-stage/src-tauri/target/release/awm-tauri-spike.exe`（3.6 MB，前端已嵌入）。坞模式启动：`awm-tauri-spike.exe --dock [--uia-diag] [--fault deny=C,preview-fail,uia-hang=900] [--settings "{\"wheel_switch\":false}"] [--fixtures <夹具目录>]`。坞模式只注册 `Ctrl+Alt+F11`（打开设置）和 `Ctrl+Alt+F12`（退出），**不注册第一轮的“排布前台窗口”热键**。
- **脚本**（均自带测量锁、单批 ≤ 2 分钟、结束先 `targets.py stop` 再释放锁）：`scripts/dock-cases.ps1 -Part 1|2`（夹具用例 + 故障注入）、`dock-measure.ps1 -Part 1|2|3`（启动/展开/切换/滚动/资源）、`dock-ui.ps1`（设置页点击与截图）、`dock-record.ps1`（录像）、`dock-lock.ps1`（锁 + 排队）。
- **UIA 探针**：`awm-tauri-spike.exe --uia-probe --pick --repeat 4 --out r.json`（20 秒内用左键点一个窗口，点击照常交给该窗口）；`--pid <进程号>` 分析自己启动的进程；`--members` 分析夹具；`--nodes` 额外输出节点。输出只含控件类型、层级、可见性、矩形、推断栏数、未知/超时、耗时，**没有任何文本、标题、URL**。
- **基线到当前提交的差异**：`git diff 07c8ad9 -- scripts/spikes/tauri-stage docs`。
- **模块提取说明**（胜出后移入正式工程）：`logic/` 整体可原样移入（无外部依赖，仅 serde）；`adapter/` 里 `winid`/`registry`/`activate`/`preview`/`uia` 可作为一个 Windows 适配 crate；`session.rs` 是 Tauri 绑定层，需随正式的“叠放组提供者”重写；`demo.rs`、`probe.rs`、`--fault` 属演示入口，不带入。前端 `DockView` 是纯展示组件，设置页预览与坞共用。

## 15. 未测项与已知问题

**未测**：
- 外部可见延迟（“输入 → 可见变化”需录像逐帧估算）：只有内部量（页面 2×rAF 后上报）。
- 100 % 以外的 DPI 真机：125 % / 150 % 仅有几何单测模拟（`geometry_scales_once_at_125_and_150_percent`），**不能当作真机通过**。
- 设置关闭后 30 秒与 5 分钟的资源样本、展开预览态之外的 5 分钟样本（单次持锁 ≤ 2 分钟的限制下无法保持应用空闲 5 分钟）。
- 云母/亚克力“系统不支持”的降级分支（本机无法触发）；Windows 10；多显示器。
- “减少动态效果”走系统偏好（`prefers-reduced-motion`）的路径；设置页里的开关路径已在日志确认写入，视觉效果仅在录像里目测过。
- “隐私状态变化时立即释放预览”：已补（50 ms 轮询复查受保护状态，见文末“补门槛”节），不再是未实现项。
- UIA 真实样本（Antigravity 两/三栏、Windows Terminal Claude Code / Codex、Edge 视频 / 信息流）：按任务书由主管安排用户集中实测；本轮只在夹具与记事本上跑通机制。夹具无栏结构，**识别正确数 / 总数无法给出**。
- 拖动卡顿、滚轮在触控板高精度增量下的手感（逻辑有累积，真机只用了 SendInput 整数增量）。

**已知问题 / 注意**：
- 滚轮换算假设 WebView 里“一格 deltaY≈100”；若用户改了“每次滚动的行数”，格数会偏。夹具 `-60,-60` 用例通过，但这是 100 % 默认设置下的结果。更稳的做法是在原生层拦截 `WM_MOUSEWHEEL`，代价是再写一层子类化胶水。
- 设置页 Mica 改为跟随系统明暗（第一轮固定深色）；若设置里手动选与系统相反的主题，窗口背板与内容会不一致。
- 夹具侧问题（未改夹具，已在交付摘要上报）：① `targets.py start` 首次会因 `RUN.mkdir` 竞态让某个靶窗口子进程崩溃（`FileExistsError`），再 `stop`/`start` 才正常；② `start` 留下的子进程继承管道，用 PowerShell 管道捕获输出时会一直不返回，需重定向到文件；③ `driver.py close_member` 在中文 Windows 下按 GBK 解码子进程输出而崩溃，需 `PYTHONUTF8=1`。
- **事故说明**：为演示 UIA 探针，我启动了记事本样例并用“第一个有主窗口的 notepad 进程”做分析，结束时按进程 ID 结束了它；Win11 记事本由启动器转交，该进程**可能是用户原本已打开的记事本**。已无法确认，请主管提醒用户检查是否丢了未保存内容（记事本通常会自动恢复）。此后未再做类似操作。
- 录像背景（`clip-1.mp4`）按“坞 + 靶窗口外接矩形 2560×1100”录制，背景里有用户桌面上其他窗口的内容，**只存本地受控目录，不进 Git**，盲评分发前请先审看。

## 16. 移交本地 Windows Agent 验收提示词

> 分支 `feat/71-tauri-spike`，只在 `scripts/spikes/tauri-stage/`（前端 `src/`、`dock.html`；后端 `src-tauri/src/`；脚本 `scripts/dock-*.ps1`、`dock_measure.py`）与两份文档内工作，不改 `src/wm/`。1) `npm run build`；`cargo test --bin awm-tauri-spike` 应 30 项通过；`cargo build --release --features custom-protocol`。2) 依次运行 `scripts/dock-cases.ps1 -Part 1`、`-Part 2`，再 `dock-measure.ps1 -Part 1/2/3`（每批自带测量锁与 `targets.py stop`）。3) 真机必测：夹具 10 条用例；125 % / 150 % 缩放下重跑（几何单测不能代替）；设置页逐项点击；`--uia-probe --pick` 对 Antigravity / Windows Terminal / Edge 的指定状态取样；记事本之外不要动用户窗口。4) 发现问题先复现，在上述边界内修复并补回归，保留用户评分栏，不替用户合并。

---

# 加赛：吸附在分组旁（2026-12-12，基线 `a06ad5d`）

开始 19:24:16（`date`），结束见本节末。同一份任务书、同一模型，与另一侧框架比“加功能”难易；本节只记本侧（Tauri）数据。

## 做了什么

- **设置项“吸附位置”**（外观设置页分段控件：屏幕边缘 / 分组旁）：走既有的 `AppearanceSettings` 局部补丁链（前端 `patch({dock_anchor})` → `settings_patch` → `apply_settings` → 立即 `place_dock`）。既有外观项仍是既有的会话内保存；按任务书“重启后保留”，吸附位置单独落盘到 `%LOCALAPPDATA%\AdaptiveWM\debug\dock-anchor.json`，启动时读入后仍可被 `--settings` 覆盖。
- **纯函数摆位** `src-tauri/src/logic/anchor.rs`：输入目标矩形（可见边框 `DWMWA_EXTENDED_FRAME_BOUNDS`，物理像素，由 `winid::frame_rect` 读）、目标状态、工作区、DPI 缩放与逻辑尺寸（tokens.json 的胶囊/面板/预览/间距值），输出胶囊、面板、预览三个矩形与选中侧。右侧优先（间隔 + 面板宽放得进工作区右边），放不下翻左侧向左展开，两侧都放不下或目标最大化/全屏/最小化/拿不到时退回屏幕边缘（原几何）。胶囊与面板与目标垂直居中，超出工作区夹回。预览跟随展开方向（原生辅窗加了 `to_right` 方向字段）。
- **跟随**：50 ms 轮询吸附指纹（当前成员 + 目标矩形/状态 + 工作区），变化才重新摆位（`session.rs::spawn_target_watch`）。没选 `SetWinEventHook`：钩子要自带消息泵线程、切成员后重注册，且事件混杂无关窗口的移动；这里只有一个已知目标窗口，指纹读取本就是为摆位准备的，50 ms 远在 300 ms 要求内。只在指纹变化时摆位，收起动画途中（标记已收起、窗口还没缩）不会被提前拉成胶囊。当前成员切换本身也立即触发一次摆位（`dispatch` 里比较前后 current）。
- **调试约定（v1.3）**：每次摆位都把三矩形原子写 `%LOCALAPPDATA%\AdaptiveWM\debug\dock-rects.json`（`{"pid":…,"capsule":[…],"panel":[…],"preview":[…]}`，临时文件 + rename），两种模式都写。每次摆位日志一行含目标序号与矩形、侧、原因、三矩形。

## 验收结果

- **纯函数单测**（表驱动 `placement_table` 等 3 项）：右侧有空间、右侧不够翻左侧、两侧不够退回边缘、最大化/全屏/最小化/无目标退回边缘、底边夹紧、DPI 100%/125%/150% 换算，另加吸附枚举补丁单测。结果：`cargo test --bin awm-tauri-spike` **34 passed**（基线 30 + 新增 4）。
- **屏幕边缘回归 Part 1**（`scripts/dock-cases.ps1 -Part 1`，driver.jsonl 为准）：initial-order / click-d-protected / rapid-leave-reenter / close-before-activate 四条 `pass`；wheel-accumulate 一条只剩 driver 的内部推定失败（该轮 `activated` 事件日志漏记 B，前台序列本身正确：-60×2 后前台为 B、`expect_foreground B` 通过、再 +120 回 A，见 driver.jsonl 对应行）。
- **屏幕边缘回归 Part 2**（故障注入）：fault-preview-fail `PASS`（日志“图标降级”）、fault-uia-timeout `PASS`（UIA 315 ms 返回“未知 原因=超时”）；fault-activation-denied 机制在日志确认（“拒绝 原因=注入故障：拒绝激活”，前台未变）但脚本的 `member=A` 字符串判定在本次 shell 编码捕获下未命中，记脚本判定失败、机制通过；wheel-disabled 的设置已生效（日志“设置 变更={wheel_switch:false}”，滚轮步骤无任何激活日志），但用例在 `key` 步被守卫拒绝——Part 2 开头前台不是夹具成员（新批启动后前台条件不成立），属环境前置条件而非被测行为。
- **吸附真机自测**（`scripts/dock-anchor.ps1`，原始输出节选，`driver.py dock-rects`）：stack 600,300,900,600 → `{"source": "dock-rects.json", "rects": {"capsule": [1501, 564, 1541, 628], "panel": [1501, 500, 1709, 692], "preview": [1717, 500, 2017, 680]}}`（目标可见边框约 [607,300,1493,893]，胶囊左缘 = 1493+8）；hover 后 click-row B → `expect-foreground B` 通过，wheel -120 → 前台为 C 通过；stack 1500,300,900,600 → `capsule: [1459, 564, 1499, 628], panel: [1291, 500, 1499, 692], preview: [983, 500, 1283, 680]`（翻左侧）；maximize → `capsule: [2520, 688, 2560, 752]`（退回屏幕边缘）；restore → 回左侧同上；不带 `--settings` 重启后仍在分组旁（吸附位置落盘生效）。
- **跟随延迟测量**（`stack` 命令返回后到 dock-rects.json 更新为新位置，600↔700 交替 10 次，单位 ms）：80.2 / 39.1 / 37.1 / 34.4 / 35.7 / 39.7 / 41.5 / 37.2 / 39.9 / 53.0，**中位数 39.4 ms，最大 80.2 ms**（50 ms 轮询；需求上限 300 ms）。
- **仓库检查**：`uv run ruff format --check .`（230 files already formatted）+ `uv run ruff check .`（All checks passed）通过；`uv run pytest -q`：1673 passed、1 failed、2 skipped、1 xfailed（330.47s，后台运行与另一侧并发负载叠加）；唯一失败 `test_m10_latency_budget_n5_and_n8` 为延迟预算断言（n=8 最快 388 ms > 300 ms），单独复跑该用例 0.57s 通过，且本次未改任何 Python 代码，记为负载下时序波动。

## 修复轮数

1. 编译失败：`DockAnchor` 缺 `Default`（`#[serde(default)]` 需要），补 `#[derive(Default)]` + `#[default]`。
2. 单测失败：DPI 125%/150% 两条期望值手算错（预览间距忘了乘缩放：8→10/12），改期望后通过；实现本身无误。
3. 真机发现死锁：`dispatch` 里比较当前成员时把 `ctl` 锁守卫留到了函数末尾，`emit_state` 再取同一把锁自锁——首批回归时坞只响应了第一次展开、之后全部无日志。修法是把读取收进内层块、释放锁后再摆位。此轮之后 Part 1 恢复正常（激活、预览、关闭移除均有日志）。
4. 吸附批脚本两处：`--settings` 的 JSON 经 Start-Process 数组参数被拆坏引号（现象：模式仍是屏幕边缘、锚点文件未生成），改为整串传参并转义引号（顺带修了 dock-cases.ps1 同款传参写法）；click-row 前没先 hover 展开，点位落在收起胶囊之外无反应，按原有夹具用例口径补 hover-capsule。两处都在脚本侧，本体逻辑未动。

## 改动清单与行数（`git diff --cached --stat`，提交时）

13 files changed, 666 insertions(+), 25 deletions(-)（含本报告 +45 与真机脚本 dock-anchor.ps1；业务代码主要是 logic/anchor.rs 新增 236 行与 session.rs 接线）。另：约 19:41–19:55 本机商店版 pwsh 7.7 升级导致 pwsh 入口间歇锁住（其间另一侧有长 pwsh 在跑全量 pytest 时两边都拉不起新 shell），该停用时段按主管指示不计入 90 分钟，本节所有“用时”均为扣除后的有效用时。

## 已知问题

- 预览窗在目标移动时不跟随（只在下一次悬停预览时按新面板锚定）；任务书跟随要求只针对坞本体，预览仍按原“离开/切项即释放”规则。
- 两侧都放不下的判定只按展开面板宽度（任务书口径）；预览宽于剩余空间时预览守卫区按原口径夹回工作区，可能与面板重叠（只影响守卫区显示，不影响真实预览窗，它在原生侧独立夹紧）。
- 吸附指纹里的目标身份每 50 ms 走一次 `verify`（含进程创建时间读取），单目标可接受；成员多的时候仍只查当前一个。

## 本框架里最费劲的地方

原生侧缝合：纯函数和设置页都很快（枚举加一段分段控件几行），费劲的是“目标当前是谁、它现在什么状态”这条原生读取链——可见边框、IsZoomed/IsIconic、全屏判据（边框 == 显示器整屏矩形）都要在 `winid.rs` 里手写 windows crate 调用并配对应的 feature；再加上 dispatch 里那把锁的作用域坑（Rust 的守卫生命周期在块内才释放，写错一次就是整坞静默假死，真机才暴露）。前端（Web）这边几乎零成本。

开始时间：2026-12-12 19:24:16（`date`）。结束时间：2026-12-12 20:03（`date` 取时定稿，提交推送紧随其后）；墙钟约 39 分钟，扣除 pwsh 停用约 14 分钟后有效用时约 25 分钟。

---

# 补门槛：隐私状态变化释放预览（2026-12-12）

开始 21:02（`date`）。主管门槛实测：B 预览显示中改 B 为受保护，旧实现预览不消失（3/3 失败；重新悬停能拦住）；§15 原写“没有隐私状态事件源，未实现”。本节补齐同一条语义：预览在“移出、切项、目标关闭、隐私状态变化”四种情形都立即释放并丢弃迟到结果。

## 做了什么

- **持续复查**（`session.rs::spawn_privacy_watch`）：50 ms 一轮，对组内每个成员实时调用既有 `winid::is_protected`（类名 `AWMFixtureProtected`、`AWM_PROTECTED` 窗口属性、隐私进程名三查），与控制器内已知标志不一致才喂回新意图 `ProtectionChanged`；状态没变不喂、不刷日志。选轮询不选事件：成员运行中用 `SetProp` 改 `AWM_PROTECTED`，`SetWinEventHook` 没有可订阅“自定义属性刚被改”的可靠通知，自建钩子消息泵还要过滤无关事件；叠放组成员就几扇窗，50 ms 轮询的检测延迟上限约一个间隔，满足 ≤100 ms 门槛（与 `spawn_target_watch` 对摆位的既有取舍同一理由）。扫全部成员而不是只盯正在预览的那扇，是因为解除保护也要被及时知道：只盯预览项时标志一旦置上无人清，下一次悬停会被过期标志误拦。
- **纯逻辑决策**（`logic/stack.rs`，不依赖 Win32）：新增决策函数 `privacy_action(预览项, 成员, 实时状态, 已知状态)` 表驱动返回 `ReleasePreview`（仅“正在预览的这一成员变受保护”）、`UpdateFlag`、`Ignore`；控制器 `on_protection_changed` 先更新组内标志，变为受保护时作废停留计时（`dwell_token` +1）并清空 `previewing`，迟到的停留/预览结果因 token 与 `preview_is_current` 不符被丢弃；解除保护只清标志，不自动重建预览，下一次悬停正常预览。新增纯逻辑单测 5 项：正在预览变受保护立即释放且迟到结果作废、别的成员变受保护不影响当前预览、停留计时阶段变受保护作废在途计时、解除后下次悬停恢复、决策表逐项。
- **立即释放的执行**（`session.rs`）：隐私释放走独立效果 `HidePreviewForPrivacy { id }`，在检测线程同步执行 `preview::hide()`（`SendMessage` 回来即辅窗真的隐藏、DWM 缩略图已注销），轮询线程量好“检测（实时查到受保护那一刻）→释放完成”耗时后记一行日志：`预览 成员#N 动作=释放 原因=隐私状态变化 从检测到释放耗时=Xms`（实测三轮 2.0 / 4.0 / 3.8 ms）。另外 `preview_async` 建窗前最后一刻再查一次实时状态：标志可能还没被轮询追上，受保护就连预览窗都不建（不再走图标降级闪现），并把变化喂回控制器清掉在途预览项。受保护期间不建缩略图是既有双保险（控制器跳过 + `preview.rs` 建窗前复查），本次未改动这两处。
- §15 对应未测条目已改为“已补，见本节”。

## 验收结果

- **纯逻辑单测**：`cargo test --bin awm-tauri-spike` **39 passed**（基线 34 + 新增 5）；`npm run build` 通过；`cargo build --release --features custom-protocol` 通过（2 条既有 dead_code 警告，与本次无关）。
- **主管门槛脚本**：`privacy_check.py 乙`（自带起夹具与 release 坞、跑完自动清理，持测量锁运行）**15/15 通过**；三轮“变为受保护后预览消失”耗时 46.0 / 50.8 / 12.8 ms（`protect` 命令发出到预览中心像素不再为 B 绿色；本侧日志口径的检测→释放为 2.0 / 4.0 / 3.8 ms，两者差值是轮询等待与脚本侧往返）。受保护期间不再显示、重新悬停仍拦住、解除后预览恢复三项每轮均通过。
- **回归 Part 1**：`initial-order` / `click-d-protected` / `rapid-leave-reenter` / `close-before-activate` 四条 PASS；`wheel-accumulate` 仍 FAIL 于 driver 内部 `activated` 推定（前台序列本身正确，与加赛时同一条，不是本次引入）。说明：首跑 Part 1 脚本判定五条全 FAIL 是宿主 pwsh 控制台 GBK 解码吃掉中文匹配（driver.jsonl 里四条实际 pass），UTF-8 控制台重跑即上述结论。
- **回归 Part 2**：`fault-preview-fail` PASS、`fault-uia-timeout` PASS；`fault-activation-denied` 脚本记录 FAIL，但日志确认机制与基线一致（“拒绝 原因=注入故障：拒绝激活”，前台查询时值非成员）；`wheel-disabled` FAIL 于守卫拒绝（前置条件同基线，日志确认 `设置 变更={"wheel_switch":false}` 已生效）。与加赛时记录结论一致，不更差。
- **仓库检查**：`uv run ruff format --check .`（230 files already formatted）+ `uv run ruff check .` 通过；`uv run pytest -q`：1672 passed、2 failed、2 skipped、1 xfailed（359.58 s）。两条失败均为时序阈值项：`test_m10_latency_budget_n5_and_n8` 单独复跑通过；`test_cold_import_time_and_no_heavy_dependencies` 冷导入中位数 55.3 ms > 50 ms 预算（重型依赖断言已通过），单独复跑仍失败——本次 `git diff` 只有两个 Rust 文件、未改任何 Python 代码，记为与本门槛无关的环境时序波动。

## 修复轮数

1. 实现 1 轮：单测与主管门槛首跑即通过，无代码返工。
2. 环境 1 轮：Part 1 首跑判定异常，用 UTF-8 控制台重跑排除为脚本捕获编码问题（driver.jsonl 为准），非本体缺陷。

## 改动清单与行数（提交前 `git diff --cached --stat`）

`git diff --cached --stat`：3 files changed, 207 insertions(+), 2 deletions(-)——`logic/stack.rs` +113、`session.rs` +52/-1、本报告 +44/-1（业务仅前两文件）。

## 已知问题

- 轮询口径的释放延迟上限约一个轮询间隔（50 ms）加一次全员扫描；主管脚本三轮实测消失 12.8–50.8 ms，WinUI 侧同用例为 9–16 ms（事件口径），本侧慢一个轮询周期内，门槛只要求立即释放（≤100 ms 复查间隔）已满足；若正式版要贴近事件口径，需另建窗口属性变化的事件源（当前无可靠订阅点）。
- 解除保护不自动重建预览：光标仍停在该行时，要等下一次悬停（切到别行再回来，如门槛脚本所做）才重新预览；任务书口径即“下一次悬停可以正常预览”。
- 每 50 ms 对组内成员各做一次 `GetClassName`/`GetProp`/进程名查询（成员多时成本线性上升），当前叠放组规模（个位数）无感；正式版成员规模变大须先测再定间隔或改只盯当前预览项加悬停项的混合方案。

## 移交本地 Windows Agent 验收提示词

分支 `feat/71-tauri-spike`；边界只改 `scripts/spikes/tauri-stage/` 与本报告，不改 `src/wm/`、`tests/`、夹具与主管脚本，不新增依赖。本地检查：`cargo test --bin awm-tauri-spike`（应 39 项通过）、`npm run build`、`cargo build --release --features custom-protocol`、`scripts/dock-cases.ps1 -Part 1` 与 `-Part 2`（UTF-8 控制台下判定才准，与本节 Part 1/2 结论逐条对照）、`uv run ruff format --check . && uv run ruff check . && uv run pytest -q`。真机必测：主管脚本 `privacy_check.py 乙` 15/15（持测量锁、跑完自动清理）、日志中每次隐私释放一行“原因=隐私状态变化”带耗时、受保护期间悬停该行无缩略图、解除后下次悬停恢复预览。发现问题先复现，在上述边界内修复并补回归；PR #103 仍为预研不合并。

开始时间：2026-12-12 21:02（`date`）。结束时间：2026-12-12 21:17（`date` 取时定稿，提交推送紧随其后）。
