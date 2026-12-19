//! #266 步骤 2/4 的双卡、原期限收缩与自然隐藏检查。
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};
use adaptive_wm::ipc::types::UndoPhase;
use adaptive_wm::runtime::logging::now_ms;
use tauri::Manager;
use wm_core::frame_geometry::Rect;
use wm_win::monitor::MonitorInfo;
use wm_win::window_observation::{ObservationEvent, ObservationSkipReason};
use wm_win::window_snapshot::{WindowIdentity, WindowSnapshot};

use super::receipt::{wait_outside_click, window_rect};
use super::stack_gate::{resolve_stage, StageEvidence};
use super::stack_layout::Probe;
use super::stack_round::{
    pair_overlaps, refresh_layout, same_round, second_launch_due, shown_round, undo_launch_live,
    StableFirst, SECOND_LAUNCH_MAX_MS, STABLE_SAMPLES,
};
use super::stack_rules::{
    consecutive, growth_region, hidden_positive, returned_single, same_anchor,
    vacated_click_region, StackObservations,
};
use super::stack_undo::{self, UndoCheck};
use super::{fail, foreground, is_visible, query_main, require, ui, visible_rect, within, Ctx};

const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Observe,
    VacatedClick,
    Undo,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BoundWindow {
    hwnd: usize,
    identity: WindowIdentity,
    rect: Rect,
}

struct Target {
    identity: WindowIdentity,
    original: WindowSnapshot,
    serial: u64,
    adapted: Rect,
    adapted_snapshot: WindowSnapshot,
    app_key: String,
    toast: AutoFitToastSnapshot,
    expiry: u64,
}

#[derive(Clone, Copy)]
struct FirstWitness {
    at: u64,
    client: Rect,
    deadline: Instant,
}

struct Scene<'a> {
    handle: &'a tauri::AppHandle<tauri::Wry>,
    lower: BoundWindow,
    host_identity: Option<WindowIdentity>,
    seeded_rect: Rect,
    observations: StackObservations,
    focus_lost: Option<Arc<AtomicBool>>,
}

