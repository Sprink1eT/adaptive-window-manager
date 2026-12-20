//! 仅自建靶窗的撤销失败场景。卡内动作由用户执行，夹具只读回结果。
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
    beyond_original_expiry, delivery_observed, failed_hit_probe, failed_round,
    failed_surface_ready, same_round,
};
use super::receipt::{wait_outside_click, window_rect};
use super::stack_draw::{Cue, Request};
use super::stack_focus::FocusTrace;
use super::stack_layout::{Arm, Probe};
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

#[derive(Default)]
struct Evidence {
    undo_delivery: bool,
    undo_effect: bool,
    open_delivery: bool,
    open_effect: bool,
    focus: bool,
    open_selected: bool,
}

impl Drop for Evidence {
    fn drop(&mut self) {
        for (stage, verified) in [
            ("failed_undo_delivery", self.undo_delivery),
            ("failed_undo_effect", self.undo_effect),
            ("failed_focus", self.focus),
        ]
        .into_iter()
        .chain(
            self.open_selected
                .then_some([
                    ("failed_open_delivery", self.open_delivery),
                    ("failed_open_effect", self.open_effect),
                ])
                .into_iter()
                .flatten(),
        ) {
            let verdict = if verified { "PASS" } else { "UNVERIFIED" };
            println!("{verdict} stage={stage}");
        }
    }
}

struct Site<'a> {
    app: &'a tauri::AppHandle<tauri::Wry>,
    lower: Window,
    lower_rect: Rect,
    host: Window,
    scale: f64,
}

struct Invitation<'a> {
    probe: Probe<'a>,
    arm: Arm,
    cue: Cue,
    deadline: Instant,
    draw_ack: Instant,
}

impl Invitation<'_> {
    fn pair(&self, expected: &AutoFitToastSnapshot) -> Option<Instant> {
        let (receipt, after_draw) = self
            .probe
            .single_receipt(self.arm.token, self.deadline, expected)
            .unwrap_or_else(|| fail("failed_pointer_receipt_missing"));
        require(!receipt.invalid, "failed_pointer_receipt_invalid");
        let paired = receipt.paired(self.arm.token, ACTION_WAIT.as_millis() as u64)
            && Instant::now() < self.deadline;
        require(
            paired || self.probe.client_matches(self.arm.client),
            "failed_pointer_client_changed",
        );
        if !paired {
            return None;
        }
        let offset = after_draw.filter(|ms| *ms > 0.0 && *ms < ACTION_WAIT.as_millis() as f64)?;
        // 收到 WebView 确认的时刻晚于其时间下界。加余量作派发的保守上界。
        self.draw_ack
            .checked_add(Duration::from_secs_f64(offset / 1000.0) + Duration::from_millis(2))
    }
}

impl<'a> Site<'a> {
    fn invite(
        &self,
        ctx: &Ctx,
        expected: &AutoFitToastSnapshot,
        deadline: Instant,
        focus_lost: Arc<AtomicBool>,
        opening: bool,
    ) -> Invitation<'a> {
        let stable_deadline = deadline.min(Instant::now() + Duration::from_millis(750));
        let (probe, arm) = loop {
            ctx.require_quiet();
            keep_lower(self.lower, self.lower_rect);
            let state = read_toast(ctx);
            require(
                same_round(expected, &state)
                    && state.phase == expected.phase
                    && (!opening || state.revision == expected.revision)
                    && !focus_lost.load(Ordering::Acquire),
                "failed_invitation_state_changed",
            );
            let host = self
                .host
                .verified_rect()
                .filter(|_| is_visible(self.host.hwnd))
                .unwrap_or_else(|| fail("failed_invitation_host_missing"));
            let probe = Probe {
                app: self.app,
                hwnd: self.host.hwnd,
                identity: self.host.identity,
                host,
                lower: self.lower.hwnd,
                scale: self.scale,
            };
            require(
                Instant::now() < stable_deadline,
                "failed_button_layout_unverified",
            );
            if let Some(arm) = probe.arm_single(&state, opening, deadline) {
                break (probe, arm);
            }
            if let Some(diagnostic) = probe.diagnose_single(&state, opening, deadline) {
                println!(
                    "OBSERVED stage=failed_button_layout_diagnostic role={} same_round={} revision_exact={} animating={} card_complete={} button_complete={} dom_hit={} native_hit={} host_identity={} client_matched={}",
                    if diagnostic.role { "failed" } else { "shown" },
                    diagnostic.same_round,
                    diagnostic.revision_exact,
                    diagnostic.animating,
                    diagnostic.card_complete,
                    diagnostic.button_complete,
                    diagnostic.dom_hit,
                    diagnostic.native_hit,
                    diagnostic.host_identity,
                    diagnostic.client_matched,
                );
            } else {
                println!(
                    "OBSERVED stage=failed_button_layout_diagnostic role={} same_round=false revision_exact=false animating=false card_complete=false button_complete=false dom_hit=false native_hit=unverified host_identity=false client_matched=false",
                    if opening { "failed" } else { "shown" },
                );
            }
            std::thread::sleep(POLL);
        };
        let token = arm.token;
        let request = Request {
            token,
            caption: if opening {
                "现在点失败卡内的「打开适窗」"
            } else {
                "现在点提示卡内的「撤销」"
            },
            hwnd: self.lower.hwnd,
            lower: self.lower.identity,
            lower_rect: self.lower_rect,
            host: self.host.hwnd,
            host_identity: self.host.identity,
            host_rect: probe.host,
            scale: self.scale,
            deadline,
            cancelled: ctx.cancelled.clone(),
            focus_lost,
        };
        let draw_ack = Cell::new(None);
        let cue = super::stack_invitation::open(
            token,
            || {
                request.live()
                    && probe.client_matches(arm.client)
                    && ctx.runtime.auto_fit_toast_state_ipc().is_some_and(|state| {
                        same_round(expected, &state)
                            && state.phase == expected.phase
                            && (!opening || state.revision == expected.revision)
                    })
            },
            || ctx.ui.draw_stack_cue(request.clone()),
            |cue| cue.check(token),
            |generation| {
                let confirmed = probe.open_after_draw(generation, deadline, arm.client)?;
                draw_ack.set(Some(Instant::now()));
                Some(confirmed)
            },
        )
        .unwrap_or_else(|code| fail(code));
        println!(
            "OBSERVED stage=failed_invitation_drawn action={} generation={token}",
            if opening { "open" } else { "undo" }
        );
        Invitation {
            probe,
            arm,
            cue,
            deadline,
            draw_ack: draw_ack
                .get()
                .unwrap_or_else(|| fail("failed_draw_ack_missing")),
        }
    }
}

