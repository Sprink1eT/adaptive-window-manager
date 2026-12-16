# 83 · M1 平台接入：Win32 热键、窗口写入/撤销恢复与 77 IPC 契约接线

> **状态：已定稿** · 日期：`2026-12-13`
>
> **基线**：`origin/main` = `da5a750`（PR #123 任务 82 提权窗口检测已合入；73–82 全部就绪）。

本文依据 `AGENTS.md`、`docs/current/plan.md`、`docs/current/plan-v0.4-tauri.md`（§2–§6、M1）、`docs/archive/handoff/v0.4-astra-supervisor.md` 以及任务 [73](73-single-instance.md)–[82](82-elevation-check.md) 定稿。不改前端（`app/ui/**`）和旧版 Python（`src/wm/**`）。

---

## 1. 目标、非目标与已拍板的产品边界

### 1.1 目标
将 M1 已落地的独立能力（75 窗口快照、76 事务式撤销历史、77 IPC 契约 v1、78 热键纯逻辑、79 窗口写入、80 设置存储、82 提权检测）通过受控的 Win32 适配层与 Tauri 运行时协调器接通，并在**显式验收模式**下端到端验证真实热键驱动的「工作区居中 75% → 真实撤销恢复」。

### 1.2 非目标（严禁越界）
- 不改 `app/ui/**` 前端代码与样式、不修改 `contract-v1.json` 线缆结构；
- 不改 `src/wm/**` 旧版 Python 生产代码；
- 不实现全桌面窗口枚举与图标缓存（`list_windows` 保持 `not_implemented`，见 77 §已知留白）；
- 不实现 M2 叠放切换坞、M3 自动探测、M4 多窗排布或 M5 界面页面；
- 托盘菜单与 PMv2 核对归 [任务 84](84-tray-pmv2.md)。

### 1.3 已拍板硬性规则
1. **启动热键注册（保存表与实际注册表分离）**：
   - 启动时从 `wm-store::SettingsStore` 读取持久化热键表，仅对当前运行模式下**允许注册的活跃动作**逐条调用 `RegisterHotKey`；
   - 遇外部占键（`ERROR_HOTKEY_ALREADY_REGISTERED = 1409`）或单条平台注册失败时，**仅跳过该项并匿名记录**（动作名、规范弦、API 与 Win32 错误码），其余热键正常注册；**绝不把启动跳过的项当作解绑回写进保存表**；
   - 后端严格区分「已保存配置表（`saved`）」与「实际生效注册表（`active_registered`）」；运行中调用 `plan_rebind` 时，`current` 必须始终传入 `active_registered`。
2. **运行中改键（整表校验 + 活跃子集原子重绑 + 落盘失败回滚）**：
   - 严格按 77 契约：`set_hotkey_bindings` 输入表缺失的动作等于解绑（`None`），**不要求传满全部 10 项**；同一动作重复出现按 `invalid_argument { field: "bindings", reason: "duplicate_action" }` 拒绝（须补回归测试）；
   - 全表校验（重复动作、逐条 `parse_persistent`、内部规范化重复、保留组合 `Win+L`）通过后，仅对当前模式活跃动作子集执行 `plan_rebind(active_registered, active_target, RESERVED_COMBOS)` 两阶段步骤（先全注销、再全注册）；
   - 注册任一步失败，立即执行 `plan.rollback_steps(completed)` 原子回滚到原实际注册表，**且不写入数据库**；
   - 若系统注册成功但**数据库落盘失败**，同样**必须将实际 Win32 热键注册回滚到旧实际快照**，绝不让内存/系统热键与数据库静默分叉；
   - 回滚成功返回 `outcome = "rolled_back"`（附失败动作/弦与原表回读）；回滚再失败返回 `outcome = "rollback_failed"`，如实回报当场可确认的实际状态并记匿名日志。