pub(super) fn run(
    ctx: &mut Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    baseline: usize,
    monitor: &MonitorInfo,
    (former, scale): (Rect, f64),
    action: Action,
) {
    let mut stages = (action == Action::Undo).then(stack_undo::Stages::default);
    ctx.require_quiet();
    let identity = ui::owned_identity(baseline).unwrap_or_else(|| fail("stack_lower_identity"));
    let rect = window_rect(&identity).unwrap_or_else(|| fail("stack_lower_frame"));
    let focus_lost = (action == Action::Undo).then(|| {
        ctx.ui
            .watch_focus(baseline, identity)
            .unwrap_or_else(|| super::unverified("stack_focus_watch_missing"))
    });
    let mut scene = Scene {
        handle,
        lower: BoundWindow {
            hwnd: baseline,
            identity,
            rect,
        },
        observations: StackObservations::default(),
        focus_lost,
        host_identity: None,
        seeded_rect: Rect {
            x: monitor.work_area.x + 120,
            y: monitor.work_area.y + 90,
            width: 880,
            height: 620,
        },
    };
    println!("STAGE name=stack_first");
    let mut first = scene.adapt(
        ctx,
        1,
        None,
        None,
        Rect {
            x: 150,
            y: 150,
            width: 380,
            height: 280,
        },
    );
    let single = scene.stable_host(ctx, &first, None, "stack_first_surface", |rect| {
        same_anchor(former, rect) && rect.height < former.height
    });
    println!(
        "OBSERVED stage=stack_first_surface primary_dpi={} host={:?} foreground=true",
        (scale * 96.0).round() as i32,
        single.rect
    );
    let single_probe = scene.probe(single, scale);
    let undo_witness = if action == Action::Undo {
        let (shot, witness) = scene.wait_for_first_presentation(ctx, &first, single, &single_probe);
        first.toast = shot;
        Some(witness)
    } else {
        first.toast = scene.wait_for_timed_overlap(ctx, &first, single, &single_probe);
        None
    };
    first.expiry = shown_expiry(&first.toast);
    let gate = undo_witness
        .as_ref()
        .map(|witness| scene.second_gate(ctx, &first, single, witness));
    println!("STAGE name=stack_second");
    let second = scene.adapt(
        ctx,
        2,
        Some(&first),
        gate,
        Rect {
            x: 170,
            y: 170,
            width: 360,
            height: 260,
        },
    );
    scene.observe_pending(ctx);
    scene.require_pair(&first, &second, undo_witness.map(|witness| witness.at));
    scene.require_readback(&first);
    let double = scene.stable_host(ctx, &second, Some(single), "stack_double_surface", |rect| {
        now_ms() < first.expiry && growth_region(single.rect, rect).is_some()
    });
    println!(
        "OBSERVED stage=stack_growth primary_dpi={} single={:?} double={:?} foreground=true",
        (scale * 96.0).round() as i32,
        single.rect,
        double.rect
    );

    let layout_deadline = Instant::now() + Duration::from_millis(750);
    let (double, armed) = scene.layout_ready(
        ctx,
        &first,
        &second,
        (double, layout_deadline),
        scale,
        action == Action::Undo,
    );
    let probe = scene.probe(double, scale);
    println!(
        "OBSERVED stage=stack_layout_confirmed host={:?}",
        double.rect
    );

    if let Some(stages) = &mut stages {
        let armed = armed.unwrap_or_else(|| super::unverified("stack_button_arm_missing"));
        println!("OBSERVED stage=stack_natural_shrink applicable=false reason=undo_selected");
        scene.confirm_undo(
            ctx,
            &first,
            &second,
            &probe,
            (armed, layout_deadline),
            stages,
        );
        return;
    }

    let shrunk = scene.wait_for_return(ctx, &first, &second, single, double);
    let region = growth_region(shrunk.rect, double.rect)
        .and_then(|band| vacated_click_region(shrunk.rect, double.rect, band))
        .unwrap_or_else(|| fail("stack_vacated_region"));
    println!("UNVERIFIED code=stack_internal_gap_click_unverified");
    println!(
        "OBSERVED stage=stack_shrink host={:?} vacated={region:?} newer_shown=true foreground=true",
        shrunk.rect
    );
    if action == Action::VacatedClick {
        scene.confirm_vacated_click(ctx, &second, region, shrunk);
    } else {
        println!("UNVERIFIED code=stack_vacated_click_not_selected");
    }
    scene.wait_for_hide(ctx, &second, shrunk);
    scene.require_readback(&first);
    scene.require_readback(&second);
    scene.require_depth(ctx, 2);
    scene.observe_pending(ctx);
}

impl<'a> Scene<'a> {
    fn require_quiet(&self, ctx: &Ctx) {
        if self
            .focus_lost
            .as_ref()
            .is_some_and(|lost| lost.load(Ordering::Acquire))
        {
            super::unverified("stack_focus_lost");
        }
        ctx.require_quiet();
        require(
            is_visible(self.lower.hwnd)
                && window_rect(&self.lower.identity) == Some(self.lower.rect),
            "stack_lower_changed",
        );
    }

    fn observe(
        &mut self,
        ctx: &Ctx,
        event: ObservationEvent,
        expected: Option<WindowIdentity>,
    ) -> Option<(u64, String)> {
        match event {
            ObservationEvent::NewWindowAppeared {
                identity,
                window,
                app_key,
                ..
            } => {
                let known_host =
                    self.host_identity == Some(identity) && window_rect(&identity).is_some();
                if expected != Some(identity) && (known_host || ctx.known_auxiliary(identity)) {
                    self.observations.skip(window.window_id.raw());
                    return None;
                }
                require(
                    self.observations.accept_candidate(
                        expected == Some(identity) && window.generation > 0 && app_key.is_some(),
                    ),
                    "stack_unexpected_candidate",
                );
                Some((
                    window.window_id.raw(),
                    app_key
                        .unwrap_or_else(|| fail("stack_app_key_missing"))
                        .as_str()
                        .to_owned(),
                ))
            }
            ObservationEvent::Skipped {
                window: Some(window),
                reason:
                    ObservationSkipReason::PermissionDenied
                    | ObservationSkipReason::UnknownOrigin
                    | ObservationSkipReason::ExistingAtStartup,
            } => {
                // 原生观察器也给拒绝/已有窗分配全局 serial，不把这些事件视为业务候选。
                self.observations.skip(window.window_id.raw());
                None
            }
            _ => None,
        }
    }

