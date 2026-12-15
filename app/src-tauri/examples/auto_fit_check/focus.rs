//! 焦点人工验收第 4 步（#168 L2，仅 --manual-drag）：用户亲手点击
//! 本进程独立线程上的自建对照窗后保持真实静默，随后创建目标新窗，
//! 观察生产适配是否夺走前台或对照窗线程焦点。程序绝不主动抢焦点、
//! 绝不注入输入，对照窗归属只读核验，绝不输出裸句柄或编号。

use std::ffi::c_void;
use std::time::{Duration, Instant};

use adaptive_wm::runtime::auto_fit::AutoFitAuditRecord;
use wm_core::frame_geometry::Rect;

use super::{within, Ctx, WindowInfo};
use crate::ffi::{TestWindow, Wnd};
use crate::ui_thread::UiCallError;

/// 用户点击等待上限：人工配合模式下由用户亲手完成（另一实例语义保持一致）。
const CLICK_WAIT_TIMEOUT: Duration = Duration::from_secs(120);
/// 点击/静默轮询间隔（真实回读频率，不以睡眠冒充证据）。
const FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// 空闲等待上限：点击后等真实静默达标的硬上限，超时判失败。
const IDLE_FOCUS_TIMEOUT: Duration = Duration::from_secs(30);

#[link(name = "user32")]
extern "system" {
    fn GetWindowThreadProcessId(hwnd: *mut c_void, process_id: *mut u32) -> u32;
}

/// 通道采样结果的脱敏码（成功只记 `ok`，失败记通道类别码）。
fn readback_code<T>(result: &Result<T, UiCallError>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    }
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

struct ClickWait {
    ok: bool,
    detail: String,
}

/// 有界等待用户亲手点击激活对照窗：前台与对照线程焦点同为对照窗才算确认；
/// 通道故障立即失败，超时如实失败（绝不由程序代点）。
fn wait_clicked(active: &TestWindow) -> ClickWait {
    let deadline = Instant::now() + CLICK_WAIT_TIMEOUT;
    loop {
        match (active.foreground_hwnd(), active.focus_hwnd()) {
            (Ok(fg), Ok(focus)) if fg.same(&active.handle()) && focus.same(&active.handle()) => {
                return ClickWait {
                    ok: true,
                    detail: "clicked".to_owned(),
                };
            }
            (Err(error), _) => {
                return ClickWait {
                    ok: false,
                    detail: format!("fg_readback={}", error.code()),
                };
            }
            (_, Err(error)) => {
                return ClickWait {
                    ok: false,
                    detail: format!("focus_readback={}", error.code()),
                };
            }
            _ => {}
        }
        if Instant::now() >= deadline {
            return ClickWait {
                ok: false,
                detail: "await_click_timeout".to_owned(),
            };
        }
        std::thread::sleep(FOCUS_POLL_INTERVAL);
    }
}

struct IdleFocus {
    ok: bool,
    waited_ms: u64,
    age_ms: Option<u32>,
    detail: String,
}

