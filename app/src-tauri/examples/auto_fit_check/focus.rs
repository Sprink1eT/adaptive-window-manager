//! 焦点闸门与 phase_focus（#168 第 3 轮）：观察 tap 一次性有界闸门截住
//! 新窗事件，回读确认前台与焦点在放行适配之前已落到对照窗。
//! 通道故障与置前台返回零严格分开报告，对照窗归属与输入守卫只读观测，
//! 绝不输出裸句柄、进程/线程号或标题，绝不注入任何输入。

use std::ffi::c_void;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{within, Ctx};
use crate::ffi::{TestWindow, Wnd};
use crate::ui_thread::UiCallError;

/// 观察 tap 有界闸门上限：超时自动放行并置超时标志（焦点阶段专用）。
#[cfg(windows)]
const GATE_TIMEOUT: Duration = Duration::from_secs(5);

/// 一次性有界闸门（第 3 轮）：布防后仅第一条 NewWindowAppeared 被截住——
/// tap 先转发事件给夹具再阻塞观察线程，生产工作线程收不到该事件即不会
/// 写窗；放行或超时后自动解除。默认未布防时 tap 完全不阻塞。
#[cfg(windows)]
pub(crate) struct FocusGate {
    state: Mutex<FocusGateState>,
    released: Condvar,
}

#[cfg(windows)]
#[derive(Clone, Copy, Default)]
struct FocusGateState {
    armed: bool,
    intercepted: bool,
    timed_out: bool,
    released: bool,
}

#[cfg(windows)]
impl FocusGate {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(FocusGateState::default()),
            released: Condvar::new(),
        }
    }

    pub(crate) fn arm(&self) {
        let mut state = self.state.lock().expect("闸门锁中毒");
        *state = FocusGateState {
            armed: true,
            ..FocusGateState::default()
        };
    }

    /// 有界等待“已截住”标记（转发与标记间的竞态窗口收敛于此）。
    pub(crate) fn wait_intercepted(&self, timeout: Duration) -> bool {
        let mut state = self.state.lock().expect("闸门锁中毒");
        let deadline = std::time::Instant::now() + timeout;
        while !state.intercepted {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (guard, _) = self
                .released
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
        }
        true
    }

    pub(crate) fn timed_out(&self) -> bool {
        self.state.lock().expect("闸门锁中毒").timed_out
    }

    pub(crate) fn release(&self) {
        let mut state = self.state.lock().expect("闸门锁中毒");
        state.released = true;
        self.released.notify_all();
    }

    /// tap 侧截住逻辑：仅布防后的第一条新窗事件有界等待放行。
    pub(super) fn intercept_once(&self) {
        let mut state = self.state.lock().expect("闸门锁中毒");
        if !state.armed || state.intercepted {
            return;
        }
        state.armed = false;
        state.intercepted = true;
        self.released.notify_all();
        let deadline = std::time::Instant::now() + GATE_TIMEOUT;
        while !state.released {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                state.timed_out = true;
                break;
            }
            let (guard, result) = self
                .released
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
            if result.timed_out() && !state.released {
                state.timed_out = true;
                break;
            }
        }
    }
}

/// 一次前台/焦点采样（通道错误与空句柄严格分开，绝不互吞）。
struct FgSample {
    fg: Result<Wnd, UiCallError>,
    focus: Result<Wnd, UiCallError>,
}

fn sample_fg() -> FgSample {
    FgSample {
        fg: crate::ffi::foreground_window(),
        focus: crate::ffi::focus_window(),
    }
}

/// 通道采样结果的脱敏码（成功只记 `ok`，失败记通道类别码）。
fn readback_code<T>(result: &Result<T, UiCallError>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    }
}

/// 焦点回读有界上限：每次真实回读（GetForegroundWindow/GetFocus），不以睡眠代替。
const FOCUS_READBACK_TIMEOUT: Duration = Duration::from_secs(1);
/// 回读重试间隔（毫秒级短歇，仅控制重试频率）。
const FOCUS_READBACK_INTERVAL: Duration = Duration::from_millis(10);

#[repr(C)]
#[derive(Default)]
struct LastInputInfo {
    cb_size: u32,
    dw_time: u32,
}

#[link(name = "user32")]
extern "system" {
    fn GetWindowThreadProcessId(hwnd: *mut c_void, process_id: *mut u32) -> u32;
    fn GetLastInputInfo(info: *mut LastInputInfo) -> i32;
}

/// 只读归属核验（进程比对本进程、线程号仅内部比较）：返回（自有进程，线程号）。
/// 查询失败返回 (false, None)，线程号绝不外泄到输出。
fn owner_info(hwnd: Wnd) -> (bool, Option<u32>) {
    if hwnd.is_null() {
        return (false, None);
    }
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd.0, std::ptr::from_mut(&mut pid)) };
    if tid == 0 || pid == 0 {
        (false, None)
    } else {
        (pid == std::process::id(), Some(tid))
    }
}

