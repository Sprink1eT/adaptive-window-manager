//! 「输入后立即建窗」诊断用例（#168 L2 增量，仅 --manual-drag 末尾）：
//! 用户点击自建触发窗后零等待立即新建目标窗，采样同口径脱敏交互信号并
//! 收集发现期跳过或适配审计。绝不计入 PASS/FAIL、绝不写 failures、
//! 绝不主动激活或注入输入，绝不输出裸句柄/编号/标题/路径/按键内容。

use std::ffi::c_void;
use std::time::{Duration, Instant};

use adaptive_wm::runtime::auto_fit::AutoFitAuditRecord;
use wm_win::window_actions::{snapshot_for_identity, snapshot_monitor_info};
use wm_win::window_observation::ObservationEvent;

use super::{Ctx, WindowInfo};
use crate::ffi::{TestWindow, Wnd};
use crate::ui_thread::UiCallError;

/// 触发窗点击等待上限（人工配合，诊断专用不计失败）。
const CLICK_OPEN_WAIT_TIMEOUT: Duration = Duration::from_secs(60);
/// 点击/轮询间隔（真实回读频率）。
const CLICK_OPEN_POLL: Duration = Duration::from_millis(50);
/// 目标窗发现与审计收集的短有界窗口。
const CLICK_OPEN_COLLECT_WINDOW: Duration = Duration::from_secs(3);
const GA_ROOT: u32 = 2;
const GUI_INMOVESIZE: u32 = 0x0002;

#[repr(C)]
#[derive(Default)]
struct DiagRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct DiagGuiThreadInfo {
    cb_size: u32,
    flags: u32,
    active: *mut c_void,
    focus: *mut c_void,
    capture: *mut c_void,
    menu_owner: *mut c_void,
    move_size: *mut c_void,
    caret: *mut c_void,
    caret_rect: DiagRect,
}

#[repr(C)]
#[derive(Default)]
struct DiagLastInputInfo {
    cb_size: u32,
    dw_time: u32,
}

#[link(name = "user32")]
extern "system" {
    fn GetWindowThreadProcessId(hwnd: *mut c_void, process_id: *mut u32) -> u32;
    fn GetGUIThreadInfo(thread_id: u32, info: *mut DiagGuiThreadInfo) -> i32;
    fn GetAncestor(hwnd: *mut c_void, kind: u32) -> *mut c_void;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetLastInputInfo(info: *mut DiagLastInputInfo) -> i32;
}

/// 托管许可口径严格要求同一自有顶层窗同时占前台和键盘焦点。
pub(super) fn focused_foreground_control(hwnd: *mut c_void) -> bool {
    let mut info = DiagGuiThreadInfo {
        cb_size: u32::try_from(std::mem::size_of::<DiagGuiThreadInfo>()).unwrap_or(0),
        ..DiagGuiThreadInfo::default()
    };
    unsafe {
        GetForegroundWindow() == hwnd
            && GetGUIThreadInfo(0, std::ptr::from_mut(&mut info)) != 0
            && info.active == hwnd
            && info.focus == hwnd
    }
}

struct DiagClick {
    waited_ms: u64,
    age_ms: Option<u32>,
}

struct DiagSnapshot {
    age_ms: Option<u32>,
    fg_owner: &'static str,
    focused: Option<bool>,
    caret_visible: Option<bool>,
    in_move_size: Option<bool>,
}

#[derive(Default)]
struct DiagCollected {
    appeared: bool,
    skipped: Vec<&'static str>,
    outcome_kind: String,
    reason: String,
    adapted: bool,
    probe_reason: String,
    probe_interaction: String,
    discover_signals: String,
}

fn opt_bool_text(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "true",
        Some(false) => "false",
        None => "none",
    }
}

fn is_self_owned(hwnd: Wnd) -> Option<bool> {
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd.0, std::ptr::from_mut(&mut pid)) };
    if tid == 0 || pid == 0 {
        None
    } else {
        Some(pid == std::process::id())
    }
}

/// 前台归属分类（触发窗/目标窗优先，其余按自有进程只读归类）。
fn classify_diag_fg(
    fg: &Result<Wnd, UiCallError>,
    trigger: &TestWindow,
    spawned: &TestWindow,
) -> &'static str {
    let Ok(handle) = fg else {
        return "ui_channel_error";
    };
    if handle.is_null() {
        return "null";
    }
    if handle.same(&trigger.handle()) {
        return "trigger";
    }
    if handle.same(&spawned.handle()) {
        return "spawned";
    }
    match is_self_owned(*handle) {
        Some(true) => "self_other",
        Some(false) => "external",
        None => "unknown",
    }
}

