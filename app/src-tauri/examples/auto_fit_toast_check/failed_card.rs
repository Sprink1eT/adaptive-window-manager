//! 仅自建靶窗的撤销失败场景。卡内动作由用户执行，夹具只读回结果。
use std::time::{Duration, Instant};

use adaptive_wm::ipc::auto_fit::{
    AutoFitToastPhase, AutoFitToastSnapshot, AUTO_FIT_TOAST_LABEL, MAIN_WINDOW_LABEL,
};
use adaptive_wm::ipc::types::UndoPhase;
use adaptive_wm::runtime::logging::now_ms;
use tauri::Manager;
use wm_core::frame_geometry::Rect;
use wm_win::window_snapshot::{WindowFrame, WindowIdentity};

use super::failed_rules::{
    action_boundary, beyond_original_expiry, failed_hit_probe, failed_round, failed_surface_ready,
    same_round,
};
use super::receipt::{wait_outside_click, window_rect};
use super::stack_rules::{growth_region, same_anchor};
use super::{fail, foreground, is_visible, query_main, require, ui, visible_rect, Ctx};

const POLL: Duration = Duration::from_millis(25);
const ACTION_WAIT: Duration = Duration::from_secs(12);

#[derive(Clone, Copy)]
struct Window {
    hwnd: usize,
    identity: WindowIdentity,
}

impl Window {
    fn verified_rect(self) -> Option<Rect> {
        (ui::owned_identity(self.hwnd) == Some(self.identity))
            .then(|| window_rect(&self.identity))
            .flatten()
    }
}

fn lookup(
    handle: &tauri::AppHandle<tauri::Wry>,
    label: &'static str,
    deadline: Instant,
    check: impl Fn(),
) -> Option<Window> {
    query_main(handle, deadline, check, move |app| {
        let window = app.get_webview_window(label)?;
        let hwnd = window
            .hwnd()
            .unwrap_or_else(|_| fail("failed_named_window_unreadable"))
            .0 as usize;
        let identity =
            ui::owned_identity(hwnd).unwrap_or_else(|| fail("failed_named_window_identity"));
        Some(Window { hwnd, identity })
    })
}

pub(super) fn run(
    ctx: &mut Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    baseline: usize,
    (former, scale): (Rect, f64),
    outside: bool,
    open_main: bool,
) {
    let lower = Window {
        hwnd: baseline,
        identity: ui::owned_identity(baseline).unwrap_or_else(|| fail("failed_lower_identity")),
    };
    let lower_rect = lower
        .verified_rect()
        .unwrap_or_else(|| fail("failed_lower_frame"));
    let (target, original) = ctx.create_target(Rect {
        x: 150,
        y: 150,
        width: 380,
        height: 280,
    });
    let (serial, _, _) = ctx.wait_new(original.identity);
    let audit = ctx.wait_outcome(serial);
    let changed = matches!(original.frame, WindowFrame::Current(frame)
        if visible_rect(&original.identity).is_some_and(|rect| rect != frame.visible));
    require(
        audit.adapted && audit.changed && changed,
        "failed_target_write_unverified",
    );
    let shown = read_toast(ctx);
    require(
        shown.phase == AutoFitToastPhase::Shown
            && shown.toast_seq == 1
            && shown.affected_count == 1
            && !shown.held
            && ctx.runtime.undo_state_ipc().is_ok_and(|state| {
                state.phase == UndoPhase::Idle
                    && state.history_depth == 1
                    && state.failed_count == 0
            }),
        "failed_initial_state",
    );
    let expiry = shown
        .expires_at_ms
        .unwrap_or_else(|| fail("failed_original_deadline_missing"));
    let host = wait_for_shown_host(ctx, handle, former);
    ctx.require_quiet();
    require(
        ctx.ui.destroy(target, original.identity) && ui::owned_identity(target).is_none(),
        "failed_target_destroy_unverified",
    );
    ctx.require_quiet();
    require(now_ms() < expiry, "failed_action_window_elapsed");
    let accepted = await_undo(ctx, lower, lower_rect, &shown, expiry);
    let (failed, settled) = wait_for_persistence(
        ctx, lower, lower_rect, host, &shown, &accepted, former, expiry,
    );
    println!("OBSERVED stage=failed_persistent primary_dpi={} host={failed:?} old_deadline_elapsed=true foreground=true",
        (scale * 96.0).round() as i32);
    let region =
        growth_region(failed, former).unwrap_or_else(|| fail("failed_outside_region_missing"));
    let hit =
        |bounds: Rect| ui::window_at(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
    let outside_hits_lower = hit(region) == lower.hwnd;
    let card_hits_host = hit(failed) == host.hwnd;
    require_failure_surface(ctx, lower, lower_rect, host, &shown, &settled, failed);
    println!("OBSERVED stage=failed_hit_probe outside_hits_lower={outside_hits_lower} card_hits_host={card_hits_host}");
    failed_hit_probe(outside_hits_lower, card_hits_host).unwrap_or_else(|code| fail(code));
    if outside {
        require_failed(ctx, &shown, &settled);
        let tick = wait_outside_click(
            ctx,
            lower.hwnd,
            lower.identity,
            lower_rect,
            host.hwnd,
            host.identity,
            failed,
            region,
            Some(Instant::now() + ACTION_WAIT),
        );
        ctx.permit = Some((lower.hwnd, lower.identity, tick));
        require_failure_surface(ctx, lower, lower_rect, host, &shown, &settled, failed);
        println!("OBSERVED stage=failed_outside click_pair=true foreground=true");
    } else {
        println!("UNVERIFIED code=failed_outside_not_selected");
    }
    if open_main {
        await_open(
            ctx, handle, lower, lower_rect, host, &shown, &settled, failed,
        );
    } else {
        println!("UNVERIFIED code=failed_open_not_selected");
    }
}

fn read_toast(ctx: &Ctx) -> AutoFitToastSnapshot {
    ctx.runtime
        .auto_fit_toast_state_ipc()
        .unwrap_or_else(|| fail("failed_toast_missing"))
}

fn keep_lower(lower: Window, rect: Rect) {
    require(
        is_visible(lower.hwnd) && lower.verified_rect() == Some(rect),
        "failed_lower_changed",
    );
}

fn wait_for_shown_host(ctx: &Ctx, handle: &tauri::AppHandle<tauri::Wry>, former: Rect) -> Window {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if let Some(host) = lookup(handle, AUTO_FIT_TOAST_LABEL, deadline, || {
            ctx.require_quiet()
        }) {
            if is_visible(host.hwnd)
                && host
                    .verified_rect()
                    .is_some_and(|rect| same_anchor(rect, former))
            {
                return host;
            }
        }
        std::thread::sleep(POLL);
    }
}