/// 点击后有界等待真实静默达标且焦点不离对照窗：每次轮询同时复核前台与
/// 对照线程焦点（用户点离即继续等待直至重新回焦且静默，或超时失败）。
fn wait_idle_focused(active: &TestWindow) -> IdleFocus {
    let started = Instant::now();
    let mut last_age: Option<u32> = None;
    loop {
        match (active.foreground_hwnd(), active.focus_hwnd()) {
            (Err(error), _) => {
                return IdleFocus {
                    ok: false,
                    waited_ms: elapsed_ms(started),
                    age_ms: last_age,
                    detail: format!("fg_readback={}", error.code()),
                };
            }
            (_, Err(error)) => {
                return IdleFocus {
                    ok: false,
                    waited_ms: elapsed_ms(started),
                    age_ms: last_age,
                    detail: format!("focus_readback={}", error.code()),
                };
            }
            (Ok(fg), Ok(focus)) => {
                let focused = fg.same(&active.handle()) && focus.same(&active.handle());
                let age = crate::idle::last_input_age_ms();
                last_age = age;
                if focused && age.is_some_and(|value| value >= crate::idle::REQUIRED_IDLE_MS) {
                    return IdleFocus {
                        ok: true,
                        waited_ms: elapsed_ms(started),
                        age_ms: age,
                        detail: "idle_and_focused".to_owned(),
                    };
                }
            }
        }
        if started.elapsed() >= IDLE_FOCUS_TIMEOUT {
            return IdleFocus {
                ok: false,
                waited_ms: elapsed_ms(started),
                age_ms: last_age,
                detail: "idle_focus_timeout".to_owned(),
            };
        }
        std::thread::sleep(FOCUS_POLL_INTERVAL);
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// 早期失败收尾：判失败后销毁对照窗（独立线程随之关停）并排空事件。
fn fail_early(ctx: &mut Ctx, active: &mut TestWindow, detail: &str) {
    ctx.check("focus_kept", false, &format!("round=focus_kept {detail}"));
    active.destroy();
    ctx.drain_events_quiet(Duration::from_millis(400));
}

/// 焦点人工验收（第 4 步）：用户点击严格早于目标窗创建与生产等待基线，
/// 静默达标后才建目标窗直接等真实适配，写后复核全套证据。
pub(super) fn step_focus_kept(ctx: &mut Ctx, expected: Rect) {
    ctx.rt().set_auto_fit_prewrite_delay_ms(0);
    ctx.disable_dev();
    let mut active = TestWindow::create_focus_control(860, 120, 480, 180);
    assert!(ctx.enable_dev(), "对照窗应登记为已有窗后重启观察");
    println!("第 4 步：请点击标题为 STEP 4 的对照窗一次，然后双手离开键鼠保持静止；程序不会替您激活任何窗口。");
    if let Err(summary) = active.verify_clickable_hit_test() {
        fail_early(
            ctx,
            &mut active,
            &format!("stage=hit_test hit_test_failed={summary}"),
        );
        return;
    }
    let clicked = wait_clicked(&active);
    if !clicked.ok {
        fail_early(
            ctx,
            &mut active,
            &format!("stage=await_click {}", clicked.detail),
        );
        return;
    }
    let idle = wait_idle_focused(&active);
    if !idle.ok {
        fail_early(
            ctx,
            &mut active,
            &format!(
                "stage=await_idle idle_waited_ms={} idle_age_ms={} {}",
                idle.waited_ms,
                crate::idle::format_age_ms(idle.age_ms),
                idle.detail
            ),
        );
        return;
    }
    run_focus_adapt(ctx, &mut active, expected, &idle);
}

/// 等待焦点目标新窗：Skipped 只收集脱敏原因，超时常规判失败并双窗收尾。
fn wait_focus_window(
    ctx: &mut Ctx,
    win: &mut TestWindow,
    active: &mut TestWindow,
) -> Option<(WindowInfo, Vec<&'static str>)> {
    match ctx.try_wait_new_window(Duration::from_secs(10), "焦点人工验收新窗出现") {
        Ok(found) => Some(found),
        Err(skipped) => {
            ctx.check(
                "focus_kept",
                false,
                &format!(
                    "round=focus_kept stage=await_new_window observed_skipped={skipped:?} 等待新窗超时或通道关闭"
                ),
            );
            win.destroy();
            active.destroy();
            ctx.drain_events_quiet(Duration::from_millis(400));
            None
        }
    }
}

/// 写后复核视图：四次前台/焦点读回与判定上下文的只读引用（helper 内复核）。
struct FocusOutcomeView<'a> {
    info: &'a WindowInfo,
    outcome: &'a AutoFitAuditRecord,
    idle: &'a IdleFocus,
    skipped: &'a [&'static str],
    log_mark: u64,
    fg_before: &'a Result<Wnd, UiCallError>,
    focus_before: &'a Result<Wnd, UiCallError>,
    fg_after: &'a Result<Wnd, UiCallError>,
    focus_after: &'a Result<Wnd, UiCallError>,
}

