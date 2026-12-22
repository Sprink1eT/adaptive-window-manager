# 适窗 · Tauri 2 开发版

> **仅限构建和明确授权的隔离验收，禁止安装、裸跑和日常试用。** NSIS 安装包只供构建核对。release 可执行文件仅由获授权的验收负责人在隔离环境按对应任务清单运行。公开 Python 版下载见[仓库首页](../README.md)。

工程版本 0.4.0 在 [package.json](package.json)、[Cargo.toml](src-tauri/Cargo.toml) 的 `workspace.package.version` 和 [tauri.conf.json](src-tauri/tauri.conf.json) 中保持一致，不代表发布状态。

## 从哪里读代码

- `ui/src/`：React 和 TypeScript 界面，使用 `@tauri-apps/api` 与后端通信。接口见 [IPC 契约](../docs/tasks/77-ipc-contract.md)。
- [src-tauri/src/main.rs](src-tauri/src/main.rs)：启动时核验 DPI、检查单实例，连接托盘、运行时和 IPC。新旧版共用单实例互斥量，不要同时启动。
- [wm-core](src-tauri/crates/wm-core/src/lib.rs)：不依赖 Windows 的纯逻辑。
- [wm-win](src-tauri/crates/wm-win/src/lib.rs)：Win32、DPI 和窗口操作等平台适配。
- [wm-store](src-tauri/crates/wm-store/src/lib.rs)：SQLite 持久化和旧版数据只读导入。新库为 `adaptive-wm.db`，与旧版 `settings.json`、`profiles.db` 分开。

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

### 手动智能排布（Windows）

在普通窗口按 Ctrl + Alt + L 开始选窗。点击或 Alt + Tab 切换到其他窗口即可加选，Backspace 撤回，Esc 取消。至少选两个，已有组须完整选中。再次按住 Ctrl + Alt + L 查看首窗所在工作区的候选方案，空格循环切换，松开 L 应用。预览失焦、超时或窗口失效时取消。短按或刚切换方案即松手也会取消。

确认后统一记录原状并逐窗核验。没有安全方案时保持原样，部分失败时尝试恢复。无法确认恢复的成员保留在常规页的撤销记录中。自动适配无需开启。排布仅处理普通、非受保护的窗口，无法核实最小尺寸时锁定原尺寸。Ctrl + Alt + L 冲突时仍可使用分组。

### 临时偏好与排布反馈

开启自动适配后，在同一个普通窗口上连续完成两次相近的移动或缩放，适窗会为该应用在同一显示器和工作区内提供弱位置或尺寸参考。位置用于打破等距候选的平局。尺寸用于手动排布，也可在新窗保持原尺寸无法避开遮挡时作为较小的候选。无可信最小尺寸时不自动缩放。换到其他窗口手调、原窗口失效、关闭观察时，临时参考失效。原有的本地手调记录与这份临时参考分开管理。

预览切换、取消和未操作不计为用户认可。最近一次明确选择和后续修正通过本地 Rust 接口 `last_layout_report()` 分开返回，不写入文件。仅在观察已启用、整批回读匹配时跟踪至多 60 秒的手动修正。撤销、关闭观察或观察器报告任一窗口销毁时结束跟踪。选窗和观察各自分配实例编号，无法核实销毁归属时提前结束，避免将新窗口的调整计入旧窗口。指定进程验收模式不建立跟踪。汇总只含方案序号、结构和调整统计。
