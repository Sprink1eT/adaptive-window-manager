# 79 · 窗口写入路径：按可见边框设置位置和尺寸

基线 `origin/main` `bf80d99`（已合入 73–78 与 77 IPC 契约），分支 `feat/79-window-write`，PR 目标 `main`。先单独提交本任务书，再提交实现。读过 `AGENTS.md` 硬性规则 3、4、7、8、[迁移计划](../current/plan-v0.4-tauri.md) M1、[74](74-frame-geometry.md)、[75](75-window-snapshot.md)、[76](76-undo-history.md)、[77](77-ipc-contract.md) 与旧版 `src/wm/winapi.py` 的 `set_window_rect` / `_apply_window_rect` 及 `tests/test_winapi.py` 对应 fake 用例。

## 定位与范围

在 `wm-win` 实现「把一个窗口移动/缩放到目标可见边框矩形」，这是 v0.4 第一个会动真实窗口的模块，安全第一，只执行、不决策排布。是为将来单窗适配（M3)、多窗应用（M4)、撤销恢复执行层供数。本任务只改 `app/src-tauri/crates/wm-win/**`、必要的 `app/src-tauri/crates/wm-core/**` 纯逻辑、本文与 `Cargo.lock`；不改 `app/src-tauri/src` 与 `app/ui`，IPC 接入留给后续任务。执行者只能编译真机示例与跑单元测试，不得运行真机示例、不得操作任何真实窗口。

## 与旧版的差异及理由（迁移不是照搬）

| 旧版行为（`winapi.set_window_rect`） | 新版行为 | 理由 |
| --- | --- | --- |
| 只 `IsWindow(hwnd)` 就写；无返回值，宽高不符也只重试一次后静默接受 | 写前用 75 的 `WindowIdentity` 令牌复核身份，还原后、每次写后信任回读前再复核；返回成功/部分/已改动后失败/被拒绝/跳过，并以 `counts_as_affected()` 表明是否必须计入受影响 | HWND 会被系统复用，裸句柄能写到替身窗口；调用方（含 76）必须能区分真成功、被夹住、已经动过但失败、完全没动与跳过，否则已还原的窗口会被漏回滚 |
| `IsZoomed/IsIconic` 时先 `ShowWindow(SW_RESTORE)`，仅在 `ERROR_ACCESS_DENIED` 时报错，不核实还原结果；还原失败仍继续读最大化边距设矩形 | 以 75 快照的 `showCmd` 状态决策；还原后复核身份并重读快照，必须为普通态才继续，否则拒绝 | 最大化边距是工作区溢出值，拿它算外框必错；还原是否生效以重读状态为准，不信 `ShowWindow` 返回值（其语义是「此前是否可见」，不是成功标志） |
| 最大化/最小化都直接还原，不区分后续要恢复原状态 | 同样先还原再设；还原本身不回滚到最大化/最小化 | 与旧版顺序一致；原状态（含 `showCmd` 与 placement）由调用方在写前快照给 76 撤销恢复，见下方衔接 |
| 先最大化再最小化的窗口一次 `SW_RESTORE` 只回到最大化（`WPF_RESTORETOMAXIMIZED`），旧版随即按最大化边距误设或报错 | 还原循环最多两次：每步 `SW_RESTORE` 后复核身份并重读快照，普通态才继续；不用 `SetWindowPlacement` 直接写 showCmd+`rcNormalPosition` | 循环让系统自己逐步完成坐标转换，不必处理 `rcNormalPosition` 对普通顶层窗是工作区坐标、对工具窗等依 Win32 规则是屏幕坐标的差异（任务栏在上/左时两者不同），也不解析 `placement.flags`，以重读 `showCmd` 为准；代价是一次中间态闪回最大化。`SW_RESTORE` 可能激活窗口，这一点与 `SetWindowPos` 的 `SWP_NOACTIVATE` 不同，见状态表 |
| 还原成功后设矩形被拒、写入后回读失败等路径窗口已被改动，旧版抛异常后上层无法从结果得知这扇窗动过 | 新增 `FailedAfterChange { stage, reason, actual }`：只要还原已发起或 `SetWindowPos` 已生效，后续失败都归此类并计受影响，`actual` 带当前能确认的实际矩形（读不到为 `None` 并写明） | 76 只保留调用方确认受影响的子集，漏报会丢撤销、多报只多一次回滚；已改动的失败必须让调用方据写前 placement 回滚 |
| 不查隐藏状态，会静默移动隐藏窗口（枚举层虽过滤 cloaked，直接写路径不查） | `IsWindowVisible=false` 或 DWM cloaked（`DWMWA_CLOAKED`）直接跳过，不显示、不还原、不设矩形 | 本路径只服务当前桌面的可见窗口；让隐藏窗口冒出来、或对其它虚拟桌面的 cloaked 窗口还原/移动，都可能触发桌面切换或惊动用户 |
| 窗口不在工作区时，先额外钳制挪入工作区再设目标（多一次无谓移动，且后续被拒时窗口已被挪动） | 不做预钳制、不钳制目标；首设后回读超差时用新位置（可能异 DPI 屏）的边距再设一次 | 跨屏边距变化由「写后以目的屏新边距重试」吸收，不需要写前预挪；挪位置的决定权在调用方求解结果，写入层不擅自改目标 |
| 重试判定只看宽高精确相等，位置偏差被忽略且仍算成功 | 四个分量（x/y/宽/高）都在 2px 容差内才算成功；任一超差重试一次（写后共最多两次 `SetWindowPos`） | 位置错了也可能是边距读错的信号，重试能纠正；容差与上限见「回读判定」 |
| 窗口已在目标处也发一次 `SetWindowPos` | 写前快照已在容差内时，不发平台写直接返回成功（附实际矩形） | 少一次无谓调用与闪烁；`counts_as_affected()` 对无操作成功保守计入，调用方也可比对实际矩形与写前值自行排除（多报无害） |
| 抛 `ValueError/OSError/WindowAccessDenied`，最小尺寸夹住时无声无息 | 一律返回结构化结果；平台失败附 API 名与 `GetLastError` 码，拒绝访问单列 | 不让异常穿透到调用方逐窗处理，也不能吞错误：每个出口都带原因且记日志 |
| 操作日志由上层应用层各自记录 | 本模块定义最小日志 trait 由调用方注入，每次调用恰记一条，匿名标识不含标题/原始 HWND/PID | 逐窗日志是硬性要求（AGENTS 规则 8），但写入层不写文件、不依赖具体日志实现 |