/// 前台窗脱敏归属分类：对照窗优先，其次本进程其他窗、外部、空或通道错误。
fn classify_fg_owner(
    fg: &Result<Wnd, UiCallError>,
    active: &TestWindow,
    win: &TestWindow,
) -> &'static str {
    let Ok(handle) = fg else {
        return "ui_channel_error";
    };
    if handle.is_null() {
        return "null";
    }
    if handle.same(&active.handle()) {
        return "active";
    }
    if handle.same(&win.handle()) {
        return "win";
    }
    let (self_owned, tid) = owner_info(*handle);
    match (self_owned, tid) {
        (_, None) => "unknown",
        (true, Some(_)) => "self_other",
        (false, Some(_)) => "external",
    }
}

/// 只读采样系统最后输入时间戳（失败为 `None`，调用方显式标「未知」）。
fn last_input_tick() -> Option<u32> {
    let mut info = LastInputInfo {
        cb_size: u32::try_from(std::mem::size_of::<LastInputInfo>()).unwrap_or(0),
        dw_time: 0,
    };
    if unsafe { GetLastInputInfo(std::ptr::from_mut(&mut info)) } != 0 {
        Some(info.dw_time)
    } else {
        None
    }
}

/// 两次输入时间戳的变化三态（任一缺失显式标「未知」）。
fn tick_changed(before: Option<u32>, after: Option<u32>) -> &'static str {
    match (before, after) {
        (Some(a), Some(b)) if a != b => "true",
        (Some(_), Some(_)) => "false",
        _ => "未知",
    }
}

/// 把前台与键盘焦点切到对照窗并有界回读确认；失败返回脱敏诊断文本（可含末次错误值）。
fn confirm_active_focus(active: &TestWindow, win: &TestWindow) -> Result<(), String> {
    let outcome = match crate::ffi::try_activate(active.handle()) {
        Ok(outcome) => outcome,
        Err(error) => return Err(error.code().to_owned()),
    };
    let set_fg_ok = outcome.set_foreground_ok;
    let zero_detail = format!(
        "set_foreground_returned_zero set_fg_win32_err={} refusal_cause=未知",
        outcome.set_foreground_last_error
    );
    let deadline = Instant::now() + FOCUS_READBACK_TIMEOUT;
    loop {
        let fg_result = crate::ffi::foreground_window();
        let focus_result = crate::ffi::focus_window();
        let (fg, focus) = match (fg_result, focus_result) {
            (Ok(fg), Ok(focus)) => (fg, focus),
            (fg_result, focus_result) => {
                return Err(format!(
                    "readback_ui_channel_error fg={} focus={}",
                    readback_code(&fg_result),
                    readback_code(&focus_result)
                ));
            }
        };
        let fg_on_active = fg.same(&active.handle()) && !fg.same(&win.handle());
        let focus_on_active = focus.same(&active.handle()) && !focus.same(&win.handle());
        if fg_on_active && focus_on_active {
            return if set_fg_ok {
                Ok(())
            } else {
                Err(zero_detail.clone())
            };
        }
        if Instant::now() >= deadline {
            return Err(if !set_fg_ok {
                zero_detail
            } else if fg.is_null() {
                "readback_fg_null".to_owned()
            } else if focus.is_null() {
                "readback_focus_null".to_owned()
            } else if !fg.same(&active.handle()) {
                "fg_not_active".to_owned()
            } else {
                "focus_not_active".to_owned()
            });
        }
        std::thread::sleep(FOCUS_READBACK_INTERVAL);
    }
}

/// 前台/焦点不被适配夺走（第 3 轮）：先建目标并以观察闸门截住其事件，
/// 把前台与焦点切到对照窗并回读确认后才放行真实适配，写后复核全套证据。
/// 焦点阶段建置产物（闸门截住与回读确认的中间证据，供判定 helper 复核）。
struct FocusSetup {
    active: TestWindow,
    win: TestWindow,
    info: super::WindowInfo,
    log_mark: u64,
    intercepted: bool,
    activate_fail: Option<String>,
    gate_held_ms: u64,
    tick_t0: Option<u32>,
    tick_t1: Option<u32>,
    edges_before: (i32, i32, i32, i32),
}

