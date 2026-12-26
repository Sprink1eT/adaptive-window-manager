# 适窗 · Tauri 2 开发版

> **仅限构建和明确授权的隔离验收，禁止安装、裸跑和日常试用。** NSIS 安装包只供构建核对。release 可执行文件仅由获授权的验收负责人在隔离环境按对应任务清单运行。公开 Python 版下载见[仓库首页](../README.md)。

工程版本 0.4.0 在 [package.json](package.json)、[Cargo.toml](src-tauri/Cargo.toml) 的 `workspace.package.version` 和 [tauri.conf.json](src-tauri/tauri.conf.json) 中保持一致，不代表发布状态。

## 从哪里读代码

- `ui/src/`：React 和 TypeScript 界面，使用 `@tauri-apps/api` 与后端通信。接口见 [IPC 契约](../docs/tasks/77-ipc-contract.md)。
- [src-tauri/src/main.rs](src-tauri/src/main.rs)：启动时核验 DPI、检查单实例，连接托盘、运行时和 IPC。新旧版共用单实例互斥量，不要同时启动。
- [wm-core](src-tauri/crates/wm-core/src/lib.rs)：不依赖 Windows 的纯逻辑。
- [wm-win](src-tauri/crates/wm-win/src/lib.rs)：Win32、DPI 和窗口操作等平台适配。
- [wm-store](src-tauri/crates/wm-store/src/lib.rs)：SQLite 持久化和旧版数据只读导入。新库为 `adaptive-wm.db`，与旧版 `settings.json`、`profiles.db` 分开。

## 前端交互预览（#380、#383、#385、#388、#393）

拿到单文件 HTML 后，可直接用支持 WebAssembly 的现代浏览器离线打开。无需安装适窗、运行本地服务器或连接 Windows。刷新会重置全部模拟窗口和认可记录。