3. **普通启动 vs 显式验收模式（不抢未实现动作键）**：
   - **普通启动（默认，含 `--autostart`）**：**禁用所有演示动窗行为，且不向系统注册任何未实现动作的全局热键**（M1 普通启动活跃注册集合为空，不抢占用户日常软件或旧版快捷键）；设置、热键保存与旧版一次性只读导入正常生效。
   - **显式验收模式（唯一入口 `--m1-acceptance-demo`）**：绝不持久化、绝不随 `--autostart` 带入；**第二实例启动带或不带 `--m1-acceptance-demo` 均被 73 单实例互斥量拦截并退出，绝不切换已有运行实例的模式**。验收模式下仅允许注册 `fit`（默认 `Ctrl+Alt+F`）与 `undo`（默认 `Ctrl+Alt+Z`），**不抢其余 8 个未实现动作的键**：
     - `fit`：取当前前台窗口 → 75 快照 → 隐私应用检查 → 82 提权检测 → 计算窗口所在显示器工作区居中且宽 = 工作区宽 × 75%、高 = 工作区高 × 75%（物理像素）→ 写入前 76 `begin` + `record(identity, pre_snapshot)`（含原可见矩形与 `showCmd`/`placement`）→ 79 写入 → 无变化不入栈，有变化/部分生效/已改动后失败均计受影响提交；
     - `undo`：驱动 76 `undo()` → 逐项 `next_item()` → **重核窗口身份**（75 `verify_window_identity`）+ 82 提权预检 → 恢复原可见矩形和 `showCmd`/`placement` → 逐项 `confirm`，失败保留真实匿名原因码并留待 `retry_undo` / `abandon_undo`。
4. **隐私与权限 Fail-Closed（无法确认即拒绝动窗）**：
   - 隐私应用列表来自 `wm-store::get_local_only_apps()`（强制包含 `wechat.exe`、`weixin.exe`）；
   - **隐私身份（进程名查询）或提权/UIPI 权限任一项无法确认（例如查询失败、拒绝访问、进程异常）时，一律拒绝动窗（Fail-Closed）**，不放行写入、不读标题、不截图、不入撤销栈；
   - 匿名日志落盘 `%LOCALAPPDATA%\AdaptiveWM\logs\adaptive-wm.log`，仅记操作、匿名窗口标识（`anonymous_log_id()` / 不透明 `windowId`）、目标与回读矩形、`showCmd`、结果与稳定码原因，严禁标题、内容、完整进程路径、原始 HWND/PID 与密钥。

---

## 2. 已批准接口决策（必须同步写进对应 PR 说明）

| 编号 | 变更位置 | 已批准结论 | 关键不变量 |
| --- | --- | --- | --- |
| **IC-1** | `wm-win::window_write::WriteOutcome` | `Succeeded { actual: Rect, changed: bool }` | 普通态写前已在 2px 容差内 → `changed: false` 且 `counts_as_affected() == false`（不入栈）；最大化/最小化经 `SW_RESTORE` 还原后即使恰好落入容差内 → `changed: true` 且 `counts_as_affected() == true`（`showCmd` 已变必须入栈）；**已改动后的任何异常均走 `FailedAfterChange`，绝不可降级为未改动** |
| **IC-2** | `wm-core::undo_history::UndoHistory` | 新增只读 `summary() -> UndoSummary` | 返回相位与各计数，严格按 77 契约验证 `canUndo` / `phase` / `historyDepth` / `activeItemCount` / `failedCount`；`retry_required` 相位的 `lastFailure` 由运行时保留真实匿名失败原因（不透明 `windowId` + 合法稳定码 `reasonCode`） |
| **IC-3** | 77 IPC 契约接线（不改线缆结构、不改前端） | 分离已保存表与实际注册表 | 严格按 77：输入缺失动作等于解绑（不要求传满 10 项），重复动作拒绝并补回归测试；全表校验后仅对实际活跃子集重绑；落盘失败亦须回滚实际旧快照；不可把启动跳过当作解绑；回滚失败如实报可确认状态 |
| **IC-4** | `Cargo.toml` 本地依赖与现有 feature | 按各分项实际所需增量开启，零新增第三方 crate | 83a 仅在 `wm-win/Cargo.toml` 增开 `Win32_UI_Input_KeyboardAndMouse`；83b 仅增开 `Win32_Graphics_Gdi`；83c 仅在 `app/src-tauri/Cargo.toml` 增本地依赖 `wm-store = { path = "crates/wm-store" }` |
| **IC-5** | 显式验收模式入口 | 唯一 CLI 开关 `--m1-acceptance-demo` | 不持久化、不随 `--autostart` 带入；普通模式不抢演示键；第二实例不得切换已有实例模式 |

---

## 3. PR #119（任务 78）与 PR #121（任务 79）及 #123（任务 82）后续处置表