不引入新依赖与新 `windows` feature：`SetWindowPos`、`ShowWindow`、`IsWindowVisible`、`GetLastError` 都在 75 已启用的 `Win32_UI_WindowsAndMessaging` 与 `Win32_Foundation` 内，cloaked 的 `DWMWA_CLOAKED` 在同样已启用的 `Win32_Graphics_Dwm` 内；不调用 `WM_GETMINMAXINFO`，最小尺寸靠写后回读发现（与旧版一致，跨进程读最小尺寸本不可靠）。`ShowWindow` 不以 `GetLastError` 判成败（其返回值是此前可见性且没有文档化的错误码语义），一律以还原后重读到的窗口状态为准。`SetWindowPos` 对无响应窗口可能阻塞，必须在工作线程调用，也不使用 `SWP_ASYNCWINDOWPOS`——异步会让同次调用内的回读读到旧矩形。

## 公共接口与错误枚举

纯逻辑放 `wm-core::window_write`（不依赖平台），平台编排放 `wm-win::window_write`。

`wm-core::window_write`：`READBACK_TOLERANCE_PX = 2`、`MAX_SET_WINDOW_POS_ATTEMPTS = 2`、`ShowState::{Normal, Maximized, Minimized}`、`SkipReason::{Hidden, Cloaked}`、`WriteDecision::{Direct, RestoreThenDirect, SkipHidden}`、`decide_write(show_state, is_visible, is_cloaked) -> WriteDecision`、`ReadbackVerdict::{WithinTolerance, BeyondTolerance}`、`classify_readback(target, actual) -> ReadbackVerdict`、`rect_within_tolerance(actual, target, tolerance_px) -> bool`、`should_retry(target, actual, attempts_done) -> bool`、`RectDelta` 与 `rect_delta(actual, target)`。状态决策表、回读判定、重试与分类全在此，平台层只执行其结论。

`wm-win::window_write`：