/// 只读 GUI 线程信号：经目标窗所属线程的 GetGUIThreadInfo 快照判定，
/// 与生产 focused 口径一致（焦点窗或其顶层祖先即目标，或目标在前台）。
fn gui_signals_of(hwnd: Wnd) -> (Option<bool>, Option<bool>, Option<bool>) {
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd.0, std::ptr::from_mut(&mut pid)) };
    if tid == 0 {
        return (None, None, None);
    }
    let mut info = DiagGuiThreadInfo {
        cb_size: u32::try_from(std::mem::size_of::<DiagGuiThreadInfo>()).unwrap_or(0),
        ..DiagGuiThreadInfo::default()
    };
    if unsafe { GetGUIThreadInfo(tid, std::ptr::from_mut(&mut info)) } == 0 {
        return (None, None, None);
    }
    let focused = (!info.focus.is_null()
        && (info.focus == hwnd.0 || unsafe { GetAncestor(info.focus, GA_ROOT) } == hwnd.0))
        || unsafe { GetForegroundWindow() } == hwnd.0;
    let caret_visible = !info.caret.is_null();
    let in_move_size = info.flags & GUI_INMOVESIZE != 0 || info.move_size == hwnd.0;
    (Some(focused), Some(caret_visible), Some(in_move_size))
}

fn sample_snapshot(trigger: &TestWindow, spawned: &TestWindow) -> DiagSnapshot {
    let (focused, caret_visible, in_move_size) = gui_signals_of(spawned.handle());
    DiagSnapshot {
        age_ms: crate::idle::last_input_age_ms(),
        fg_owner: classify_diag_fg(&trigger.foreground_hwnd(), trigger, spawned),
        focused,
        caret_visible,
        in_move_size,
    }
}

/// 只读采样系统最后输入 tick（`dwTime` 本身，失败为 `None`）。
fn last_input_tick_raw() -> Option<u32> {
    let mut info = DiagLastInputInfo {
        cb_size: u32::try_from(std::mem::size_of::<DiagLastInputInfo>()).unwrap_or(0),
        dw_time: 0,
    };
    if unsafe { GetLastInputInfo(std::ptr::from_mut(&mut info)) } == 0 {
        return None;
    }
    Some(info.dw_time)
}

