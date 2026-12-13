# 82 · 提权窗口检测：UIPI 完整性级别比对与写入路径前置拦截

基线 `origin/main` `08804aa7419055b7121ab418c70e5e74a97ada2b`（73–79 已全部合入），分支 `feat/82-elevation-check`，PR 目标 `main`。先单独提交本任务书，再提交实现。读过 `AGENTS.md`（规则 4、7、8、9）、[迁移计划](../current/plan-v0.4-tauri.md)（M1）、[75](75-window-snapshot.md)、[79](79-window-write.md) 与旧版 `src/wm/_winapi_elevation.py`。

## 定位与范围

实现基于 Windows 强制完整性控制（MIC / UIPI）的提权窗口检测：比较目标窗口所属进程与本进程的**完整性级别（`TokenIntegrityLevel`）及 `TokenUIAccess` 标志**，并接入 79 的窗口写入路径（`wm_win::window_write`），在发起任何 `ShowWindow(SW_RESTORE)` 或 `SetWindowPos` 之前提前拒绝提权窗口，消除“先还原/写入失败后再报错”或误计受影响的缺陷。

- **可写路径**：
  - `app/src-tauri/crates/wm-core/src/elevation.rs`、`app/src-tauri/crates/wm-core/src/lib.rs`
  - `app/src-tauri/crates/wm-win/src/elevation.rs`（可按需拆 `elevation/native.rs`、`elevation/tests.rs`）
  - `app/src-tauri/crates/wm-win/src/lib.rs`
  - `app/src-tauri/crates/wm-win/src/window_snapshot.rs`（仅新增 `pub(crate) fn pid(&self) -> u32`；禁止对外公开裸 PID）
  - `app/src-tauri/crates/wm-win/src/window_write.rs`、`app/src-tauri/crates/wm-win/src/window_write/native.rs`、`app/src-tauri/crates/wm-win/src/window_write/tests.rs`
  - `app/src-tauri/crates/wm-win/examples/elevation_check.rs`（隔离真机检查示例；**执行者只编译、严禁运行**）
  - `docs/tasks/82-elevation-check.md`
- **禁止路径**：`app/src-tauri/Cargo.toml`、`app/src-tauri/Cargo.lock`、`app/src-tauri/crates/wm-win/Cargo.toml`（现有 `Win32_Security`、`Win32_System_Threading`、`Win32_UI_WindowsAndMessaging`、`Win32_Foundation` 已完整覆盖，无需新增 crate 或 feature）、`app/src-tauri/src/**`、`app/ui/**`、`src/wm/**`、`AGENTS.md`。

## 与旧版的差异及理由（迁移不是照搬）