fn await_undo(
    ctx: &mut Ctx,
    lower: Window,
    lower_rect: Rect,
    shown: &AutoFitToastSnapshot,
    expiry: u64,
) -> AutoFitToastSnapshot {
    ctx.require_quiet();
    let (_, _, before) = ctx
        .permit
        .unwrap_or_else(|| fail("failed_undo_permit_missing"));
    require(
        ctx.ui.prompt(lower.hwnd, lower.identity, ui::Prompt::Undo),
        "failed_undo_prompt",
    );
    ctx.require_quiet();
    require(now_ms() < expiry, "failed_action_window_elapsed");
    let armed = ui::input_clock();
    let deadline = Instant::now() + ACTION_WAIT;
    println!("STAGE name=failed_undo_authorized");
    loop {
        ctx.require_active();
        keep_lower(lower, lower_rect);
        require(foreground() == lower.hwnd, "failed_undo_foreground_changed");
        require(
            Instant::now() < deadline && now_ms() < expiry,
            "failed_undo_timeout",
        );
        let state = read_toast(ctx);
        require(same_round(shown, &state), "failed_undo_round_changed");
        match state.phase {
            AutoFitToastPhase::Shown => {}
            AutoFitToastPhase::Consumed | AutoFitToastPhase::UndoFailed => {
                let tick = action_boundary(before, armed, ui::last_input_tick())
                    .unwrap_or_else(|| fail("failed_undo_input_boundary"));
                println!("OBSERVED stage=failed_undo_progress same_round=true input_boundary=true click_pair_unverified=true persistence_unverified=true");
                // 卡内按键不被夹具读取。只在首次看到同轮动作进展时结束获准输入期。
                ctx.permit = Some((lower.hwnd, lower.identity, tick));
                ctx.require_quiet();
                require(
                    ctx.ui.prompt(lower.hwnd, lower.identity, ui::Prompt::Wait),
                    "failed_wait_prompt",
                );
                return state;
            }
            _ => fail("failed_undo_state"),
        }
        std::thread::sleep(POLL);
    }
}

fn require_failed(ctx: &Ctx, shown: &AutoFitToastSnapshot, failed: &AutoFitToastSnapshot) {
    let state = read_toast(ctx);
    require(
        state.revision == failed.revision
            && ctx
                .runtime
                .undo_state_ipc()
                .is_ok_and(|undo| failed_round(shown, &state, &undo)),
        "failed_persistent_state_changed",
    );
}