/// 有界等待用户真实点击/按键：直接比对 `dwTime` 基线，焦点在触发窗且
/// tick 推进即判定（不依赖毫秒龄差，短促点击不漏）；通道错误续等至超时。
fn wait_input(trigger: &TestWindow) -> Option<DiagClick> {
    let started = Instant::now();
    let deadline = started + CLICK_OPEN_WAIT_TIMEOUT;
    let mut baseline_tick = last_input_tick_raw();
    loop {
        let focused = matches!(
            (trigger.foreground_hwnd(), trigger.focus_hwnd()),
            (Ok(fg), Ok(focus))
                if fg.same(&trigger.handle()) && focus.same(&trigger.handle())
        );
        let tick = last_input_tick_raw();
        if baseline_tick.is_none() {
            baseline_tick = tick;
        }
        if focused && tick.is_some() && tick != baseline_tick {
            return Some(DiagClick {
                waited_ms: elapsed_ms(started),
                age_ms: crate::idle::last_input_age_ms(),
            });
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(CLICK_OPEN_POLL);
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// 短窗口内等审计：只读 outcomes 通道按序号过滤，超时返回 None（绝不 panic）。
fn wait_outcome_diag(ctx: &mut Ctx, serial: u64, timeout: Duration) -> Option<AutoFitAuditRecord> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match ctx.outcomes.recv_timeout(remaining) {
            Ok(record) if record.serial == serial => return Some(record),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

fn collect_outcome(ctx: &mut Ctx, log_mark: u64) -> DiagCollected {
    match ctx.try_wait_new_window(CLICK_OPEN_COLLECT_WINDOW, "DIAG 目标窗") {
        Err(skipped) => DiagCollected {
            skipped,
            outcome_kind: "none".to_owned(),
            reason: "skipped_or_timeout".to_owned(),
            probe_reason: "未知(无匹配)".to_owned(),
            probe_interaction: "未知(无匹配)".to_owned(),
            discover_signals: "未知".to_owned(),
            ..DiagCollected::default()
        },
        Ok((info, skipped)) => {
            let outcome = wait_outcome_diag(ctx, info.serial, CLICK_OPEN_COLLECT_WINDOW);
            let (kind, reason, adapted) = match &outcome {
                Some(record) => (
                    record.outcome_kind.clone(),
                    record.reason_code.clone(),
                    record.adapted,
                ),
                None => ("timeout".to_owned(), "none".to_owned(), false),
            };
            let probe_reason = ctx.probe_reason(log_mark, info.serial, &reason);
            DiagCollected {
                appeared: true,
                skipped,
                outcome_kind: kind,
                reason,
                adapted,
                probe_reason,
                probe_interaction: ctx.probe_interaction(log_mark, info.serial),
                discover_signals: crate::diag::format_signals(&info.signals),
            }
        }
    }
}

/// 诊断主流程：触发窗点击后立即建目标窗采样收集（不计入 PASS/FAIL）。
pub(super) fn run(ctx: &mut Ctx) {
    ctx.rt().set_auto_fit_prewrite_delay_ms(0);
    ctx.disable_dev();
    let mut trigger = TestWindow::create_prompt_independent(
        "DIAG (不计入PASS/FAIL): Click THIS window once to immediately spawn a new test window.",
        860,
        120,
        480,
        180,
    );
    assert!(ctx.enable_dev(), "触发窗应登记为已有窗后重启观察");
    if let Err(summary) = trigger.verify_clickable_hit_test() {
        println!("DIAG click_open_immediate（不计入 PASS/FAIL）：hit_test_failed={summary}");
        trigger.destroy();
        ctx.drain_events_quiet(Duration::from_millis(400));
        return;
    }
    println!("DIAG click_open_immediate（不计入 PASS/FAIL）：请点击刚出现的 DIAG 触发窗一次，点击后将立即新建目标窗并采样交互信号；程序不会主动激活。");
    let Some(click) = wait_input(&trigger) else {
        println!("DIAG click_open_immediate（不计入 PASS/FAIL）：await_input_timeout");
        trigger.destroy();
        ctx.drain_events_quiet(Duration::from_millis(400));
        return;
    };
    let log_mark = ctx.log_mark();
    let mut spawned =
        TestWindow::create_prompt("DIAG target window (auto-closes)", 320, 220, 520, 360);
    let snap = sample_snapshot(&trigger, &spawned);
    let found = collect_outcome(ctx, log_mark);
    if found.adapted {
        let _ = ctx.rt().execute_auto_fit_undo_last();
    }
    spawned.destroy();
    trigger.destroy();
    ctx.drain_events_quiet(Duration::from_millis(400));
    ctx.drain_outcomes_quiet(Duration::from_millis(150));
    println!(
        "DIAG click_open_immediate（不计入 PASS/FAIL）：waited_ms={} click_age_ms={} snapshot_age_ms={} fg_owner={} gui_focused={} gui_caret_visible={} gui_in_move_size={} appeared={} skipped={:?} outcome_kind={} reason={} adapted={} probe_reason={} probe_interaction={} discover_signals={}",
        click.waited_ms,
        crate::idle::format_age_ms(click.age_ms),
        crate::idle::format_age_ms(snap.age_ms),
        snap.fg_owner,
        opt_bool_text(snap.focused),
        opt_bool_text(snap.caret_visible),
        opt_bool_text(snap.in_move_size),
        found.appeared,
        found.skipped,
        found.outcome_kind,
        found.reason,
        found.adapted,
        found.probe_reason,
        found.probe_interaction,
        found.discover_signals
    );
}

/// 人工模式专用等待新窗（实现置于本模块以控制主文件行数，不替代
/// --auto 的 `wait_new_window`）：期间收到的 Skipped 事件只打印脱敏行
/// 并收集原因码，超时或通道关闭常规返回已收集原因（绝不 panic）。
impl Ctx {
    pub(crate) fn try_wait_new_window(
        &mut self,
        timeout: Duration,
        _what: &str,
    ) -> Result<(WindowInfo, Vec<&'static str>), Vec<&'static str>> {
        let deadline = Instant::now() + timeout;
        let mut skipped: Vec<&'static str> = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(skipped);
            }
            let Ok(event) = self.events.recv_timeout(remaining) else {
                return Err(skipped);
            };
            match event {
                ObservationEvent::NewWindowAppeared {
                    window,
                    identity,
                    app_key,
                    rect,
                    signals,
                    ..
                } => {
                    if let Ok(snapshot) = snapshot_for_identity(&identity) {
                        if let Ok(info) = snapshot_monitor_info(&snapshot) {
                            self.monitor = Some(info);
                        }
                    }
                    if let Some(key) = app_key.as_ref().map(|k| k.as_str().to_owned()) {
                        self.app_key = Some(key);
                    }
                    let info = WindowInfo {
                        serial: window.window_id.raw(),
                        identity,
                        signals,
                        rect,
                    };
                    return Ok((info, skipped));
                }
                ObservationEvent::Skipped { window, reason } => {
                    let serial = window.map_or(0, |found| found.window_id.raw());
                    println!(
                        "manual observed_skipped serial={serial} reason={}",
                        reason.reason_code()
                    );
                    skipped.push(reason.reason_code());
                }
                _ => {}
            }
        }
    }
}