| 来源 | 已知问题 / 审查建议 | 83 处置方案 | 归属 PR |
| --- | --- | --- | --- |
| #119-1 | `plan_rebind` 不校验 `is_persistent` | 在 `wm-win::hotkey` 与 IPC `set_hotkey_bindings` 入口双重强制 `is_persistent()` / `parse_persistent` | 83a + 83c |
| #119-2 | `plan_rebind` 全有或全无，启动需降级且 `current` 须为实际已注册集 | 启动逐条注册（遇 1409 跳过并匿名记录），独立维护 `active_registered`；运行中仅传 `active_registered` 给 `plan_rebind` | 83a |
| #119-3 | 计划未建模 `repeat` / `allow_no_modifier` | M1 固定 `repeat=false`（带 `MOD_NOREPEAT`）与 `allow_no_modifier=false`，暂不扩 78 签名 | 明确留白 |
| #119-4 | 78 对拍样例未覆盖部分安全标点/别名 | 不混入系统集成 PR | 不混入 83 |
| #119-5 | 与 77 IPC 映射（`HotkeyError`→`HotkeyErrorCode`、动作名↔`HotkeyAction`、`Win+L`→`HotkeyReservedHit`） | 绑定层穷尽 `match` 双向转换，严禁匹配错误文案 | 83c |
| #119-6 | `hotkey.rs` 588 行与 `with_label` 重复 | 未超 600 行，不顺手重构 | 不动 |
| #121-1 | 无操作成功 `counts_as_affected()` 误报导致空改动入栈 | 按 IC-1 引入 `changed: bool`（区分 `prepared.restored` 与无操作） | 83b |
| #121-2 | `run()` 中 `inconsistent_snapshot()` 在已还原态仍返 `Rejected` | 改为 `failed_after_change(false, prepared.restored, ...)`，绝不把已改动后异常降为未改动 | 83b |
| #121-3 | 提权窗或关闭窗多报 `AfterRestore`，撤销需走放弃分支 | 提权部分已由 #123 前置拦截；还原途中关闭仍如实报 `FailedAfterChange(AfterRestore, WindowGone)`；撤销遇关闭/身份不符确认失败交 `abandon_undo` | 83b + 83c |
| #121-4 + #123 | `window_write.rs` 随 82 增至 623 行（超 600 行）、`show_restore` 不可达分支、`reason_code()` 日志区分是否已改动 | 拆 `window_write` 为子模块（单文件 ≤ 400 行）；清理 `show_restore` 不可达分支；日志明确区分 `outcome_kind` 与稳定码 `reason_code` | 83b |
| #123 建议 | `elevation/native.rs` 的 3 条可选防御性建议 | 非缺陷，本任务不顺手修改 `elevation/native.rs` | 不动 |

---

## 4. 可审核独立 PR 拆分与调度计划

遵循「一 PR 一件事、二级子工作树、最多 2 实施、接口交叠串行」：

- **默认执行者**：Ember 1.1 Max（`--agent opencode --model 'opencode/muse-ember-1.1-free#max'`；12 月 15 日前复查限免额度，禁止静默转付费）。
- **独立审查者**：Gemini 4 Hydrogen High（只读核对范围、契约、FFI/句柄、回滚、隐私与反例）。
- **风险与升级**：Gemini 4 Neon High 负责风险/升级裁决与隔离真机机械验收。
- **合并权限**：83a、83b、83c 均含系统集成或真实窗口操作，**一律由用户合并**；任务 84b（`wm-core::tray` 纯逻辑）经独审与 CI 全绿无风险可核头自动合并。
- **执行节奏**：优先热键撤销链路；首批并行 **83a** 与 **84b**（零文件交叠），随后按依赖与文件交叉串行推进 **83b → 83c → 84a / 84c**（等用户合并期间可推进无文件交叠的独立项）。

### PR 83a · `feat/83a-win32-hotkey`（Win32 全局热键引擎）
- **可写路径**：
  - `docs/tasks/83-hotkey-undo-wiring.md`
  - `app/src-tauri/crates/wm-win/Cargo.toml`（仅增 `Win32_UI_Input_KeyboardAndMouse`）
  - `app/src-tauri/crates/wm-win/src/lib.rs`
  - `app/src-tauri/crates/wm-win/src/hotkey.rs`（及 `hotkey/native.rs`、`hotkey/tests.rs`，单文件 ≤ 400 行）
  - `app/src-tauri/crates/wm-win/examples/hotkey_check.rs`（隔离自建验证示例：**执行者只编译、严禁运行**）
