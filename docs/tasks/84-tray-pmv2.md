# 84 · M1 托盘状态、PMv2 核对与退出收尾

> **状态：已定稿** · 日期：`2026-12-13`
>
> **基线**：`origin/main` = `da5a750`（73–82 已合入）。

本文定义 v0.4 M1 阶段托盘能力与 Per-Monitor DPI Awareness V2（PMv2）核对的拆分方案、边界与验收标准。不改前端（`app/ui/**`）、不改旧版 Python（`src/wm/**`）、**不生成额外 `.ico` 或改动打包配置**。

---

## 1. 范围与已拍板产品边界

1. **M1 托盘只放实际可用功能项（无灰色占位、无托盘适配入口）**：
   - **「退出」**：始终存在且可用，执行有序清理（停止活跃热键线程并注销热键 → 关闭存储 → 移托盘 → 退出码 0 → 释放 73 单实例互斥量）；
   - **「暂停 / 恢复」**：**仅当存在可暂停功能时显示**（如显式 `--m1-acceptance-demo` 模式下有可暂停的活跃热键分发；普通启动若无活跃热键或可暂停功能则不显示）；暂停态文案切为「恢复」、tooltip 切为「自适应窗口管理器（已暂停）」、图标切为暂停态；
   - **「撤销上一步」**：**仅在显式验收模式下、且当前存在可撤销记录（`can_undo == true`）时允许触发**（不在普通启动出现，也不以无功能灰色占位项存在）；
   - **禁止**：不添加灰色占位菜单项（如未实现的设置页/配置库占位），**不添加托盘「一键适配」入口**（点击托盘时焦点会切往任务栏，避免误动托盘/任务栏或错误前台窗）。
2. **暂停图标加载原则**：
   - 复用仓库已有暂停态设计（`docs/design/app-icon/tray-*-paused.svg` / 运行时按需渲染或轻量解码加载），**不生成额外 `.ico` 文件、不改动 `tauri.conf.json` 打包图标配置或 NSIS 打包脚本**。
3. **PMv2 真实核对（主线程 + 工作线程 + 嵌入清单）**：
   - 解决现有 `wm_win::ensure_per_monitor_v2_aware()` 只返回 `SetProcessDpiAwarenessContext` `u32` HRESULT、无法区分「清单已设为 PMv2 返回 `ERROR_ACCESS_DENIED (0x80070005)`」与「系统兼容性垫片锁定非 PMv2 返回 `0x80070005`」的盲区；
   - 提供结构化的进程/线程 DPI 感知查询与核验报告（`DpiAwarenessLevel`、`DpiInitReport`），确认主线程与新建工作线程均处于 PMv2，并在本机日志结构化记录（不含用户隐私）。

---

## 2. 独立 PR 拆分（零交叠先行，系统集成串行）

### PR 84b · `feat/84b-tray-state-core`（纯逻辑，**可与 83a 并行**）
- **类别**：纯逻辑 + 单测 + 文档（零平台依赖、零文件与 83a 交叠）。经 Gemini 4 Hydrogen High 独立审查与 CI 全绿无风险后，可核对头提交自动合并。
- **可写路径**：
  - `docs/tasks/84-tray-pmv2.md`
  - `app/src-tauri/crates/wm-core/src/tray.rs`
  - `app/src-tauri/crates/wm-core/src/lib.rs`（仅新增 `pub mod tray;` 并保留既有 `TrayRegistrationWatch` 导出兼容）
