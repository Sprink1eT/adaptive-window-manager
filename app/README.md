# 适窗 · Tauri 2 开发版

> **仅限构建和明确授权的隔离验收，禁止安装、裸跑和日常试用。** NSIS 安装包只供构建核对。release 可执行文件仅由获授权的验收负责人在隔离环境按对应任务清单运行。公开 Python 版下载见[仓库首页](../README.md)。

工程版本 0.4.0 在 [package.json](package.json)、[Cargo.toml](src-tauri/Cargo.toml) 的 `workspace.package.version` 和 [tauri.conf.json](src-tauri/tauri.conf.json) 中保持一致，不代表发布状态。

## 从哪里读代码

- `ui/src/`：React 和 TypeScript 界面，使用 `@tauri-apps/api` 与后端通信。接口见 [IPC 契约](../docs/tasks/77-ipc-contract.md)。
- [src-tauri/src/main.rs](src-tauri/src/main.rs)：启动时核验 DPI、检查单实例，连接托盘、运行时和 IPC。新旧版共用单实例互斥量，不要同时启动。
- [wm-core](src-tauri/crates/wm-core/src/lib.rs)：不依赖 Windows 的纯逻辑。
- [wm-win](src-tauri/crates/wm-win/src/lib.rs)：Win32、DPI 和窗口操作等平台适配。
- [wm-store](src-tauri/crates/wm-store/src/lib.rs)：SQLite 持久化和旧版数据只读导入。新库为 `adaptive-wm.db`，与旧版 `settings.json`、`profiles.db` 分开。

## 单次只读预览（#361）

这是独立的验收工具，正常启动适窗不会运行它。在 Windows 上从 `app/src-tauri` 执行 `cargo build --locked -p wm-win --example explorer_preview`。由用户主动打开 `target/debug/examples/explorer_preview.exe`。无需安装、管理员权限或托盘程序。

1. 准备一扇未最大化的文件资源管理器窗口。点预览工具的“确定”，在 5 秒内切到想看的窗口并保持静止。取消则不采样。
2. 查看两个等比例的外框。数字为物理像素，“左”和“上”相对当前屏幕工作区。预览只反映当时的尺寸、位置和缩放。没有内容布局证据，不保证调整后侧栏或列表完整。
3. 关闭预览即退出。工具不应用建议，不保存样本，不读取标题、文件或屏幕内容。它不载入托盘数据库及其中的自定义名单，仅限经用户确认、内置隐私检查和系统外壳身份核对的资源管理器。独立进程的文件夹窗口、跨屏或多屏下越出工作区、状态不明及采样两端有变化时跳过。

离线验证用 `cargo test --locked -p wm-win --example explorer_preview`，不启动窗口。验收时记录是否正常看到预览、原窗是否未变、是否愿意采用建议即可。不要回传个人桌面截图、窗口标识或文件信息。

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