- **核心设计**：
  - 抽象 `HotkeyBackend` trait（`register(id, modifiers, vk)`、`unregister(id)`），Fake 单测覆盖全部故障与回滚分支；
  - Win32 实现 `Win32HotkeyRuntime`：专用后台消息线程 + `HWND_MESSAGE` 消息窗口（不阻塞 Tauri UI 线程），接收 `WM_HOTKEY` 分发 `(action, combo)` 回调；同步通道支持运行中 `rebind_atomic`、`rollback_to`（供 83c 落盘失败时恢复原注册快照）、`set_paused(bool)` 与优雅 `shutdown()`（注销全部 ID、销毁窗口、join 线程，零残留）；
  - 启动 `register_startup(entries)`：逐条校验 `is_persistent()` 与 `RESERVED_COMBOS`，遇 `1409` 或平台失败仅跳过该条并输出结构化 `StartupHotkeyReport { registered, skipped }` 及匿名日志，其余正常注册；
  - 运行中 `rebind_atomic(target)`：基于内部 `active_registered` 调 78 `plan_rebind` 两阶段执行，任一步失败立即 `rollback_steps(completed)`，区分 `Applied` / `RolledBack { failed_action, failed_combo, last_error, active }` / `RollbackFailed { failed_action, failed_combo, last_error, active }`；
  - 注入 `HotkeyLogger` trait，逐动作记录匿名日志（动作名、规范弦、阶段、结果与 `GetLastError` 码）。

### PR 83b · `feat/83b-write-restore-polish`（写入补齐、撤销恢复执行器、隐私进程名与工作区查询）
- **前置依赖**：83a 合并（因共改 `wm-win/Cargo.toml` 与 `wm-win/src/lib.rs` 串行）。
- **可写路径**：
  - `app/src-tauri/crates/wm-core/src/undo_history.rs`（IC-2 只读 `summary()` 与 77 相位计数单测）
  - `app/src-tauri/crates/wm-core/src/window_write.rs`（居中 75% 纯函数 `centered_work_area_rect`）
  - `app/src-tauri/crates/wm-win/Cargo.toml`（仅增 `Win32_Graphics_Gdi`）
  - `app/src-tauri/crates/wm-win/src/lib.rs`
  - `app/src-tauri/crates/wm-win/src/window_write.rs` 及拆分后的 `window_write/` 子模块（IC-1 `changed: bool`、修复 `inconsistent_snapshot`、拆至 ≤ 400 行/文件、清 `show_restore` 不可达分支）
  - `app/src-tauri/crates/wm-win/src/window_restore.rs`（及 `native.rs` / `tests.rs`）
  - `app/src-tauri/crates/wm-win/src/process_privacy.rs`（按已核实 `WindowIdentity` 只读提取小写可执行名 basename，**查询失败返回显式错误，调用方按 Fail-Closed 拒绝动窗**，绝不泄漏完整路径）
  - `app/src-tauri/crates/wm-win/src/monitor.rs`（PMv2 校验下按 HWND 查所在显示器物理工作区矩形 `window_work_area(hwnd)`）
  - `app/src-tauri/crates/wm-win/examples/window_restore_check.rs`（仅自建隔离窗：**执行者只编译、严禁运行**）
- **撤销恢复执行器 `restore_window_snapshot` 语义**：
  1. 复核 `WindowIdentity`（75）→ 失败返 `WindowGone` / `IdentityMismatch`；
  2. 执行 82 提权预检 → 非 `Writable`（含 `BlockedByUipi`/`AccessDenied`/`QueryFailed`）一律拒绝（Fail-Closed）；
  3. 检查隐藏/cloaked 状态；
  4. 按写前保存的 `pre_snapshot.state` 恢复：`Normal` 调 `write_window_rect`；`Maximized`/`Minimized` 调 `SetWindowPlacement` 恢复原 `flags`/`show_cmd`/`min_pos`/`max_pos`/`normal_rect` 并重核身份与重读 75 快照核验状态；
  5. 每次恢复恰记一条匿名 `WindowRestoreLogEntry`。