    fn observe_pending(&mut self, ctx: &Ctx) {
        for _ in 0..256 {
            ctx.require_active();
            match ctx.events.try_recv() {
                Ok(event) => {
                    self.observe(ctx, event, None);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => fail("stack_observation_disconnected"),
            }
        }
        fail("stack_observation_backlog");
    }

    fn wait_candidate(&mut self, ctx: &Ctx, expected: WindowIdentity) -> (u64, String) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            self.require_quiet(ctx);
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| fail("stack_candidate_timeout"));
            match ctx.events.recv_timeout(POLL.min(remaining)) {
                Ok(event) => {
                    self.require_quiet(ctx);
                    require(Instant::now() < deadline, "stack_candidate_timeout");
                    if let Some(candidate) = self.observe(ctx, event, Some(expected)) {
                        require(
                            window_rect(&expected).is_some(),
                            "stack_candidate_identity_changed",
                        );
                        return candidate;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => fail("stack_observation_disconnected"),
            }
        }
    }

    fn adapt(
        &mut self,
        ctx: &mut Ctx,
        seq: u64,
        first: Option<&Target>,
        gate: Option<ui::TargetGate>,
        original_rect: Rect,
    ) -> Target {
        self.require_quiet(ctx);
        self.observe_pending(ctx);
        if let Some(gate) = &gate {
            gate().unwrap_or_else(|code| fail(code));
        } else if let Some(first) = first {
            let _ = self.current_shown(ctx, first);
            require(
                second_launch_due(first.toast.issued_at_ms, now_ms(), false)
                    .unwrap_or_else(|code| fail(code)),
                "stack_second_launch_window",
            );
        }
        let (_, original) = ctx.create_target_with_gate(original_rect, gate);
        let identity = original.identity;
        let (serial, app_key) = self.wait_candidate(ctx, identity);
        let audit = ctx.wait_outcome(serial);
        self.require_quiet(ctx);
        require(
            audit.adapted && audit.changed,
            "stack_target_write_unverified",
        );
        let adapted_snapshot = super::snapshot_for_identity(&identity)
            .unwrap_or_else(|_| super::unverified("stack_target_frame_missing"));
        let wm_win::window_snapshot::WindowFrame::Current(adapted_frame) = adapted_snapshot.frame
        else {
            super::unverified("stack_target_frame_missing");
        };
        let bounds = adapted_frame.visible;
        let original_frame = match original.frame {
            wm_win::window_snapshot::WindowFrame::Current(frame) => frame.visible,
            _ => fail("stack_target_original_frame"),
        };
        require(
            bounds != original_frame && within(Some(bounds), self.seeded_rect),
            "stack_target_readback_mismatch",
        );
        let toast = ctx
            .runtime
            .auto_fit_toast_state_ipc()
            .unwrap_or_else(|| fail("stack_toast_missing"));
        require(
            toast.toast_seq == seq
                && toast.affected_count == 1
                && toast.phase == AutoFitToastPhase::Shown,
            "stack_toast_sequence_or_phase",
        );
        let expiry = toast
            .expires_at_ms
            .unwrap_or_else(|| fail("stack_toast_expiry_missing"));
        require(expiry > now_ms(), "stack_toast_already_expired");
        self.require_depth(ctx, seq as u32);
        self.require_quiet(ctx);
        println!("OBSERVED stage=stack_fit slot={seq} changed=true original={original_frame:?} readback={bounds:?} foreground=true");
        Target {
            identity,
            original,
            serial,
            adapted: bounds,
            adapted_snapshot,
            app_key,
            toast,
            expiry,
        }
    }

    fn require_depth(&self, ctx: &Ctx, depth: u32) {
        require(
            ctx.runtime.undo_state_ipc().is_ok_and(|state| {
                state.phase == UndoPhase::Idle
                    && state.history_depth == depth
                    && state.failed_count == 0
            }),
            "stack_undo_depth",
        );
    }