- 首屏「窗口编组」模拟一个临时组。点色块、用方向键或在便签上滚轮切换相册、笔记和文件。滚轮停下 150 毫秒后才换内容。点击模拟桌面后也可按 Ctrl + Alt + 句号或逗号切换。点「⋯」移出成员或解散，点选两到三扇窗口，按 Enter 建组，Esc 取消。成员共用第一扇选中窗口的外框。
- 拖标题栏或右下角，试试「贴顶」「小窗」和「最大化」。自动贴边依次尝试上、左、右，收起线可悬停或轻触展开。手动还可试下沿。便签以交互原型、[ADR 0010](../docs/decisions/0010-design-language.md) 和 [0011](../docs/decisions/0011-design-language-amend.md) 为准，下沿仅作样片演示。颜色只代表虚构应用，未接真实图标、系统焦点或桌面热键。
- 「反馈示例」可以选「已合适」「有建议」「自动调整」或「没把握」。点「一笔轻勾」或「这样就好」重播当前示例。选「有建议」后点蓝色双箭头，预览旅行相册从三列变成四列，再选「还原」或「采用」。自动加宽后可点提示撤销，提示收回后仍能点「恢复原宽」。选「没把握」时不动窗口，也不打扰。空间不足时可先点「居中」。
- 编组页的提示和照片排布都是预设动效。「窗口体验」里的试调才会运行单窗算法。这两页都不读取真实窗口或照片。
- 在「窗口体验」单独选择相册、笔记或文件，点「试调当前窗口」。默认工作区下可分别看到改大小、只移动和保持原样。试调后可撤销，重复试调时保留上一次有效撤销。关闭外壳可从模拟托盘返回。
- 选择「文件」，比较「仅看外框」与「应用提供布局」。同样的 964 × 632，默认加宽的侧栏让第四列放不全。应用说明布局后，试调会只加宽 96 像素。换回常规侧栏，原样即可。查看「判断依据」可见示例的必要列宽和行数，也能看到它偏好的留白与范围。切换侧栏和信息来源会回到开窗状态，旧认可只在布局与来源也匹配时生效。
- 可选工作区形状、缩放和初始窗口，也能点「细调」输入物理像素。左、上相对工作区。改动初始窗口只重置该窗，改工作区或缩放会重置整屏试调。切到竖屏、125%、下方横窗，即可对照 [#379](https://github.com/Sprink1eT/adaptive-window-manager/issues/379) 的例子。工作区 970 × 1860，左 62、上 1115，宽 713，高 399 时主线建议 620 × 1413，改为 400 时保持原样。
- 「模拟重新打开」按初始外框重新判断。相册和文件带有初始模拟认可，笔记默认只允许手动试调。在「应用管理」里核对建议宽高、工作区和缩放后，可认可、停用或重新认可。条件不符就保留打开时的外框，不弹窗。每款应用只保留一组认可，不记位置。暂停不清除认可，也不阻止手动试调。网页对仅移动也核对全部条件，比智能托盘的仅移动规则更保守。
- 标题栏可选「一笔轻勾」和「这样就好」。重播只演示反馈样式，实际判断会区分试调、移动和保持。在初始窗口中选择「贴顶」可看下沿反馈。设置中可切换深浅或减少动态效果。
- 设置页顶部放大展示当前提示。切换「同心圆角」和「连续圆角」，再试「一笔轻勾」和「这样就好」。在「窗口编组」看实际大小。提示从探出到收回都以整扇窗的中轴为准。上沿会被标签挡住时先试下沿，仍放不下才横移或保持安静。
- 「液态玻璃」只影响控件。底下是本页的插画与色彩，文字、提示和便签保持实色。系统要求减少透明度、增强对比或启用强制颜色时，控件使用实色。浏览器不支持连续圆角时用同心圆角，不能折射时仍可使用控件。

**样片的形状与材质**　参考 Apple [形状嵌套](https://developer.apple.com/videos/play/wwdc2025/356/)和[玻璃的使用场景](https://developer.apple.com/videos/play/wwdc2025/219/)。常规提示外框 24、内块 18、间距 3，普通圆角外 8 内 5。连续圆角采用 CSS [superellipse(1.4)](https://developer.mozilla.org/en-US/docs/Web/CSS/Reference/Values/superellipse)，外 9.8 内 6，沿对角线校正留白。这是样片选择的曲线参数。控件参考 [Liquid Glass UI 的分段切换](https://github.com/bilalgursen/liquid-glass/blob/2107a389cc0afecacc98e94c3ebb935123eea4d9/src/components/liquid-glass/glass-tabs.tsx)和 [SVG 位移示例](https://github.com/rdev/liquid-glass-react/blob/ac48eab18d1f7f444ae30002d240cae29c863a21/src/index.tsx)。[独立实现](ui/src/preview/Glass.tsx)只在控件边缘对网页背景做近似折射，无截图、WebGL 或常驻绘制循环。效果受浏览器支持限制，未复刻 Apple 原生材质或接入 Windows 桌面。

**构建样片**时，需备好锁定的 npm 依赖、Rust 工具链及 `wasm32-unknown-unknown` 目标。在 `app/` 下运行 `npm run dev`，访问 [preview.html](http://localhost:1420/preview.html)。也可运行 `npm run build:preview -- /path/to/preview.html`，换成仓库外未使用的文件名。运行 `npm run test:preview` 可离线验证实际计算和竖屏例子。常规 `npm test` 和 `npm run build` 不需要 Wasm 目标，正式构建不包含样片。

[预览专用构建脚本](scripts/preview-comfort.mjs)用 rustc 直接编译零依赖的 wm-core 和[独立入口](scripts/preview-comfort.rs)，把 Wasm 嵌入页面。[模拟器](ui/src/preview/model.ts)每次试调和符合条件的重开都调用主线 [evaluate_window_comfort](src-tauri/crates/wm-core/src/layout/window_comfort/mod.rs)。默认只比较外框、工作区和缩放。仅当文件示例选择「应用提供布局」时，才将[示例自身的排版规则](ui/src/preview/model.ts)折算成物理像素。四列、六行是本例的可用下限，名称列额外留白和十到十二行是本例的设计偏好。未使用 Windows 文件资源管理器的数据，无法据此判断真实应用。网页不接 IPC，不监听桌面或系统键盘，不保存真实权限。

[启动入口](src-tauri/src/main.rs)在 `--smart-tray` 模式下直接运行智能托盘，不启动 Tauri 前端。常规 Tauri 状态不能代表智能托盘的应用授权、暂停与撤销，正式接线前需先明确这些只读状态的来源，再依照 [IPC 契约](../docs/tasks/77-ipc-contract.md)核对授权、窗口身份及可撤销状态。

## 智能托盘（#375）

在 Windows 上，将 [SmartTray.cmd](SmartTray.cmd) 与本次构建的 `AdaptiveWM.exe` 放在同一目录。先退出其他适窗实例，双击 **SmartTray.cmd** 打开智能托盘。右键托盘图标选「退出」后，才能切换到普通模式。

脚本只启动同目录的 `AdaptiveWM.exe --smart-tray`。这个参数只能单独使用，重复或混用其他参数都会拒绝启动。直接双击主程序、开机自启或验收演示仍走原流程。智能托盘与旧体验入口共用应用列表、快捷键设置和同一套窗口判断与撤销逻辑。撤销记录仅在本次运行内有效。

旧入口仍可在 `app/src-tauri` 执行 `cargo build --locked -p wm-win --example window_memory` 构建。共享规则和快捷键的离线测试已移到 `cargo test --locked -p wm-win --lib smart_tray::`。

### 一次试调与自动适配

| 操作 | 默认数字行 | 备选字母区 |
|---|---|---|
| 试调当前窗 | Ctrl + Alt + 7 | Ctrl + Alt + Shift + J |
| 添加应用 | Ctrl + Alt + 8 | Ctrl + Alt + Shift + K |
| 撤销本窗 | Ctrl + Alt + 9 | Ctrl + Alt + Shift + L |

数字用主键盘上方一排。在面板点「快捷键」，选择预设或直接输入三个组合名称，点「保存并启用」。使用 Ctrl、Alt、Shift 中至少两个，配合字母、数字、常用标点或 F1–F11。可以自定义回旧版的 Ctrl + Shift + F7、F8、F9。Windows 全局占用会报告冲突，不能预知应用内部按键。使用 AltGr 输入符号有冲突时可选字母区。切换失败保留旧组合，首次启动没有可用组合时先显示设置页，重新绑定后才可试调和启用自动适配。设置仅保存在本机 `%LOCALAPPDATA%\AdaptiveWM\tray-hotkeys-v1.json`。

1. **先试一次**。在任意符合条件的普通应用前台窗口按「试调当前窗」。不需要先添加应用，全局暂停时也能主动使用。当前窗附近会短暂显示是否调整、保留或跳过，不抢焦点。试调不会加入自动名单。若希望以后自动处理，从面板点「添加应用」或使用对应快捷键。确认页显示当前判断、授权尺寸和适用范围。确认只影响以后打开的同类新窗口。每款应用一条，再次确认会更新授权。浏览器无法区分网页或账号。
2. **照常工作**。适窗按新窗口自己的可见外框、工作区和缩放重新评估。没有明显收益就不动，必要时可只挪位置。改大小需要本次建议与明确认可的宽高和显示条件都匹配。只看外框，无法判断侧栏或文字是否完整。切回旧窗口、从托盘恢复和开标签页不会触发。尚未稳定、用户正在操作、已最大化、全屏、跨屏、隐私或提权等窗口会跳过。
   - 如果新建议超出已有授权，面板会说明这次为什么没调，不弹窗。显示器、屏幕缩放或工作区变了，会优先指出其中一项。仅建议尺寸变了，会并排显示本次建议和已认可的尺寸。
   - 想试一次，可切回这扇窗按「试调当前窗」快捷键。若要更新以后的授权，可重新「添加应用」并确认当时的建议。
3. **撤销本窗**。切到刚才调整的窗口，使用「撤销本窗」快捷键。本次运行内必须还能核实同一扇窗和写后状态。没有明显改善时再次试调会保留原样，之前的撤销机会也保留。窗口关闭、手调或换屏后可能无法撤销。应用本身可能记住新的位置。
4. **管理**。关闭或最小化面板会收起到托盘，左键打开，右键可暂停、恢复或退出。托盘不可用时保留任务栏面板。可单独停用、启用或移除一款应用。暂停全部不会清除授权，恢复时保留单独停用的选择。有保存记录时重新启动默认暂停。退出时清空本次撤销。

`%LOCALAPPDATA%\AdaptiveWM\smart-apps-v1.json` 仅保存程序名、应用键、窗口类别、启用开关、显示器键、工作区、缩放和用户认可的建议宽高。没有保存窗口坐标，不导入旧的 `approved-layouts-v1.json`。只读已有隐私名单。只检查键鼠时间及交互状态，不读取输入内容、标题、网页或聊天，不截图、不联网、不学习手动拖动。仅在启用自动调整或为试调与撤销核对窗口时使用系统窗口事件。暂停及移除后仍有可撤销项时会继续追踪窗口生命周期，最后一项结束后退订。

## 单窗试用（#361、#363）

独立工具，仅用于本次用户明确选择的单窗体验，无需管理员权限，不启动托盘或后台自动调整。在 Windows 上从 `app/src-tauri` 执行 `cargo build --locked -p wm-win --example window_try`，打开 `target/debug/examples/window_try.exe`。请先退出其他适窗实例。

1. 准备一扇未最大化、能拖动边框调整大小的普通应用主窗口，例如资源管理器、浏览器或 ChatGPT。点“确定”，在 5 秒内切到它并保持静止。取消则不采样。
2. 核对预览标题栏里的应用程序名。左右图用同一比例展示当前与建议窗口，数字为物理像素，“左”和“上”相对工作区。建议保持原样时直接关闭。只比较外框、工作区和缩放，无法判断内容是否完整。
3. 只有点“应用建议”才会尝试移动或缩放这一个窗口。预览面板会缩小，可以直接看调整后的效果。满意就关闭面板并确认保留。想恢复就点“撤销本次”。**关闭工具后无法撤销，应用本身可能记住尺寸和位置。**
4. 撤销记录只在本次进程内保留。窗口已关闭、换屏、被手调或无法核实时不会强行覆盖。应用可能限制尺寸，无法确认结果时请核对原窗口。仅相差 2 像素以内时不重复调整。

跳过最大化、全屏、工具窗、正在拖动、提权、身份不明及隐私名单内的应用。多屏下须完整位于一块屏幕的工作区。只在本机核对身份、窗口状态和内置及新旧版本隐私名单，不初始化设置，不读取标题、正文或截图，不保存样本。不能保证每款软件都支持。

离线验证用 `cargo test --locked -p wm-win --example window_try`，不启动真实窗口。隔离验收只使用自建空白窗口，记录匿名结果。

## 云端 Linux 启动与预检

在准备好云端工具链的实例中，先在用于执行离线检查的 Bash 会话里运行以下命令。激活失败、无法读取 Node 版本，或版本不等于 `24.15.0` 时立即退出。通过后在同一个会话继续运行检查。

```bash
source /workspace/adaptive-window-manager-cloud/activate.sh || exit 1
node_version="$(node --version)" || exit 1
if [[ "$node_version" != "v24.15.0" ]]; then
  printf '需要 Node.js 24.15.0，实际为 %s，停止预检。\n' "$node_version" >&2
  exit 1
fi
printf 'Node.js %s\n' "$node_version"
```

Node 脚本全量检查见[云端合成脚本测试](../docs/process/offline-loop.md#云端合成脚本测试)。

## 按 Windows CI 检查

[Tauri Windows CI](../.github/workflows/tauri-ci.yml) 使用 Node.js 24.15.0 和 Rust 1.100.1（x86_64-pc-windows-msvc，含 rustfmt、clippy）。Rust 清单的最低版本是 1.92。以下 PowerShell 命令从仓库根目录依次执行，使用已提交的锁文件。

**前端**（进入 `app/`）：

```powershell
cd app
npm ci
npm run lint
npm test
npm run build
```

**Rust**（从 `app/` 进入工作区）：

```powershell
cd src-tauri
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
```

隔离 CI 还会在 `app/src-tauri/` 运行 `cargo test --workspace --locked`。本地离线检查只选已确认不触碰真实窗口或 UIA 的测试，不能把整套测试默认视为离线安全。

**NSIS 构建核对**（从 `app/src-tauri/` 返回 `app/`）：

```powershell
cd ..
npm run tauri -- build --bundles nsis --ci --no-sign -- --locked
```

CI 核对 `src-tauri/target/release/bundle/nsis/` 中存在非空的 `*-setup.exe`，不安装、不发布。构建通过不等于真实桌面验收通过。验收权限和停止条件见[工作流](../docs/process/workflow.md)，具体任务的更严限制仍有效。

## 历史背景

[任务 71：托盘空壳](../docs/tasks/71-tauri-shell.md)和[任务 73：单实例互斥](../docs/tasks/73-single-instance.md)记录早期实现与当时的隔离验收条件，不是当前功能清单，也不授权启动新版。

## 临时组可用状态（IPC v1 补充）

仅主窗口 `main` 在握手成功后调用 `invoke("group_availability")`，无参数。其他调用方按主窗权限检查拒绝。只返回一个 JSON 字符串，不传成员、句柄或标题。

- `starting` 正在注册，稍后重读。
- `ready` 热键与标签服务已就绪。
- `conflict` 全局快捷键注册失败，请检查占用并重启。
- `unavailable` 服务未启动或已停止。读取失败或未知值按不可用显示。

前后端共用样例见 [group-availability-v1.json](ui/src/ipc/fixtures/group-availability-v1.json)。