fn setup_focus(ctx: &mut Ctx) -> FocusSetup {
    let active = crate::ffi::TestWindow::create_button(900, 120, 220, 80);
    let button_info = ctx.wait_new_window("活跃靶窗出现");
    let _ = ctx.wait_outcome(button_info.serial, Duration::from_secs(10), "活跃靶窗判定");
    // 布防一次性闸门后建目标窗：夹具拿到事件时生产侧尚未收到该事件。
    let log_mark = ctx.log_mark();
    ctx.gate.arm();
    let win = TestWindow::create_target(300, 200, 520, 360);
    let gate_started = Instant::now();
    let edges_before = win.edges();
    let info = ctx.wait_new_window("焦点对照新窗");
    let intercepted = ctx.gate.wait_intercepted(Duration::from_secs(1));
    let tick_t0 = last_input_tick();
    let activate_fail: Option<String> = if !intercepted {
        Some("gate_not_intercepted".to_owned())
    } else {
        confirm_active_focus(&active, &win).err()
    };
    let tick_t1 = last_input_tick();
    // 确认通过与否都放行闸门；截住时长不计入 <100ms 统计（uncounted 等待）。
    ctx.gate.release();
    let gate_held_ms = u64::try_from(gate_started.elapsed().as_millis()).unwrap_or(u64::MAX);
    println!(
        "focus gate intercepted={intercepted} timed_out={} activate_fail={activate_fail:?} gate_held_ms={gate_held_ms} (gate-held time excluded from <100ms stats)",
        ctx.gate.timed_out()
    );
    FocusSetup {
        active,
        win,
        info,
        log_mark,
        intercepted,
        activate_fail,
        gate_held_ms,
        tick_t0,
        tick_t1,
        edges_before,
    }
}

fn check_focus_result(
    ctx: &mut Ctx,
    setup: &FocusSetup,
    outcome: &adaptive_wm::runtime::auto_fit::AutoFitAuditRecord,
    tick_t2: Option<u32>,
) {
    let active = &setup.active;
    let win = &setup.win;
    let info = &setup.info;
    let activate_fail = &setup.activate_fail;
    let intercepted = setup.intercepted;
    let gate_held_ms = setup.gate_held_ms;
    let log_mark = setup.log_mark;
    let tick_t0 = setup.tick_t0;
    let tick_t1 = setup.tick_t1;
    let edges_before = setup.edges_before;
    let timed_out = ctx.gate.timed_out();
    let target = ctx.good_target.expect("良好目标几何");
    let s2 = sample_fg();
    let fg_ok = matches!(&s2.fg, Ok(w) if w.same(&active.handle()) && !w.same(&win.handle()));
    let focus_ok = matches!(&s2.focus, Ok(w) if w.same(&active.handle()) && !w.same(&win.handle()));
    let geom_ok = within(ctx.visible(&info.identity), target);
    let edges_changed = win.edges() != edges_before;
    let (active_self_owned, active_tid) = owner_info(active.handle());
    let (win_self_owned, win_tid) = owner_info(win.handle());
    let active_distinct_win = !active.handle().same(&win.handle());
    let same_ui_thread = matches!((active_tid, win_tid), (Some(a), Some(b)) if a == b);
    let fg_owner = classify_fg_owner(&s2.fg, active, win);
    let probe_reason = ctx.probe_reason(log_mark, info.serial, &outcome.reason_code);
    let discover_signals = crate::diag::format_signals(&info.signals);
    let tick_in_activate = tick_changed(tick_t0, tick_t1);
    let tick_after_release = tick_changed(tick_t1, tick_t2);
    let all_ok = activate_fail.is_none()
        && !timed_out
        && outcome.adapted
        && outcome.changed
        && outcome.reason_code == "succeeded"
        && geom_ok
        && edges_changed
        && fg_ok
        && focus_ok;
    ctx.check(
        "focus_kept",
        all_ok,
        &format!(
            "round=focus_kept serial={} probe_reason={probe_reason} discover_signals={discover_signals} \
             active_self_owned={active_self_owned} win_self_owned={win_self_owned} \
             active_distinct_win={active_distinct_win} same_ui_thread={same_ui_thread} fg_owner={fg_owner} \
             fg_readback={} focus_readback={} input_tick_changed_in_activate={tick_in_activate} \
             input_tick_changed_after_release={tick_after_release} gate_held_ms={gate_held_ms} \
             gate_intercepted={intercepted} gate_timed_out={timed_out} activate_fail={activate_fail:?} \
             adapted={} changed={} reason={} geom_ok={geom_ok} edges_changed={edges_changed} \
             fg_active={fg_ok} focus_active={focus_ok}",
            info.serial,
            readback_code(&s2.fg),
            readback_code(&s2.focus),
            outcome.adapted,
            outcome.changed,
            outcome.reason_code
        ),
    );
}

pub(super) fn phase_focus(ctx: &mut Ctx) {
    let mut setup = setup_focus(ctx);
    let outcome =
        ctx.wait_outcome_uncounted(setup.info.serial, Duration::from_secs(10), "焦点对照判定");
    let tick_t2 = last_input_tick();
    check_focus_result(ctx, &setup, &outcome, tick_t2);
    let _ = ctx.rt().execute_auto_fit_undo_last();
    setup.win.destroy();
    setup.active.destroy();
    ctx.drain_events_quiet(Duration::from_millis(400));
}