### PR 83c · `feat/83c-tauri-runtime-wiring`（Tauri 运行时、77 IPC 接线与显式验收演示模式）
- **前置依赖**：83a + 83b 合并。
- **可写路径**：
  - `app/src-tauri/Cargo.toml`（仅增本地依赖 `wm-store = { path = "crates/wm-store" }`）
  - `app/src-tauri/src/main.rs`（解析 `--m1-acceptance-demo`、初始化运行时与单实例不切换模式边界、退出优雅停热键与关库）
  - `app/src-tauri/src/ipc/commands.rs`（接入 8 个命令；`ipc_handshake` 保留原实现；`list_windows` 保持 `not_implemented`）
  - `app/src-tauri/src/runtime/`（`mod.rs`、`hotkeys.rs`、`undo_service.rs`、`demo_actions.rs`、`window_ids.rs`、`logging.rs`，单文件 ≤ 400 行）
- **关键不变量**：
  - 启动打开 `%LOCALAPPDATA%\AdaptiveWM\adaptive-wm.db` 并执行幂等 `import_legacy_if_needed`，结果匿名记日志；
  - `set_hotkey_bindings` 缺失动作 = 解绑，不要求传满 10 项，重复动作拒绝；系统重绑成功后写库，若写库失败必须立刻将实际热键回滚到重绑前旧快照；
  - `window_ids.rs` 为每个 `WindowIdentity` 分配会话内不透明不可逆 ID，关闭后不复用；
  - 每次 76 相位变更按 77 校验后发射 `ipc://undo-state-changed`；`retry_required` 的 `lastFailure` 保留真实匿名失败原因码；
  - 真实动窗与撤销恢复均在 PMv2 工作线程执行，不阻塞 Tauri 主线程与热键消息线程；
  - 显式 `--m1-acceptance-demo` 模式仅注册 `fit` 与 `undo`，隐私或提权无法确认一律拒绝动窗。

---

## 5. 测试矩阵

### 5.1 自动化测试矩阵（单测 / Fake 故障注入 / 契约验证）