```rust
pub trait WindowWriteLogger {
    fn record_window_write(&self, entry: &WindowWriteLogEntry);
}
pub struct WindowWriteLogEntry {
    pub window_log_id: u64,        // 由 WindowIdentity 混淆导出，无标题/原始句柄
    pub target: Rect,
    pub actual: Option<Rect>,      // 回读可见边框；被拒/跳过且无可信回读时为 None
    pub outcome: WriteOutcome,
}
pub enum FailedStage {
    AfterRestore,  // 还原已发起，但设矩形未成功
    AfterWrite,    // 至少一次 SetWindowPos 已生效，之后失败/状态变化
}
pub enum WriteOutcome {
    Succeeded { actual: Rect },
    Partial { actual: Rect },      // 写后超差，两次尝试仍未达标，如被最小尺寸夹住
    FailedAfterChange { stage: FailedStage, reason: WriteRejectReason, actual: Option<Rect> },
    Rejected { reason: WriteRejectReason },  // 完全没动
    Skipped { reason: SkipReason, actual: Option<Rect> },
}
pub enum WriteRejectReason {
    InvalidTarget(GeometryError),  // 目标尺寸非法/溢出，未碰平台
    WindowGone,                    // 身份复核时窗口已消失
    IdentityMismatch,              // 令牌对不上（含 HWND 已被复用）
    Snapshot(SnapshotError),       // 75 读取失败原样上带（含 DPI 上下文错误）
    AccessDenied { api: &'static str, last_error: u32 },
    ApiFailure { api: &'static str, last_error: u32 },
    RestoreNotEffective,           // SW_RESTORE 后重读仍非普通态/不可见
    StateChangedDuringWrite,       // 写后窗口变最大化/最小化/隐藏，不再对其补写
    ReadbackFailed(SnapshotError), // 已写入但回读失败，无可信实际矩形
}
pub fn write_window_rect(
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome;
```

结果另有 `counts_as_affected()`：`Succeeded`/`Partial`/`FailedAfterChange` 计受影响，`Rejected`/`Skipped` 保证完全没动不计。每种结果都有稳定码（`reason_code()`），日志条目与返回值同源：成功 `succeeded`、部分 `partial`、已改动后失败与拒绝按 `WriteRejectReason` 变体分码（如 `access_denied`、`identity_mismatch`、`restore_not_effective`、`readback_failed`）、跳过分 `hidden`/`cloaked`。`SetWindowPos` 失败从 `GetLastError()` 取码（调用前清零错误码），不 panic、不吞错误；`last_error == ERROR_ACCESS_DENIED(5)` 才归 `AccessDenied`，其余为 `ApiFailure`；`ShowWindow` 例外，不以错误码判成败（见上）。75 的 `WindowIdentity` 本任务新增只读的 `anonymous_log_id()`（对 HWND/PID/TID/进程创建时间混淆的 u64），仅供日志，不暴露原始值。

## 窗口状态处理规则

| 写前状态 | 依据 | 动作 | 结果归类 |
| --- | --- | --- | --- |
| 正常且可见 | 75 快照 `Normal` + `IsWindowVisible` 且非 cloaked | 直接用快照边距按 74 换算外框，一次 `SetWindowPos`（标志 `SWP_NOZORDER | SWP_NOACTIVATE`），写后回读 | 成功/部分/已改动后失败/拒绝 |
| 最大化且可见 | 快照 `Maximized` | `ShowWindow(SW_RESTORE)` 后复核身份并重读快照，确认普通态后用还原态新边距再设；绝不对最大化窗口直接设矩形；`SW_RESTORE` 可能激活窗口 | 两次还原后仍非普通态 → `FailedAfterChange(AfterRestore, RestoreNotEffective)` |
| 最小化且可见 | 快照 `Minimized`（75 无可见框/边距） | 同最大化：还原循环最多两次（先最大化再最小化者第一次只回最大化，第二次才回普通态），每步复核+重读；不用 `SetWindowPlacement` 以免处理 `rcNormalPosition` 工作区/屏幕坐标语义，理由见差异表 | 同上；还原后任何失败计受影响 |
| 隐藏（任意显示状态） | `IsWindowVisible=false` | 不还原、不显示、不设矩形 | 跳过 `Hidden`，附快照现可见框（无则 None） |
| cloaked（任意显示状态） | `DWMWA_CLOAKED != 0` 且可见 | 同隐藏：不还原、不设矩形，避免对其它桌面窗口动作触发切桌面 | 跳过 `Cloaked`，附快照现可见框（无则 None） |
| 跨显示器（目标位于另一屏，含负坐标、异 DPI） | 目标矩形本身 | 不钳制目标、不预挪窗口；以当前屏边距首设，回读超差时以目的屏新边距重试恰一次 | 成功/部分；矩形负坐标合法，仅宽高须为正 |

写前必复核身份：目标先经 74 校验（宽高为正、`x+width`/`y+height` 不溢出 i32），再以传入令牌复核 HWND；随后读 75 快照并要求其身份与令牌全等（复核与读快照之间被替换也要能发现）。窗口已关闭或令牌不符 → 拒绝（`WindowGone`/`IdentityMismatch`），不读不写其替身。两次系统调用无法原子，75 已声明的窗口同线程复用等残余竞态本任务不扩大承诺。

## 回读判定与容差

写后（及还原后首次设前）回读一律走 75 快照：先复核身份、再核快照身份全等、再核仍为普通态且可见。写入已生效后的复核/回读/状态失败一律归 `FailedAfterChange(AfterWrite, …)`（实际读不到为 `None`，不再采信替身或已变状态窗口的矩形），还原后设矩形前失败归 `FailedAfterChange(AfterRestore, …)` 并附还原后已核实矩形。