    fn probe(&self, host: BoundWindow, scale: f64) -> Probe<'a> {
        Probe {
            app: self.handle,
            hwnd: host.hwnd,
            identity: host.identity,
            host: host.rect,
            lower: self.lower.hwnd,
            scale,
        }
    }

    fn verify_layout_basis(
        &self,
        ctx: &Ctx,
        first: &Target,
        second: &Target,
        host: BoundWindow,
    ) -> (BoundWindow, AutoFitToastSnapshot) {
        let quiet = ctx.permit.is_some_and(|(hwnd, identity, _)| {
            hwnd == self.lower.hwnd
                && identity == self.lower.identity
                && ui::verify_baseline(hwnd, identity).is_ok()
        });
        if !quiet
            || ctx.cancelled.load(Ordering::Acquire)
            || self
                .focus_lost
                .as_ref()
                .is_some_and(|lost| lost.load(Ordering::Acquire))
        {
            super::unverified("stack_focus_or_identity_changed");
        }
        if ui::owned_identity(host.hwnd) != Some(host.identity)
            || !is_visible(host.hwnd)
            || window_rect(&self.lower.identity) != Some(self.lower.rect)
            || super::snapshot_for_identity(&first.identity).is_err()
            || super::snapshot_for_identity(&second.identity).is_err()
            || now_ms() >= first.expiry
        {
            super::unverified("stack_layout_basis_changed");
        }
        let observed = self
            .host(host)
            .unwrap_or_else(|| fail("stack_layout_host_missing"));
        if super::stack_gate::host_height_advanced(
            same_anchor(host.rect, observed.rect),
            host.rect.height,
            observed.rect.height,
        )
        .is_none()
        {
            super::unverified("stack_layout_host_anchor_or_shrink");
        }
        (observed, self.current_shown(ctx, second))
    }

    fn layout_ready(
        &self,
        ctx: &Ctx,
        first: &Target,
        second: &Target,
        (mut host, deadline): (BoundWindow, Instant),
        scale: f64,
        arm_undo: bool,
    ) -> (BoundWindow, Option<(super::stack_layout::Arm, Instant)>) {
        let mut waiting_for = "stack_layout_initial_sample";
        while Instant::now() < deadline {
            let (before, current) = self.verify_layout_basis(ctx, first, second, host);
            let probe = self.probe(before, scale);
            let layout = probe.sample(&first.toast, &current, deadline, arm_undo);
            let (after, latest) = self.verify_layout_basis(ctx, first, second, before);
            host = after;
            let moved = before.rect != after.rect
                || refresh_layout(&current, &latest).unwrap_or_else(|code| fail(code));
            match resolve_stage(layout, moved) {
                StageEvidence::Ready(()) => {}
                StageEvidence::Retry(reason) => {
                    waiting_for = reason;
                    std::thread::sleep(POLL);
                    continue;
                }
                StageEvidence::Reject(code) => super::unverified(code),
            }
            if !arm_undo {
                if Instant::now() < deadline {
                    return (host, None);
                }
                break;
            }
            // 撤销是独立操作场次。悬停可以延长旧卡寿命，但不延长本场等候预算。
            let left = first.expiry.saturating_sub(now_ms()).min(5000);
            let click_deadline = Instant::now() + Duration::from_millis(left);
            let token = probe.arm(&first.toast, &latest, deadline, click_deadline);
            let (arm_host, after_arm) = self.verify_layout_basis(ctx, first, second, host);
            host = arm_host;
            let moved = after.rect != arm_host.rect
                || refresh_layout(&latest, &after_arm).unwrap_or_else(|code| fail(code));
            match resolve_stage(token, moved) {
                StageEvidence::Ready(token) if Instant::now() < deadline.min(click_deadline) => {
                    return (host, Some((token, click_deadline)))
                }
                StageEvidence::Reject(code) => super::unverified(code),
                StageEvidence::Retry(reason) => waiting_for = reason,
                StageEvidence::Ready(_) => waiting_for = "stack_arm_deadline",
            }
            std::thread::sleep(POLL);
        }
        println!("OBSERVED stage=stack_layout_timeout waiting_for={waiting_for}");
        super::unverified("stack_layout_sample_or_arm_deadline");
    }

    fn confirm_undo(
        &self,
        ctx: &mut Ctx,
        first: &Target,
        second: &Target,
        probe: &Probe<'_>,
        ((arm, deadline), layout_deadline): ((super::stack_layout::Arm, Instant), Instant),
        stages: &mut stack_undo::Stages,
    ) {
        let token = arm.token;
        let cutoff = layout_deadline.min(deadline);
        let focus_lost = self
            .focus_lost
            .as_ref()
            .unwrap_or_else(|| super::unverified("stack_focus_watch_missing"));
        let request = super::stack_draw::Request {
            token,
            caption: "双卡就绪 · 请点当前提示卡的「撤销」",
            hwnd: self.lower.hwnd,
            lower: self.lower.identity,
            lower_rect: self.lower.rect,
            host: probe.hwnd,
            host_identity: self
                .host_identity
                .unwrap_or_else(|| fail("stack_host_identity_missing")),
            host_rect: probe.host,
            scale: probe.scale,
            deadline: cutoff,
            cancelled: ctx.cancelled.clone(),
            focus_lost: focus_lost.clone(),
        };
        let cue = super::stack_invitation::open(
            token,
            || {
                request.live()
                    && probe.client_matches(arm.client)
                    && now_ms() < first.expiry
                    && ctx
                        .runtime
                        .auto_fit_toast_state_ipc()
                        .is_some_and(|state| shown_round(&second.toast, &state))
            },
            || ctx.ui.draw_stack_cue(request.clone()),
            |cue| cue.check(token),
            |generation| probe.open_after_draw(generation, cutoff, arm.client),
        )
        .unwrap_or_else(|code| super::unverified(code));
        println!("OBSERVED stage=stack_invitation_drawn generation={token}");
        println!("STAGE name=undo_click");
        stack_undo::verify(
            ctx,
            probe,
            token,
            UndoCheck {
                toast: &second.toast,
                cue: &cue,
                client: arm.client,
                old_adapted: first.adapted_snapshot,
                new_original: second.original,
                lower_identity: self.lower.identity,
                lower_rect: self.lower.rect,
                focus_lost: self
                    .focus_lost
                    .as_deref()
                    .unwrap_or_else(|| super::unverified("stack_focus_watch_missing")),
                deadline,
            },
            stages,
        );
    }

    fn require_readback(&self, target: &Target) {
        require(
            visible_rect(&target.identity) == Some(target.adapted),
            "stack_target_readback_lost",
        );
    }

    fn require_pair(&self, first: &Target, second: &Target, undo_witness_at: Option<u64>) {
        require(
            first.identity != second.identity
                && first.app_key == second.app_key
                && self
                    .observations
                    .pair_explained(first.serial, second.serial)
                && consecutive(first.toast.toast_seq, second.toast.toast_seq),
            "stack_target_or_toast_sequence",
        );
        require(
            pair_overlaps(&first.toast, &second.toast, first.expiry, undo_witness_at),
            "stack_toast_pair_not_overlapping",
        );
    }

    fn same_toast(&self, ctx: &Ctx, target: &Target) -> AutoFitToastSnapshot {
        let state = ctx
            .runtime
            .auto_fit_toast_state_ipc()
            .unwrap_or_else(|| fail("stack_toast_missing"));
        require(
            same_round(&target.toast, &state),
            "stack_toast_identity_changed",
        );
        state
    }

    fn current_shown(&self, ctx: &Ctx, target: &Target) -> AutoFitToastSnapshot {
        let state = self.same_toast(ctx, target);
        require(shown_round(&target.toast, &state), "stack_toast_not_shown");
        require(
            shown_expiry(&state) > now_ms(),
            "stack_toast_already_expired",
        );
        state
    }

    fn stable_host(
        &mut self,
        ctx: &Ctx,
        target: &Target,
        previous: Option<BoundWindow>,
        error: &'static str,
        matches: impl Fn(Rect) -> bool,
    ) -> BoundWindow {
        let deadline = Instant::now() + Duration::from_secs(4);
        let binding = previous.unwrap_or_else(|| self.bind_host(ctx, deadline));
        self.host_identity = Some(binding.identity);
        let mut stable = None;
        let mut count = 0;
        loop {
            self.require_quiet(ctx);
            self.observe_pending(ctx);
            let _ = self.current_shown(ctx, target);
            if let Some(host) = self
                .host(binding)
                .filter(|host| is_visible(host.hwnd) && matches(host.rect))
            {
                count = if stable == Some(host) { count + 1 } else { 1 };
                stable = Some(host);
                if count == STABLE_SAMPLES {
                    return host;
                }
            } else {
                count = 0;
            }
            require(Instant::now() < deadline, error);
            std::thread::sleep(POLL);
        }
    }

    fn bind_host(&self, ctx: &Ctx, deadline: Instant) -> BoundWindow {
        loop {
            self.require_quiet(ctx);
            require(Instant::now() < deadline, "stack_host_lookup_timeout");
            let binding = query_main(
                self.handle,
                deadline,
                || ctx.require_quiet(),
                |app| {
                    let hwnd = app
                        .get_webview_window(adaptive_wm::ipc::auto_fit::AUTO_FIT_TOAST_LABEL)
                        .and_then(|window| window.hwnd().ok())
                        .map_or(0, |handle| handle.0 as usize);
                    ui::owned_identity(hwnd).map(|identity| (hwnd, identity))
                },
            );
            self.require_quiet(ctx);
            if let Some((hwnd, identity)) = binding {
                let rect =
                    window_rect(&identity).unwrap_or_else(|| fail("stack_host_readback_missing"));
                require(
                    ui::owned_identity(hwnd) == Some(identity),
                    "stack_host_identity_changed",
                );
                return BoundWindow {
                    hwnd,
                    identity,
                    rect,
                };
            }
            std::thread::sleep(POLL);
        }
    }

    fn host(&self, prior: BoundWindow) -> Option<BoundWindow> {
        require(
            ui::owned_identity(prior.hwnd) == Some(prior.identity),
            "stack_host_identity_changed",
        );
        Some(BoundWindow {
            rect: window_rect(&prior.identity)?,
            ..prior
        })
    }

    fn wait_for_timed_overlap(
        &mut self,
        ctx: &Ctx,
        first: &Target,
        single: BoundWindow,
        probe: &Probe<'_>,
    ) -> AutoFitToastSnapshot {
        loop {
            self.require_quiet(ctx);
            self.observe_pending(ctx);
            let current = self.current_shown(ctx, first);
            require(
                self.host(single) == Some(single) && is_visible(single.hwnd),
                "stack_first_unstable",
            );
            let now = now_ms();
            if second_launch_due(first.toast.issued_at_ms, now, false)
                .unwrap_or_else(|code| fail(code))
            {
                let remaining = first
                    .toast
                    .issued_at_ms
                    .saturating_add(SECOND_LAUNCH_MAX_MS)
                    .saturating_sub(now);
                if probe
                    .first_is_rendered(&current, Instant::now() + Duration::from_millis(remaining))
                {
                    let latest = self.current_shown(ctx, first);
                    if !refresh_layout(&current, &latest).unwrap_or_else(|code| fail(code)) {
                        println!(
                            "OBSERVED stage=stack_overlap second_launch_after_ms={}",
                            now_ms().saturating_sub(first.toast.issued_at_ms)
                        );
                        return latest;
                    }
                }
            }
            std::thread::sleep(POLL);
        }
    }

    fn wait_for_first_presentation(
        &mut self,
        ctx: &Ctx,
        first: &Target,
        single: BoundWindow,
        probe: &Probe<'_>,
    ) -> (AutoFitToastSnapshot, FirstWitness) {
        let now = now_ms();
        second_launch_due(first.toast.issued_at_ms, now, true).unwrap_or_else(|code| fail(code));
        let remaining = first
            .toast
            .issued_at_ms
            .saturating_add(SECOND_LAUNCH_MAX_MS)
            - now;
        let deadline = Instant::now() + Duration::from_millis(remaining);
        let mut stable = StableFirst::default();
        while Instant::now() < deadline {
            self.require_quiet(ctx);
            self.observe_pending(ctx);
            self.require_first_basis(first, single);
            let current = self.current_shown(ctx, first);
            let remaining = shown_expiry(&current).saturating_sub(now_ms());
            let sample = probe.first_ready(
                &current,
                deadline.min(Instant::now() + Duration::from_millis(remaining)),
            );
            self.require_quiet(ctx);
            self.require_first_basis(first, single);
            let latest = self.current_shown(ctx, first);
            let now = now_ms();
            let matched = !refresh_layout(&current, &latest).unwrap_or_else(|code| fail(code));
            let sample = sample.filter(|(client, _)| matched && probe.client_matches(*client));
            if let Some((client, _)) = stable.observe(sample, latest.revision) {
                undo_launch_live(&latest, &latest, now, now).unwrap_or_else(|code| fail(code));
                require(Instant::now() < deadline, "stack_second_launch_window");
                println!("OBSERVED stage=stack_first_presented stable_samples={STABLE_SAMPLES} second_launch_after_ms={}", now - latest.issued_at_ms);
                return (
                    latest,
                    FirstWitness {
                        at: now,
                        client,
                        deadline,
                    },
                );
            }
            std::thread::sleep(POLL);
        }
        super::unverified("stack_first_presentation_unverified");
    }

    fn require_first_basis(&self, first: &Target, single: BoundWindow) {
        require(
            self.host(single) == Some(single) && is_visible(single.hwnd),
            "stack_first_unstable",
        );
        self.require_readback(first);
    }

    fn second_gate(
        &self,
        ctx: &Ctx,
        first: &Target,
        single: BoundWindow,
        witness: &FirstWitness,
    ) -> ui::TargetGate {
        let first_identity = first.identity;
        let first_adapted = first.adapted;
        let witnessed = first.toast.clone();
        let FirstWitness {
            at,
            client,
            deadline,
        } = *witness;
        let lower = self.lower;
        let focus_lost = self
            .focus_lost
            .clone()
            .unwrap_or_else(|| fail("stack_focus_watch_missing"));
        let cancelled = ctx.cancelled.clone();
        let runtime = ctx.runtime.clone();
        Arc::new(move || {
            if cancelled.load(Ordering::Acquire)
                || focus_lost.load(Ordering::Acquire)
                || ui::verify_baseline(lower.hwnd, lower.identity).is_err()
                || window_rect(&lower.identity) != Some(lower.rect)
            {
                return Err("stack_focus_or_identity_changed");
            }
            if !is_visible(single.hwnd)
                || ui::owned_identity(single.hwnd) != Some(single.identity)
                || window_rect(&single.identity) != Some(single.rect)
                || super::stack_draw::client_rect(single.hwnd) != Some(client)
                || visible_rect(&first_identity) != Some(first_adapted)
            {
                return Err("stack_first_unstable");
            }
            let current = runtime
                .auto_fit_toast_state_ipc()
                .ok_or("stack_toast_missing")?;
            undo_launch_live(&witnessed, &current, at, now_ms())?;
            if Instant::now() >= deadline
                || cancelled.load(Ordering::Acquire)
                || focus_lost.load(Ordering::Acquire)
                || foreground() != lower.hwnd
            {
                return Err("stack_second_launch_not_live");
            }
            Ok(())
        })
    }

    fn wait_for_return(
        &mut self,
        ctx: &Ctx,
        first: &Target,
        second: &Target,
        single: BoundWindow,
        double: BoundWindow,
    ) -> BoundWindow {
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut count = 0;
        loop {
            self.require_quiet(ctx);
            self.observe_pending(ctx);
            let expiry = shown_expiry(&self.current_shown(ctx, second));
            let host = self
                .host(double)
                .unwrap_or_else(|| fail("stack_host_readback_missing"));
            require(
                is_visible(host.hwnd)
                    && same_anchor(single.rect, host.rect)
                    && (single.rect.height..=double.rect.height).contains(&host.rect.height),
                "stack_shrink_anchor",
            );
            let now = now_ms();
            require(
                now < expiry && Instant::now() < deadline,
                "stack_shrink_window_elapsed",
            );
            require(
                now >= first.expiry || host.rect == double.rect,
                "stack_shrunk_before_first_expiry",
            );
            if returned_single(single.rect, host.rect, now, first.expiry, expiry) {
                count += 1;
                if count == STABLE_SAMPLES {
                    return host;
                }
            } else {
                count = 0;
            }
            std::thread::sleep(POLL);
        }
    }

    fn confirm_vacated_click(
        &mut self,
        ctx: &mut Ctx,
        second: &Target,
        region: Rect,
        shrunk: BoundWindow,
    ) {
        println!("STAGE name=stack_vacated_click");
        let left = shown_expiry(&self.current_shown(ctx, second))
            .checked_sub(now_ms())
            .unwrap_or_else(|| fail("stack_vacated_click_expired"));
        let deadline = Instant::now() + Duration::from_millis(left);
        let tick = wait_outside_click(
            ctx,
            self.lower.hwnd,
            self.lower.identity,
            self.lower.rect,
            shrunk.hwnd,
            shrunk.identity,
            shrunk.rect,
            region,
            Some(deadline),
        );
        // 继续等待自然到期时只能沿用获准的实际 UP，绝不重新采样。
        ctx.permit = Some((self.lower.hwnd, self.lower.identity, tick));
        self.require_quiet(ctx);
        self.observe_pending(ctx);
        require(
            self.host(shrunk) == Some(shrunk)
                && is_visible(shrunk.hwnd)
                && now_ms() < shown_expiry(&self.current_shown(ctx, second)),
            "stack_vacated_click_after_stable_surface",
        );
        self.require_quiet(ctx);
        self.observe_pending(ctx);
        require(
            ctx.ui
                .prompt(self.lower.hwnd, self.lower.identity, ui::Prompt::Wait),
            "stack_wait_prompt",
        );
        println!("OBSERVED stage=stack_vacated_click click_pair=true foreground=true");
    }

    fn wait_for_hide(&mut self, ctx: &Ctx, second: &Target, shrunk: BoundWindow) {
        let deadline = Instant::now() + Duration::from_secs(15);
        let (hidden, mut expired_seen) = loop {
            self.require_quiet(ctx);
            self.observe_pending(ctx);
            let state = self.same_toast(ctx, second);
            let expiry = shown_expiry(&state);
            require(
                matches!(
                    state.phase,
                    AutoFitToastPhase::Shown | AutoFitToastPhase::Expired
                ),
                "stack_hide_phase_changed",
            );
            let host = self
                .host(shrunk)
                .unwrap_or_else(|| fail("stack_hide_host_missing"));
            require(
                host.rect.width > 0 && host.rect.height > 0,
                "stack_hide_nonpositive_frame",
            );
            let now = now_ms();
            if now < expiry {
                require(
                    is_visible(host.hwnd)
                        && host.rect == shrunk.rect
                        && state.phase == AutoFitToastPhase::Shown,
                    "stack_late_single_unstable",
                );
            }
            if !is_visible(host.hwnd) {
                require(now >= expiry, "stack_hidden_before_natural_expiry");
                break (host, state.phase == AutoFitToastPhase::Expired);
            }
            require(
                now <= expiry.saturating_add(3000) && Instant::now() < deadline,
                "stack_hide_timeout",
            );
            std::thread::sleep(POLL);
        };
        let until = Instant::now() + Duration::from_secs(1);
        let mut samples = 0;
        loop {
            self.require_quiet(ctx);
            self.observe_pending(ctx);
            let phase = self.same_toast(ctx, second).phase;
            // 前端到期信号可以先隐藏，等后端的定时推进，但期间仍要求始终隐藏。
            require(
                phase == AutoFitToastPhase::Expired
                    || (!expired_seen && phase == AutoFitToastPhase::Shown),
                "stack_reshow_state",
            );
            expired_seen |= phase == AutoFitToastPhase::Expired;
            let host = self
                .host(hidden)
                .unwrap_or_else(|| fail("stack_hidden_host_missing"));
            require(
                hidden_positive(is_visible(host.hwnd), host.rect),
                "stack_reshow_or_nonpositive_frame",
            );
            samples += 1;
            if Instant::now() >= until {
                break;
            }
            std::thread::sleep(POLL);
        }
        require(samples >= STABLE_SAMPLES, "stack_hide_sample_missing");
        self.require_quiet(ctx);
        require(expired_seen, "stack_expired_state_missing");
        require(foreground() == self.lower.hwnd, "stack_final_foreground");
        println!("OBSERVED stage=stack_hidden frame={:?} hidden=true reshow_observed=false sample_target_ms=25 observation_ms=1000 samples={samples} foreground=true", hidden.rect);
    }
}

fn shown_expiry(state: &AutoFitToastSnapshot) -> u64 {
    state
        .expires_at_ms
        .unwrap_or_else(|| fail("stack_toast_expiry_missing"))
}