- **公共类型与核心规则（`wm_core::tray`）**：
  - `TrayLaunchMode::{Normal, AcceptanceDemo}`
  - `TrayIconKind::{Active, Paused}`
  - `TrayMenuAction::{UndoLast, TogglePause, Quit}`
  - `TrayMenuItem { action: TrayMenuAction, label: &'static str, enabled: bool }`
  - `TrayRuntimeInputs { mode: TrayLaunchMode, has_pauseable_feature: bool, paused: bool, can_undo: bool }`
  - `TrayPresentation { tooltip: &'static str, icon: TrayIconKind, items: Vec<TrayMenuItem> }`
  - `build_tray_presentation(inputs: TrayRuntimeInputs) -> TrayPresentation`：
    - 严格不变量：
      1. 永不生成灰色占位项、永不生成「一键适配」项；
      2. 仅当 `inputs.mode == AcceptanceDemo && inputs.can_undo` 时出现「撤销上一步」（且 `enabled == true`）；
      3. 仅当 `inputs.has_pauseable_feature` 时出现「暂停」（`paused == false`）或「恢复」（`paused == true`）；无此能力时即使 `paused` 被错误传 `true`，表现层仍按活跃图标与默认 tooltip 展示（防状态撕裂）；
      4. 「退出」始终位于末项且 `enabled == true`；
      5. tooltip 仅在 `has_pauseable_feature && paused` 时为 `"自适应窗口管理器（已暂停）"`，其余为 `"自适应窗口管理器"`（验收模式如需区分由日志记录，不污染暂停态语义）。
  - `TrayLifecycleState` / `ExitCoordinator`（纯逻辑防重入退出收敛状态机：确保多次点击退出或注册超时与手动退出并发时仅触发一次清理、退出码确定且不丢失用户主动退出码 `0`）。

### PR 84a · `feat/84a-pmv2-dpi-audit`（Win32 PMv2 核对，串行于 83a/83b 后）
- **类别**：Win32 平台只读查询与隔离检查（涉及 `wm-win`，须用户合并）。
- **可写路径**：
  - `app/src-tauri/crates/wm-core/src/dpi.rs`、`app/src-tauri/crates/wm-core/src/lib.rs`
  - `app/src-tauri/crates/wm-win/src/dpi.rs`（及 `native.rs` / `tests.rs`）、`app/src-tauri/crates/wm-win/src/lib.rs`
  - `app/src-tauri/crates/wm-win/examples/dpi_pmv2_check.rs`（隔离检查示例：**执行者只编译、严禁运行**）
- **核心能力**：
  - 保留 `ensure_per_monitor_v2_aware() -> u32` 向后兼容，新增 `ensure_and_verify_pm_v2() -> DpiInitReport` 与 `current_thread_dpi_awareness() -> DpiAwarenessLevel`；
  - 验证主线程及新建 `std::thread::spawn` 工作线程均真实处于 `PerMonitorAwareV2`；
  - 核对 release `AdaptiveWM.exe` 的嵌入 Windows manifest（`dpiAwareness` 含 `PerMonitorV2`）。

### PR 84c · `feat/84c-tray-pmv2-wiring`（Tauri 托盘与 PMv2 入口接线，强依赖 83c + 84a + 84b）
- **类别**：系统集成（涉及 `app/src-tauri/src/**`，须用户合并）。
- **核心能力**：
  - `main.rs` 接入 `ensure_and_verify_pm_v2()` 并在日志记录结构化核验结果（若实际非 PMv2 则记录明确告警并在动窗路径拒绝）；
  - 接入 `wm_core::tray::build_tray_presentation` 动态刷新托盘菜单、tooltip 与按需加载的暂停图标（复用已有设计、不新增 `.ico`、不改打包）；
  - 联动 83c 的热键暂停/恢复、验收模式 `undo_last`、以及统一有序退出清理；
  - 核实托盘注册确认线程与退出收敛不竞争、无残留。

---

## 3. 检查与验收

- **84b（纯逻辑）**：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`；无真机窗口操作；覆盖全部状态组合与不变量反例单测。
- **84a / 84c（系统集成）**：按 `AGENTS.md` 跑全套 `app/` npm 与 `app/src-tauri/` Cargo 检查及 NSIS 仅构建；主管在隔离 `LOCALAPPDATA` 下以自建隔离目标做真机机械验收，核对 PMv2 主/工作线程日志、托盘菜单按模式显隐、暂停/恢复联动、退出清理与零残留，禁动任何现有窗口。