- 实际与目标四分量差值绝对值均 `<= READBACK_TOLERANCE_PX (2)` → `Succeeded`。
- 任一超差且已设次数 `< MAX_SET_WINDOW_POS_ATTEMPTS (2)` → 用该次回读快照的新边距重设一次；重试那次设失败或回读失败时保留首次回读实际矩形（已写入无法再读到时为 `None`）。
- 两次尝试后仍超差 → `Partial`，附最后实际矩形（典型为被最小尺寸夹住而偏大）。

容差取 2px 的理由：吸收 DWM/DPI 取整在整数边距下无法靠重试消除的尾差；比旧单窗路径的精确相等鲁棒，又明显小于最小尺寸夹住常见的几十像素量级，故不会把真夹住误判成功。旧排布校验在 `arrange/apply.py` 用 4px，本任务对单窗更紧并统一在纯逻辑常量里，需要时改一处。

## 与 76 撤销历史的衔接

写前由调用方取 75 快照并先 `begin` + `record` 压入 76 待决组（规则 7 先压栈）；本模块不依赖、不调用 76，只执行单窗写入并返回 `WriteOutcome`，调用方以 `counts_as_affected()` 决定提交的受影响子集：`Succeeded`/`Partial`/`FailedAfterChange` 一律计受影响（已改动后失败的窗口停在还原态或已移动位置，不计就永久漏回滚），`Rejected`/`Skipped` 保证完全没动、不计；若本组无受影响窗口，调用方按 76 `cancel`/`rollback` 收尾。无操作成功被保守计入，调用方与写前快照可见边框比对后可排除，多报只多一次无害回滚。还原最大化/最小化本身也是写入副作用：设矩形被拒时窗口会停留在普通态，调用方撤销时须用快照里的 placement（含 `showCmd`）恢复原状态，而不是只把矩形写回去——放置恢复的执行属于后续接入任务，本任务保证已改动路径都报 `FailedAfterChange` 并把阶段、原因与能确认的实际矩形交清楚，供其走 76 的失败重试/放弃。

## 日志

本模块不写文件、不选日志实现，只定义 `WindowWriteLogger` trait 由调用方注入；每次 `write_window_rect` 恰记一条：匿名窗口标识、目标矩形、回读矩形（无可信回读时 `None`）、结果与稳定码原因。禁止标题（类型里根本没有该字段）、原始 HWND/PID 与任何内容，`Debug` 输出同样不含标题。调用方拿到条目后写 `%LOCALAPPDATA%\AdaptiveWM\logs\` 的具体格式留待接入任务。

## 手动测试清单（主管真机执行，执行者不跑）

执行者仅在 `app/src-tauri/` 编译 `cargo build -p wm-win --example window_write_check --locked`；主管在同目录显式运行 `cargo run -p wm-win --example window_write_check --locked`。示例只操作自身创建的隔离窗口、不碰其他进程窗口（最大化/最小化场景的窗口可能短暂获得焦点，运行期间请勿键入），结束时关闭全部自建窗口句柄后立刻核查并以 0 退出；每场景打印目标、回读与判定。

- [ ] 正常移动和缩放：目标与回读在容差内，返回 `Succeeded`。
- [ ] 最大化后设置：先还原为普通态再设到目标，最终状态为普通态，返回 `Succeeded`。
- [ ] 最小化后设置：先还原再设，最终状态为普通态，返回 `Succeeded`。
- [ ] 先最大化再最小化后设置：双还原后设到目标，最终为普通态且回读在容差内，返回 `Succeeded`。
- [ ] 小于最小尺寸被夹住（极小目标）：返回 `Partial` 并打印实际矩形，不死循环（至多两次 `SetWindowPos`）。
- [ ] 窗口关闭后写入：用已销毁窗口的令牌写入，返回 `Rejected(WindowGone)`。
- [ ] 身份令牌不匹配：用另一存活窗口的令牌写本窗口，返回 `Rejected(IdentityMismatch)`，本窗口矩形不变。
- [ ] （附加）隐藏窗口写入：返回 `Skipped(Hidden)`，窗口不被显示也不移动。
- [ ] 平台拒绝与已改动后失败路径（提权窗口 `ERROR_ACCESS_DENIED`、跨 DPI 屏、cloaked、还原后被拒/复核失败/回读失败）用 fake 单元测试覆盖确定性判定并断言计受影响；示例进程自身窗口同权限无法冒充提权目标、cloaked 难以在当前桌面构造，这两项真机保持未验证并如实标注。