/// 静默且焦点已确认后建目标窗：不设延迟、不设闸门、不注入输入，
/// 直接等生产适配并在写后回读复核（断言与原自动阶段一致不放宽）。
fn run_focus_adapt(ctx: &mut Ctx, active: &mut TestWindow, expected: Rect, idle: &IdleFocus) {
    let fg_before = active.foreground_hwnd();
    let focus_before = active.focus_hwnd();
    let log_mark = ctx.log_mark();
    let mut win = TestWindow::create_target(300, 200, 520, 360);
    let edges_before = win.edges();
    let (info, skipped) = match wait_focus_window(ctx, &mut win, active) {
        Some(found) => found,
        None => return,
    };
    let outcome = ctx.wait_outcome(info.serial, Duration::from_secs(10), "焦点适配判定");
    let fg_after = active.foreground_hwnd();
    let focus_after = active.focus_hwnd();
    let view = FocusOutcomeView {
        info: &info,
        outcome: &outcome,
        idle,
        skipped: &skipped,
        log_mark,
        fg_before: &fg_before,
        focus_before: &focus_before,
        fg_after: &fg_after,
        focus_after: &focus_after,
    };
    check_focus_result(ctx, active, &win, expected, edges_before, view);
    let _ = ctx.rt().execute_auto_fit_undo_last();
    win.destroy();
    active.destroy();
    ctx.drain_events_quiet(Duration::from_millis(400));
}

/// 写后复核与断言输出：全部条件与原适配阶段一致，绝不放宽。
fn check_focus_result(
    ctx: &mut Ctx,
    active: &TestWindow,
    win: &TestWindow,
    expected: Rect,
    edges_before: (i32, i32, i32, i32),
    view: FocusOutcomeView<'_>,
) {
    let info = view.info;
    let outcome = view.outcome;
    let idle = view.idle;
    let skipped = view.skipped;
    let fg_before_ok = matches!(view.fg_before, Ok(w) if w.same(&active.handle()));
    let focus_before_ok = matches!(view.focus_before, Ok(w) if w.same(&active.handle()));
    let fg_ok =
        matches!(view.fg_after, Ok(w) if w.same(&active.handle()) && !w.same(&win.handle()));
    let focus_ok =
        matches!(view.focus_after, Ok(w) if w.same(&active.handle()) && !w.same(&win.handle()));
    let geom_ok = within(ctx.visible(&info.identity), expected);
    let edges_changed = win.edges() != edges_before;
    let (active_self_owned, active_tid) = owner_info(active.handle());
    let (win_self_owned, win_tid) = owner_info(win.handle());
    let active_distinct_win = !active.handle().same(&win.handle());
    let same_ui_thread = matches!((active_tid, win_tid), (Some(a), Some(b)) if a == b);
    let fg_owner_before = classify_fg_owner(view.fg_before, active, win);
    let fg_owner_after = classify_fg_owner(view.fg_after, active, win);
    let probe_reason = ctx.probe_reason(view.log_mark, info.serial, &outcome.reason_code);
    let probe_interaction = ctx.probe_interaction(view.log_mark, info.serial);
    let discover_signals = crate::diag::format_signals(&info.signals);
    let all_ok = active_self_owned
        && win_self_owned
        && active_distinct_win
        && fg_before_ok
        && focus_before_ok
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
            "round=focus_kept serial={} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} observed_skipped={skipped:?} idle_waited_ms={} idle_age_ms={} fg_owner_before={fg_owner_before} fg_owner_after={fg_owner_after} fg_readback={} focus_readback={} active_self_owned={active_self_owned} win_self_owned={win_self_owned} active_distinct_win={active_distinct_win} same_ui_thread={same_ui_thread} fg_before_active={fg_before_ok} focus_before_active={focus_before_ok} adapted={} changed={} reason={} geom_ok={geom_ok} edges_changed={edges_changed} fg_active={fg_ok} focus_active={focus_ok}",
            info.serial,
            idle.waited_ms,
            crate::idle::format_age_ms(idle.age_ms),
            readback_code(view.fg_after),
            readback_code(view.focus_after),
            outcome.adapted,
            outcome.changed,
            outcome.reason_code
        ),
    );
}