| 旧版行为（`_winapi_elevation.py`） | 新版行为（`wm_core::elevation` + `wm_win::elevation`） | 理由 |
| --- | --- | --- |
| 只读布尔 `TokenElevation`，且本进程提权时写死 `if self_elevated: return False` | 读取 `TokenIntegrityLevel`（SID 末位子权威 RID）与 `TokenUIAccess`；纯函数比较 `target.integrity > self.integrity \|\| (target.integrity == self.integrity && target.ui_access && !self.ui_access)` | UIPI 的真实判定依据是完整性级别与 UIAccess，而非单纯管理员布尔值。反例 1：本进程 High (`0x3000`) 面对 System (`0x4000`) / ProtectedProcess (`0x5000`) 仍被 UIPI 拒绝，旧版漏检；反例 2：本进程 Low (`0x1000`) 面对未提权 Medium (`0x2000`) 仍被 UIPI 拒绝，旧版漏检；反例 3：同级 Medium 下目标带 `UIAccess=true`（屏幕键盘等辅助功能窗）而本进程无 `UIAccess`，UIPI 同样拦截 |
| `OpenProcess` 失败一律返回 `True`（把已退出进程误报为“提权窗口”） | 结构化返回 `ElevationCheck`：区分 `Writable`、`BlockedByUipi`、`AccessDenied`（如 `ERROR_ACCESS_DENIED` 打不开高权限/受保护进程）、`ProcessGone`（如 `pid == 0` 或 `ERROR_INVALID_PARAMETER`）、`QueryFailed` | 已关闭窗口/退出进程应归 `WindowGone`，不能误导用户说是提权窗口；真正被拒绝打开的受保护进程仍保守归为拦截写入 |
| `is_self_elevated()` 查询失败被 `bool(None)` 静默缓存成 `False` | `self_process_privilege()` 仅缓存成功结果（`OnceLock`），查询失败返回 `Err` 不缓存脏值 | 避免偶发失败永久污染进程级缓存 |
| 仅接受裸 `hwnd` 或 `pid`；79 写入路径写前未做提权预检，遇到最大化/最小化提权窗会先调用 `ShowWindow(SW_RESTORE)` 再误报 `FailedAfterChange(AfterRestore, RestoreNotEffective)` 并错误计入受影响 | 写入路径在 `prepare()` 内（`verify` + 快照 + 隐藏/cloaked 判定之后、任何还原/无操作成功/写入之前）直接按已核实身份 `identity.pid()` 检测提权；命中 `BlockedByUipi` 或 `AccessDenied` 立即返回 `WriteOutcome::Rejected { reason: WriteRejectReason::ElevatedWindow }`（`counts_as_affected() == false`） | 修复 #121 PR 已知问题：最大化/最小化提权窗不再触发无意义的 `SW_RESTORE` 与错误的 `AfterRestore` 计受影响；同时避免恰在目标处的提权窗被报成 `Succeeded` 进而污染 76 撤销栈 |
| Python 固定结构体只读 `DWORD` | `GetTokenInformation(TokenIntegrityLevel)` 严格两段式查询：先传空缓冲取 `return_length`（预期 `ERROR_INSUFFICIENT_BUFFER`），按精确字节数分配对齐缓冲再读，再检查 `GetSidSubAuthorityCount > 0` 读取末位 RID；所有打开的进程/令牌句柄用 RAII 守卫确保释放 | SID 长度可变，硬编码小缓冲在长 SID 场景可能越界或失败；RAII 杜绝句柄泄漏 |

## 公共接口与错误约定

### 1. 纯逻辑：`wm_core::elevation`

```rust
/// Windows 强制完整性级别 RID（安全标识符末位子权威值）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IntegrityLevel(u32);

impl IntegrityLevel {
    pub const UNTRUSTED: Self = Self(0x0000);
    pub const LOW: Self = Self(0x1000);
    pub const MEDIUM: Self = Self(0x2000);
    pub const MEDIUM_PLUS: Self = Self(0x2100);
    pub const HIGH: Self = Self(0x3000);
    pub const SYSTEM: Self = Self(0x4000);
    pub const PROTECTED_PROCESS: Self = Self(0x5000);

    pub const fn from_rid(rid: u32) -> Self;
    pub const fn raw(self) -> u32;
    pub const fn tier_name(self) -> &'static str; // 稳定短名：untrusted/low/medium/medium_plus/high/system/protected_process/custom
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessPrivilege {
    pub integrity: IntegrityLevel,
    pub ui_access: bool,
}

/// 纯 UIPI 拦截判定：目标完整性级别高于本进程，或同级但目标具 UIAccess 而本进程不具。
pub const fn is_uipi_blocked(
    self_privilege: ProcessPrivilege,
    target_privilege: ProcessPrivilege,
) -> bool;
```