#[allow(clippy::too_many_arguments)]
fn wait_for_persistence(
    ctx: &Ctx,
    lower: Window,
    lower_rect: Rect,
    host: Window,
    shown: &AutoFitToastSnapshot,
    accepted: &AutoFitToastSnapshot,
    former: Rect,
    expiry: u64,
) -> (Rect, AutoFitToastSnapshot) {
    let deadline = Instant::now() + ACTION_WAIT;
    let mut revision = None;
    let mut stable = None;
    let mut samples = 0;
    loop {
        ctx.require_quiet();
        keep_lower(lower, lower_rect);
        require(Instant::now() < deadline, "failed_persistence_timeout");
        let state = read_toast(ctx);
        require(
            same_round(shown, &state) && state.revision >= accepted.revision,
            "failed_round_changed",
        );
        let undo = ctx
            .runtime
            .undo_state_ipc()
            .unwrap_or_else(|_| fail("failed_history_unreadable"));
        if failed_round(shown, &state, &undo) {
            if revision.is_none() {
                println!("OBSERVED stage=failed_state same_round=true retry_required=true window_closed=true no_expiry=true");
            }
            let bound_revision = revision.get_or_insert(state.revision);
            require(*bound_revision == state.revision, "failed_revision_changed");
            let rect = host
                .verified_rect()
                .unwrap_or_else(|| fail("failed_host_identity_changed"));
            let ready = failed_surface_ready(former, rect, is_visible(host.hwnd))
                .unwrap_or_else(|code| fail(code));
            if ready && beyond_original_expiry(now_ms(), expiry) {
                samples = if stable == Some(rect) { samples + 1 } else { 1 };
                stable = Some(rect);
                if samples == 3 {
                    return (rect, state);
                }
            } else {
                stable = None;
                samples = 0;
            }
        } else {
            require(
                revision.is_none() && state.phase == AutoFitToastPhase::Consumed,
                "failed_not_retry_required",
            );
        }
        std::thread::sleep(POLL);
    }
}

#[allow(clippy::too_many_arguments)]
fn require_failure_surface(
    ctx: &Ctx,
    lower: Window,
    lower_rect: Rect,
    host: Window,
    shown: &AutoFitToastSnapshot,
    failed: &AutoFitToastSnapshot,
    rect: Rect,
) {
    ctx.require_quiet();
    keep_lower(lower, lower_rect);
    require_failed(ctx, shown, failed);
    require(
        is_visible(host.hwnd) && host.verified_rect() == Some(rect),
        "failed_host_frame_changed",
    );
}

#[allow(clippy::too_many_arguments)]
fn await_open(
    ctx: &Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    lower: Window,
    lower_rect: Rect,
    host: Window,
    shown: &AutoFitToastSnapshot,
    failed: &AutoFitToastSnapshot,
    rect: Rect,
) {
    require_failure_surface(ctx, lower, lower_rect, host, shown, failed, rect);
    require(
        lookup(
            handle,
            MAIN_WINDOW_LABEL,
            Instant::now() + Duration::from_secs(4),
            || ctx.require_quiet(),
        )
        .is_none(),
        "failed_main_already_exists",
    );
    let (_, _, before) = ctx
        .permit
        .unwrap_or_else(|| fail("failed_open_permit_missing"));
    require(
        ctx.ui
            .prompt(lower.hwnd, lower.identity, ui::Prompt::OpenMain),
        "failed_open_prompt",
    );
    ctx.require_quiet();
    let armed = ui::input_clock();
    let deadline = Instant::now() + ACTION_WAIT;
    println!("STAGE name=failed_open_authorized");
    let mut stable: Option<(usize, WindowIdentity, u32)> = None;
    loop {
        ctx.require_active();
        keep_lower(lower, lower_rect);
        require_failed(ctx, shown, failed);
        let main = lookup(handle, MAIN_WINDOW_LABEL, deadline, || ctx.require_active());
        let front = foreground();
        if front != lower.hwnd {
            let window = main
                .filter(|window| window.hwnd == front)
                .unwrap_or_else(|| fail("failed_open_foreground_changed"));
            require(
                is_visible(front)
                    && window
                        .verified_rect()
                        .is_some_and(|frame| frame.width > 0 && frame.height > 0),
                "failed_open_main_unverified",
            );
            let tick = action_boundary(before, armed, ui::last_input_tick())
                .unwrap_or_else(|| fail("failed_open_input_boundary"));
            let current = (front, window.identity, tick);
            if stable == Some(current) {
                println!("OBSERVED stage=failed_open owned_main_visible=true foreground=true failure_kept=true");
                return;
            }
            require(stable.is_none(), "failed_open_after_action_changed");
            stable = Some(current);
        } else {
            require(
                stable.is_none() && is_visible(host.hwnd) && host.verified_rect() == Some(rect),
                "failed_open_surface_changed",
            );
        }
        std::thread::sleep(POLL);
    }
}