pub(super) fn run(
    ctx: &mut Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    baseline: usize,
    (former, scale): (Rect, f64),
    outside: bool,
    open_main: bool,
) {
    let mut evidence = Evidence {
        open_selected: open_main,
        ..Evidence::default()
    };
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
    let site = Site {
        app: handle,
        lower,
        lower_rect,
        host,
        scale,
    };
    let focus_lost = ctx
        .ui
        .watch_focus(lower.hwnd, lower.identity)
        .unwrap_or_else(|| fail("failed_focus_watch_missing"));
    let accepted = await_undo(ctx, &site, &shown, expiry, &mut evidence, &focus_lost);
    let (failed, settled) = wait_for_persistence(
        ctx,
        lower,
        lower_rect,
        host,
        &shown,
        &accepted,
        former,
        expiry,
        &focus_lost,
    );
    evidence.undo_effect = true;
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
    require(!focus_lost.load(Ordering::Acquire), "failed_focus_lost");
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
        await_open(ctx, &site, &shown, &settled, failed, &mut evidence);
    } else {
        println!("UNVERIFIED code=failed_open_not_selected");
        evidence.focus = true;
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
        require(Instant::now() < deadline, "failed_shown_host_timeout");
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
    site: &Site<'_>,
    shown: &AutoFitToastSnapshot,
    expiry: u64,
    evidence: &mut Evidence,
    focus_lost: &Arc<AtomicBool>,
) -> AutoFitToastSnapshot {
    let remaining = expiry
        .checked_sub(now_ms())
        .unwrap_or_else(|| fail("failed_action_window_elapsed"));
    let deadline = Instant::now() + ACTION_WAIT.min(Duration::from_millis(remaining));
    let invite = site.invite(ctx, shown, deadline, focus_lost.clone(), false);
    println!("STAGE name=failed_undo_authorized");
    loop {
        ctx.require_quiet();
        keep_lower(site.lower, site.lower_rect);
        require(
            !focus_lost.load(Ordering::Acquire) && invite.cue.check(invite.arm.token),
            "failed_undo_cue_or_focus_changed",
        );
        require(
            Instant::now() < deadline && now_ms() < expiry,
            "failed_undo_timeout",
        );
        if !evidence.undo_delivery {
            evidence.undo_delivery = invite.pair(shown).is_some();
        }
        let state = read_toast(ctx);
        require(same_round(shown, &state), "failed_undo_round_changed");
        match state.phase {
            AutoFitToastPhase::Shown => {}
            AutoFitToastPhase::Consumed | AutoFitToastPhase::UndoFailed => {
                // 状态可在读回事件后推进；再取一次已锁存回执。
                evidence.undo_delivery |= invite.pair(shown).is_some();
                require(
                    delivery_observed(true, evidence.undo_delivery),
                    "failed_undo_delivery_unverified",
                );
                ctx.require_quiet();
                require(
                    !focus_lost.load(Ordering::Acquire) && invite.cue.check(invite.arm.token),
                    "failed_undo_cue_or_focus_changed",
                );
                require(
                    ctx.ui.retire_stack_cue(&invite.cue, deadline),
                    "failed_undo_cue_retirement",
                );
                require(
                    ctx.ui
                        .prompt(site.lower.hwnd, site.lower.identity, ui::Prompt::Wait),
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
    focus_lost: &AtomicBool,
) -> (Rect, AutoFitToastSnapshot) {
    let deadline = Instant::now() + ACTION_WAIT;
    let mut revision = None;
    let mut stable = None;
    let mut samples = 0;
    loop {
        ctx.require_quiet();
        require(!focus_lost.load(Ordering::Acquire), "failed_focus_lost");
        keep_lower(lower, lower_rect);
        ctx.observe_input();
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

fn await_open(
    ctx: &Ctx,
    site: &Site<'_>,
    shown: &AutoFitToastSnapshot,
    failed: &AutoFitToastSnapshot,
    rect: Rect,
    evidence: &mut Evidence,
) {
    require_failure_surface(
        ctx,
        site.lower,
        site.lower_rect,
        site.host,
        shown,
        failed,
        rect,
    );
    let record = ctx
        .runtime
        .undo_state_ipc()
        .unwrap_or_else(|_| fail("failed_history_unreadable"));
    let deadline = Instant::now() + ACTION_WAIT;
    require(
        lookup(site.app, MAIN_WINDOW_LABEL, deadline, || {
            ctx.require_quiet()
        })
        .is_none(),
        "failed_main_already_exists",
    );
    let trace = Arc::new(FocusTrace::default());
    let lost = ctx
        .ui
        .watch_focus_with_trace(site.lower.hwnd, site.lower.identity, Some(trace.clone()))
        .unwrap_or_else(|| fail("failed_open_focus_watch_missing"));
    let invite = site.invite(ctx, failed, deadline, lost.clone(), true);
    println!("STAGE name=failed_open_authorized");
    let mut stable = None;
    let mut dispatched_by = None;
    loop {
        ctx.require_active();
        keep_lower(site.lower, site.lower_rect);
        ctx.observe_input();
        require(
            Instant::now() < deadline && !trace.invalid.load(Ordering::Acquire),
            "failed_open_deadline_or_focus",
        );
        require_failed(ctx, shown, failed);
        require(
            ctx.runtime
                .undo_state_ipc()
                .is_ok_and(|state| state == record),
            "failed_open_record_changed",
        );
        let main = lookup(site.app, MAIN_WINDOW_LABEL, deadline, || {
            ctx.require_active()
        });
        let front = foreground();
        if front == site.lower.hwnd {
            require(
                stable.is_none()
                    && !lost.load(Ordering::Acquire)
                    && trace.next.load(Ordering::Acquire) == 0
                    && invite.cue.check(invite.arm.token)
                    && invite.probe.client_matches(invite.arm.client)
                    && site.host.verified_rect() == Some(rect),
                "failed_open_surface_changed",
            );
        } else {
            let window = main
                .filter(|window| {
                    window.hwnd == front && trace.next.load(Ordering::Acquire) == front
                })
                .unwrap_or_else(|| fail("failed_open_foreground_changed"));
            require(
                is_visible(front)
                    && window
                        .verified_rect()
                        .is_some_and(|frame| frame.width > 0 && frame.height > 0),
                "failed_open_main_unverified",
            );
        }
        if dispatched_by.is_none() {
            dispatched_by = invite.pair(failed);
        }
        if front != site.lower.hwnd {
            let lost_at = *trace
                .lost_at
                .lock()
                .unwrap_or_else(|_| fail("failed_open_focus_history"));
            evidence.open_delivery = dispatched_by.is_some();
            require(
                delivery_observed(true, evidence.open_delivery),
                "failed_open_delivery_unverified",
            );
            require(
                super::failed_rules::dispatch_before_focus(dispatched_by, lost_at),
                "failed_open_focus_order_unverified",
            );
            let current = main.map(|window| (window.hwnd, window.identity));
            if stable == current {
                require(
                    foreground() == front
                        && !trace.invalid.load(Ordering::Acquire)
                        && Instant::now() < deadline,
                    "failed_open_foreground_changed",
                );
                require_failed(ctx, shown, failed);
                require(
                    ctx.runtime
                        .undo_state_ipc()
                        .is_ok_and(|state| state == record),
                    "failed_open_record_changed",
                );
                evidence.open_effect = true;
                evidence.focus = true;
                return;
            }
            require(stable.is_none(), "failed_open_after_action_changed");
            stable = current;
        } else {
            evidence.open_delivery = dispatched_by.is_some();
        }
        std::thread::sleep(POLL);
    }
}
