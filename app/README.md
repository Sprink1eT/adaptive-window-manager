# 适窗 · Tauri 2 开发版

> **仅限构建和明确授权的隔离验收，禁止安装、裸跑和日常试用。** NSIS 安装包只供构建核对。release 可执行文件仅由获授权的验收负责人在隔离环境按对应任务清单运行。公开 Python 版下载见[仓库首页](../README.md)。

工程版本 0.4.0 在 [package.json](package.json)、[Cargo.toml](src-tauri/Cargo.toml) 的 `workspace.package.version` 和 [tauri.conf.json](src-tauri/tauri.conf.json) 中保持一致，不代表发布状态。

## 从哪里读代码

- `ui/src/`：React 和 TypeScript 界面，使用 `@tauri-apps/api` 与后端通信。接口见 [IPC 契约](../docs/tasks/77-ipc-contract.md)。
- [src-tauri/src/main.rs](src-tauri/src/main.rs)：启动时核验 DPI、检查单实例，连接托盘、运行时和 IPC。新旧版共用单实例互斥量，不要同时启动。
- [wm-core](src-tauri/crates/wm-core/src/lib.rs)：不依赖 Windows 的纯逻辑。
- [wm-win](src-tauri/crates/wm-win/src/lib.rs)：Win32、DPI 和窗口操作等平台适配。
- [wm-store](src-tauri/crates/wm-store/src/lib.rs)：SQLite 持久化和旧版数据只读导入。新库为 `adaptive-wm.db`，与旧版 `settings.json`、`profiles.db` 分开。

## 布局记忆（#366）

这是独立的 Windows 体验工具。与单窗试用、托盘程序互斥，不需要安装、管理员权限或自启。从 `app/src-tauri` 运行 `cargo build --locked -p wm-win --example window_memory` 可构建 `target/debug/examples/window_memory.exe`。

1. 打开布局记忆，切到一扇平时就在用的普通主窗口。按 **Ctrl + Shift + F8**，核对程序名和当前尺寸后确认。该程序从此刻启用。每款应用记住一个布局，再次确认会替换之前的记录。无需先手调或试用算法建议。
2. 适窗可以最小化到任务栏。只在启用后的同一显示器、工作区和缩放下，尝试让该应用同一窗口类别的新前台主窗口沿用原样。浏览器以应用为单位，无法区分网页、账号和同类窗口的用途。已有、重显和最大化窗口不调整。状态不确定、正在输入或拖动、应用自己还在变动、条件不符时跳过。只检测输入状态和时间，不读取输入内容。开新标签页不会触发。
3. **撤销单窗**时切到刚才自动调整过的窗口，按 **Ctrl + Shift + F9**。撤销不删除记忆。在本次运行中只要仍是同一个可核实窗口，且调整后外框和屏幕没有再变，可以稍后再撤销。关闭窗口、手调、换屏或退出程序后可能无法撤销。应用本身可能记住新的位置。
4. **暂停全部**保留已有记录和本次可用的撤销。列表选中一项后点“移除选中项”并确认，可删除这一项记忆。退出后停止观察，撤销记录随之清空。再次启动默认暂停，需明确启用保存的记录。

应用名、由应用身份生成的键、窗口类别、显示器键、工作区、缩放和外框保存在本机 `%LOCALAPPDATA%\AdaptiveWM\approved-layouts-v1.json`。只读已有新旧隐私名单，不读取标题、聊天或网页内容，不截图、不联网、不学习手动拖动。观察器在启用后接收 Windows 窗口事件，暂停或移除全部应用后，如还需核对撤销对象，会继续跟踪窗口生命周期，最后一项撤销结束后退订。快捷键被占用时不启动。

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