| 编号 | 维度 | 用例与触发条件 | 预期行为与断言 | 归属 |
| --- | --- | --- | --- | --- |
| **T-01** | 启动热键占键降级 | 活跃动作含 `fit`、`undo`，Fake 模拟 `fit` 返 `1409`，`undo` 成功 | 仅跳过 `fit` 并匿名记日志；`undo` 正常注册；`active_registered` 仅含 `undo`，`saved` 保留两者（不把跳过当作解绑） | 83a / 83c |
| **T-02** | 普通启动不抢键（IC-5） | 无 `--m1-acceptance-demo` 或带 `--autostart` 启动 | `RegisterHotKey` 调用次数 `= 0`；`list_hotkey_bindings` 返保存表；`set_hotkey_bindings` 落盘但不抢系统热键 | 83c |
| **T-03** | 验收模式仅激活 2 键 | 带 `--m1-acceptance-demo` 启动，保存表含全部 10 项 | 仅对 `fit`、`undo` 调 `RegisterHotKey`；其余 8 键零注册；第二实例带/不带该参数均退出不改首实例模式 | 83c |
| **T-04** | 非持久化热键拒绝（#119-1） | 传入 `Shift+F` 或裸 `F` | 返 `HotkeyInvalidChord { NotPersistent / MissingModifier }`；系统与库零改动 | 83a / 83c |
| **T-05** | 缺失即解绑与重复动作拒绝（IC-3） | 1. 仅传 2 条动作（省略其余 8 项）；2. 同一动作出现两次；3. 规范化重复与 `Win+L` | 1. 省略的 8 项全部解绑为 `None`（不要求传满 10 项）；2. 返 `invalid_argument(bindings, duplicate_action)`；3. 分别返 `hotkey_target_duplicates` / `hotkey_target_reserved` | 83c |
| **T-06** | 运行中互换键位原子成功 | 验收模式下 `fit` 与 `undo` 互换组合键 | 先全注销再全注册，返 `applied`，`active_registered` 与库同步 | 83a / 83c |
| **T-07** | 注册失败与落盘失败双重原子回滚（IC-3） | 1. 第 2 步系统注册 1409 失败；2. 系统注册全成功但模拟数据库落盘失败 | 1. 自动回滚原热键、不写库、返 `rolled_back`；2. 自动把系统热键回滚回旧实际快照、返合理错误/回滚态，系统与库不静默分叉 | 83a / 83c |
| **T-08** | 回滚再失败降级上报 | 回滚重注册原键时模拟再次失败 | 返 `rollback_failed`，不写库，`active_registered` 如实反映可确认实际态并匿名记日志 | 83a / 83c |
| **T-09** | `current` 严格取实际注册集（#119-2） | 启动 `fit` 被占跳过仅 `undo` 注册；运行中改 `fit` 为空闲键 | `plan_rebind` 的 `current` 仅含 `undo`，不对未注册的 `fit` 错发 `UnregisterHotKey` | 83a / 83c |
| **T-10** | 居中 75% 纯几何计算 | 1080p、2K 含任务栏、负坐标副屏、奇数宽高工作区 | 严格落在工作区内，宽/高为 75%，居中误差 ≤ 1px，无 i32 溢出 | 83b |
| **T-11** | 无变化不入栈（IC-1 / #121-1） | 普通态窗口写前已在目标 2px 容差内 | 不调用 `SetWindowPos`，返 `Succeeded { changed: false }`，`counts_as_affected() == false`，76 调 `cancel()` 栈深不变 | 83b / 83c |
| **T-12** | 还原后恰在容差仍计受影响（IC-1） | 最大化窗经 `SW_RESTORE` 还原后普通框恰在目标 2px 内 | 返 `Succeeded { changed: true }`，`counts_as_affected() == true`，入撤销栈且撤销能还原回最大化 | 83b / 83c |
| **T-13** | 隐私与权限 Fail-Closed | 1. 进程名命中 `wechat.exe`/`weixin.exe` 或自定义隐私项（大小写无关）；2. 进程名查询失败/拒访；3. 82 返回 `BlockedByUipi`/`AccessDenied`/`QueryFailed` | 一律拒绝动窗、不入撤销栈、不读标题、日志不记完整路径，仅记匿名拒绝码 | 83b / 83c |
| **T-14** | 已改动后异常不降级（IC-1 / #121-2） | `Partial`、还原后失败、写入后失败、`prepared.restored == true` 时 `inconsistent_snapshot` | 一律归 `Partial` 或 `FailedAfterChange` 且 `counts_as_affected() == true`，绝不降级为未改动 | 83b / 83c |
| **T-15** | 撤销重核身份与状态恢复 | 1. 普通态恢复原矩形；2. 最大化恢复 `SW_SHOWMAXIMIZED` + `rcNormalPosition`；3. 最小化恢复 `SW_SHOWMINIMIZED`；4. 关闭窗（`WindowGone`）或替身窗（`IdentityMismatch`） | 1–3 回读匹配并 `confirm(true)`；4 绝不误写替身窗，`confirm(false)` 进入 `retry_required` 且 `lastFailure` 保留真实匿名原因码 | 83b / 83c |
| **T-16** | `UndoHistory::summary()` 与 76/77 闭环（IC-2） | 遍历 `idle`/`pending`/`restoring`/`retry_required`，测试 `undo_last`/`retry_undo`/`abandon_undo` | 全部计数与 `UndoState::validate()` 一致；相位切换经校验发 `ipc://undo-state-changed`；放弃项逐窗记匿名日志不记成功 | 83b / 83c |
| **T-17** | 设置存储与旧版只读导入接线 | `get_settings`/`set_settings` 往返；首次导入旧版 `settings.json`/`profiles.db` | 回读一致；旧文件零修改；二次启动幂等 `AlreadyDone` | 83c |
| **T-18** | 隐私与日志脱敏审计 | 注入含敏感标题与用户名路径的测试数据 | 日志、IPC 错误、事件与 `Debug` 均无标题、无完整路径、无原始 HWND/PID；`windowId` 不可逆推导 HWND | 83a/b/c |
| **T-19** | 暂停态与退出零残留 | 暂停态收到 `WM_HOTKEY`；退出调 `shutdown()` | 暂停态保留注册但不触发动作；退出全量注销热键、销毁消息窗、join 线程零残留 | 83a / 83c |

### 5.2 主管 Windows 隔离真机机械验收清单（**仅自建隔离目标，严禁动任何现有窗口**）

> **铁律**：执行者只编译不运行；主管须逐行审计示例源码确认无任何外部窗口枚举或篡改路径，在独立隔离 `LOCALAPPDATA` 下运行，**绝不触碰用户现有窗口（含任何真实微信或管理员窗口）**。