### 2. 平台封装：`wm_win::elevation`

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElevationQueryError {
    pub api: &'static str,
    pub last_error: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElevationCheck {
    /// 目标权限不高于本进程，未被 UIPI 拦截。
    Writable,
    /// 精确读到两边令牌权限，确认受 UIPI 拦截。
    BlockedByUipi {
        self_privilege: ProcessPrivilege,
        target_privilege: ProcessPrivilege,
    },
    /// 打开目标进程或令牌被拒绝访问（典型为高权限/System/PPL 进程），保守按提权拦截。
    AccessDenied {
        api: &'static str,
        last_error: u32,
    },
    /// 目标进程已退出或 PID 为 0（窗口已消失），绝不误报为提权窗口。
    ProcessGone,
    /// 其他平台查询错误（如读取本进程令牌失败或其他系统错误码）。
    QueryFailed {
        api: &'static str,
        last_error: u32,
    },
}

impl ElevationCheck {
    /// 是否确认或保守归类为提权/UIPI 拦截（仅 BlockedByUipi 与 AccessDenied 为 true）。
    pub const fn is_elevated_block(&self) -> bool;
}

pub fn self_process_privilege() -> Result<ProcessPrivilege, ElevationQueryError>;
pub fn check_process_elevation(pid: u32) -> ElevationCheck;
pub fn check_window_elevation(hwnd: HWND) -> ElevationCheck;
pub fn check_identity_elevation(
    hwnd: HWND,
    identity: &WindowIdentity,
) -> Result<ElevationCheck, SnapshotError>;
```

平台细节：
- 打开目标进程一律仅申请最小权限 `PROCESS_QUERY_LIMITED_INFORMATION`（切勿使用 `PROCESS_QUERY_INFORMATION`，普通进程打开受保护/提权进程更容易被拒或触发安全告警）。
- `OpenProcess` 失败映射：`ERROR_ACCESS_DENIED (5)` → `AccessDenied`；`ERROR_INVALID_PARAMETER (87)` → `ProcessGone`；其余错误码 → `QueryFailed`。
- `OpenProcessToken` / `GetTokenInformation` 失败：`ERROR_ACCESS_DENIED (5)` → `AccessDenied`；其余 → `QueryFailed`。
- 禁止在任何公开类型、错误或日志中暴露原始 PID、HWND 或窗口标题。

### 3. 接入 79 窗口写入路径：`wm_win::window_write`

- `WriteRejectReason` 新增变体 `ElevatedWindow`，`reason_code()` 返回 `"elevated_window"`。
- `WriteApi` trait 新增 `fn check_elevation(&self, identity: &WindowIdentity) -> ElevationCheck`（`Win32Write` 实现直接调用 `crate::elevation::check_process_elevation(identity.pid())`）。
- 调用时机：在 `prepare()` 内、`verify` → `verified_snapshot` → `decide_write`（隐藏/cloaked 仍先 `Skipped(Hidden/Cloaked)`）之后、`Direct` / `RestoreThenDirect`（及 `run()` 中的无操作容差判断）之前执行：
  - `ElevationCheck::Writable` → 继续原流程；
  - `ElevationCheck::BlockedByUipi { .. } | ElevationCheck::AccessDenied { .. }` → 立即返回 `WriteOutcome::Rejected { reason: WriteRejectReason::ElevatedWindow }`（`counts_as_affected() == false`）；
  - `ElevationCheck::ProcessGone` → 返回 `WriteOutcome::Rejected { reason: WriteRejectReason::WindowGone }`；
  - `ElevationCheck::QueryFailed { api, last_error }` → 返回 `WriteOutcome::Rejected { reason: WriteRejectReason::ApiFailure { api, last_error } }`。
- 如此保证：
  1. 可见的正常/最大化/最小化提权窗均在动窗前被直接拒绝，**永不调用 `ShowWindow(SW_RESTORE)` 或 `SetWindowPos`**，日志记一条匿名 `elevated_window`，不计受影响。
  2. 恰好位于目标位置的提权窗同样被拒绝为 `ElevatedWindow`，不会假报 `Succeeded` 进入 76 撤销栈。
  3. 写后（极罕见竞态）若仍触发 `SetWindowPos` 返回 `ERROR_ACCESS_DENIED`，原 `WriteRejectReason::AccessDenied` 兜底路径继续保留。

## 单元测试与反例要求

- `wm-core::elevation` 纯逻辑单测（覆盖所有旧版反例）：
  - Medium vs High → blocked；High vs High → writable；High vs Medium → writable；
  - **旧版缺陷反例 1**：High (`0x3000`) vs System (`0x4000`) / ProtectedProcess (`0x5000`) → blocked；
  - **旧版缺陷反例 2**：Low (`0x1000`) vs Medium (`0x2000`) → blocked；
  - **旧版缺陷反例 3**：Medium (`ui_access=false`) vs Medium (`ui_access=true`) → blocked；双方均为 `ui_access=true` → writable；本进程 `ui_access=true` 对 `false` → writable；低级 `ui_access=true`（Low + UIAccess）对高级（Medium + no UIAccess）→ 仍 blocked（完整性级别优先）。
- `wm-win::elevation` fake 平台单测：
  - `OpenProcess` 返回 `ERROR_ACCESS_DENIED` → `AccessDenied`（`is_elevated_block() == true`）；
  - **旧版缺陷反例 4**：`pid == 0` 或 `OpenProcess` 返回 `ERROR_INVALID_PARAMETER` → `ProcessGone`（`is_elevated_block() == false`）；
  - `OpenProcessToken` / `GetTokenInformation` 返回 `ERROR_ACCESS_DENIED` → `AccessDenied`；其他错误码 → `QueryFailed`；
  - 本进程读取失败 → `QueryFailed`；正常两边对比返回 `Writable` 或 `BlockedByUipi`。
- `wm-win::window_write` fake 单测：
  - 正常态提权窗（含恰好已在目标容差内）→ `Rejected(ElevatedWindow)`、`counts_as_affected() == false`、`reason_code() == "elevated_window"`、断言 `set_window_pos` 与 `show_restore` 调用次数均为 0、日志恰记 1 条；
  - 最大化提权窗与最小化提权窗 → `Rejected(ElevatedWindow)`、`counts_as_affected() == false`、断言 `show_restore` 调用次数为 0（证明修复 #121 误报 `AfterRestore`）；
  - `ElevationCheck::AccessDenied` → 同上归 `Rejected(ElevatedWindow)`；
  - `ElevationCheck::ProcessGone` → `Rejected(WindowGone)`（绝不误报成 `ElevatedWindow`）；
  - `ElevationCheck::QueryFailed` → `Rejected(ApiFailure { .. })`（不静默放行）；
  - 隐藏/cloaked 窗口优先返回 `Skipped(Hidden/Cloaked)`，不触发提权检查。

## 手动测试清单（主管真机执行，执行者只编译不跑）

执行者仅在 `app/src-tauri/` 编译 `cargo build -p wm-win --example elevation_check --locked`；主管在核查示例源码确认**没有任何获取/枚举外部 HWND 的路径**后，运行 `cargo run -p wm-win --example elevation_check --locked`。

示例行为要求：
- 严禁调用 `EnumWindows`、`FindWindow*`、`GetForegroundWindow` 等任何获取外部窗口句柄的 API。
- 打印本进程自身 `self_process_privilege()`（完整性级别名、RID 十六进制、`ui_access` 布尔值，不打印 PID）。
- 创建一个隔离的自建窗口：
  1. 调用 `check_window_elevation(hwnd)` 与 `check_identity_elevation(hwnd, &identity)`，均断言为 `Writable`；
  2. 调用 `write_window_rect` 移动/缩放自建窗口，断言 `Succeeded` 并打印目标与回读矩形；
  3. 销毁自建窗口，核查已关闭窗口返回 `ProcessGone` / `WindowGone`，确认零窗口残留后以 0 退出。
- 手动清单勾选：
  - [ ] 本进程完整性级别与 `ui_access` 正常读出（普通终端应为 `medium` `0x2000`, `ui_access=false`）。
  - [ ] 自建隔离窗口 `check_window_elevation` / `check_identity_elevation` 均为 `Writable`。
  - [ ] 自建隔离窗口经接入 82 后的 `write_window_rect` 移动/缩放返回 `Succeeded`，误差在容差内。
  - [ ] 自建窗口关闭后无残留，再测复核返回 `WindowGone` / `ProcessGone`。
  - [ ] 跨级别/提权（`BlockedByUipi`、`AccessDenied`）与 `UIAccess` 分支由纯逻辑与 fake 单测穷尽覆盖；真机不操作任何外部提权窗口，如实标注未在真机对真实提权进程执行写入。

## 验收命令

- `app/src-tauri/`：
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `cargo test --workspace --locked`
  - `cargo build -p wm-win --example elevation_check --locked`
  - `cargo build -p wm-win --example window_write_check --locked`