1. **83a 真实热键隔离验证（`cargo run -p wm-win --example hotkey_check --locked`）**：
   - [ ] 使用非常用测试键（如 `Ctrl+Alt+Shift+F19` / `F20`）注册，先由隔离占位线程占用一键验证启动 `1409` 跳过该项、另一项正常注册；
   - [ ] 通过真实 `RegisterHotKey` + 真实 `WM_HOTKEY` 回调链路验证回调送达、暂停态忽略与匿名日志记录；
   - [ ] 运行中互换两测试键成功；运行中把目标改成被隔离占位线程占用的键触发 `1409` 并验证原子回滚回原两键；
   - [ ] 退出后独立探针可立即重新 `RegisterHotKey` 原测试键（证明零热键残留），退出码 0。
2. **83b 窗口恢复隔离验证（`cargo run -p wm-win --example window_restore_check --locked`）**：
   - [ ] 自建普通态隔离窗：写前矩形与 `showCmd` → 写入居中 75%（误差 ≤ 2px）→ 二次同目标写入返 `Succeeded { changed: false }` → 撤销恢复回原矩形（误差 ≤ 2px）与原 `showCmd`；
   - [ ] 自建最大化隔离窗：写前 `MAXIMIZED` + `rcNormalPosition` → 写入目标 → 撤销恢复回 `MAXIMIZED` 且 `rcNormalPosition` 一致；
   - [ ] 自建最小化隔离窗：写前 `MINIMIZED` → 写入目标 → 撤销恢复回 `MINIMIZED`；
   - [ ] 销毁自建隔离窗后撤销返 `WindowGone`；用另一自建窗令牌撤销返 `IdentityMismatch` 且原窗矩形不变；
   - [ ] 自建隔离窗隐私名单模拟（把自建示例自身进程 basename 加入隔离隐私列表）与假提权测试均验证拒绝动窗；全部自建窗口句柄销毁核查通过，退出码 0。
3. **83c 端到端集成隔离验收（release 二进制 + 隔离 `LOCALAPPDATA` + 自建隔离前景测试窗）**：
   - [ ] **普通启动**：启动 release `AdaptiveWM.exe`，确认日志 `acceptance_demo=false`、注册热键数 `= 0`、托盘就绪；再启动带 `--m1-acceptance-demo` 的第二实例，确认被单实例拦截退出且首实例仍保持普通模式；托盘退出码 0、零残留；
   - [ ] **显式验收模式**：启动 `AdaptiveWM.exe --m1-acceptance-demo`，确认仅注册 `fit` 与 `undo`（其余 8 键零注册）；配合自建隔离前景测试窗记录逐窗写前矩形/`showCmd` → `fit` 目标（居中 75%）与回读 → 二次 `fit` 无变化不入栈 → `undo` 恢复原矩形与 `showCmd` → 托盘正常退出、热键全注销、自建窗已销毁；
   - [ ] 隐私应用跳过以「隔离库隐私列表加入自建测试窗进程名」真机复核拒绝动窗；跨完整性提权窗跳过继续以 82/83b 的纯逻辑与 fake 单测作为确定性证据，真机不碰任何外部管理员窗；
   - [ ] 审阅隔离目录 `logs/adaptive-wm.log` 全文，确认零标题、零完整进程路径、零原始 HWND/PID。

### 5.3 留给用户的观感验收清单（83c PR 合并前）
- [ ] 普通双击启动后日常快捷键不被抢占；
- [ ] 显式使用 `--m1-acceptance-demo` 启动后，在自选测试窗口体验 `Ctrl+Alt+F` 居中至工作区 75% 与 `Ctrl+Alt+Z` 撤销的响应观感；
- [ ] 如有需要，由用户本人自行决定是否在个人隔离窗口验证隐私名单配置体验。

---

## 6. 仓库检查命令（每个 PR 合并前必跑）

1. `app/`：`npm ci`、`npm run lint`、`npm test`、`npm run build`
2. `app/src-tauri/`：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`、对应隔离示例 `cargo build -p wm-win --example <name> --locked`
3. 83c 或改动应用入口/依赖时回 `app/` 跑：`npm run tauri -- build --bundles nsis`（或 `--ci --no-sign -- --locked`）
