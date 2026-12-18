//! 撤销点击送达、产品效果及前台分别取证。所有比较仅用本场靶窗。
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};
use adaptive_wm::ipc::types::UndoPhase;
use wm_win::window_snapshot::{FrameSource, WindowFrame, WindowIdentity, WindowSnapshot};

use super::stack_layout::Probe;
use super::{snapshot_for_identity, ui, Ctx};

const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy)]
pub(super) struct UndoCheck<'a> {
    pub(super) toast: &'a AutoFitToastSnapshot,
    pub(super) old_adapted: WindowSnapshot,
    pub(super) new_original: WindowSnapshot,
    pub(super) lower_identity: WindowIdentity,
    pub(super) lower_rect: wm_core::frame_geometry::Rect,
    pub(super) focus_lost: &'a AtomicBool,
    pub(super) deadline: Instant,
}

#[derive(Default)]
pub(super) struct Stages {
    button: bool,
    effect: Verdict,
    focus: bool,
}

#[derive(Default)]
enum Verdict {
    Pass,
    Fail,
    #[default]
    Unverified,
}

impl Drop for Stages {
    fn drop(&mut self) {
        let button = if self.button { "PASS" } else { "UNVERIFIED" };
        let focus = if self.focus { "PASS" } else { "UNVERIFIED" };
        let effect = match self.effect {
            Verdict::Pass => "PASS",
            Verdict::Fail => "FAIL",
            Verdict::Unverified => "UNVERIFIED",
        };
        println!("{button} stage=stack_button_delivery");
        println!("{effect} stage=stack_product_effect");
        println!("{focus} stage=stack_focus");
    }
}

pub(super) fn verify(
    ctx: &mut Ctx,
    probe: &Probe<'_>,
    token: u64,
    armed: u32,
    check: UndoCheck<'_>,
    stages: &mut Stages,
) {
    let Some(input_tick) = await_pair(ctx, probe, token, armed, check) else {
        super::unverified("stack_click_pair_missing");
    };
    stages.button = true;
    ctx.permit = Some((probe.lower, check.lower_identity, input_tick));
    verify_effect(ctx, probe, check, input_tick, stages);
}

fn verify_effect(
    ctx: &Ctx,
    probe: &Probe<'_>,
    check: UndoCheck<'_>,
    input_tick: u32,
    stages: &mut Stages,
) {
    let mut last = Effect::Unverified;
    let mut stable = 0;
    while Instant::now() < check.deadline {
        check_focus(ctx, probe, check);
        if ui::last_input_tick() != Some(input_tick) {
            super::unverified("stack_input_after_release");
        }
        last = read_effect(ctx, check);
        if let Effect::Frames(current, old) = last {
            stable = if current.all() && old.all() {
                stable + 1
            } else {
                0
            };
            if stable == 3 {
                check_focus(ctx, probe, check);
                if ui::last_input_tick() != Some(input_tick) {
                    super::unverified("stack_input_after_release");
                }
                report_effect((current, old));
                stages.effect = Verdict::Pass;
                stages.focus = true;
                return;
            }
        } else {
            stable = 0;
        }
        std::thread::sleep(POLL);
    }
    check_focus(ctx, probe, check);
    if ui::last_input_tick() != Some(input_tick) {
        super::unverified("stack_input_after_release");
    }
    stages.focus = true;
    let wrong = match last {
        Effect::Wrong => true,
        Effect::Frames(current, old) => {
            report_effect((current, old));
            !current.all() || !old.all()
        }
        Effect::Unverified => false,
    };
    if wrong {
        stages.effect = Verdict::Fail;
        super::effect_failed("stack_product_effect");
    }
    super::unverified("stack_effect_readback_incomplete");
}

fn await_pair(
    ctx: &Ctx,
    probe: &Probe<'_>,
    token: u64,
    armed: u32,
    check: UndoCheck<'_>,
) -> Option<u32> {
    let (_, _, before) = ctx.permit?;
    let allowance = check
        .deadline
        .checked_duration_since(Instant::now())?
        .as_millis() as u64;
    while Instant::now() < check.deadline {
        check_focus(ctx, probe, check);
        if let Some(receipt) = probe.receipt(token, check.deadline) {
            if receipt.invalid {
                return None;
            }
            if receipt.paired(token, allowance) {
                check_focus(ctx, probe, check);
                let tick =
                    super::failed_rules::action_boundary(before, armed, ui::last_input_tick())?;
                println!("OBSERVED stage=stack_button_pair role=current generation=2 down_ms={:.1} down_revision={} down_phase=shown up_ms={:.1}",
                    receipt.down_ms?, receipt.down_revision?, receipt.up_ms?);
                return Some(tick);
            }
        }
        std::thread::sleep(POLL);
    }
    None
}

fn check_focus(ctx: &Ctx, probe: &Probe<'_>, check: UndoCheck<'_>) {
    if ctx.cancelled.load(Ordering::Acquire)
        || check.focus_lost.load(Ordering::Acquire)
        || ui::verify_baseline(probe.lower, check.lower_identity).is_err()
        || super::receipt::window_rect(&check.lower_identity) != Some(check.lower_rect)
    {
        super::unverified("stack_focus_or_control_lost");
    }
}

#[derive(Clone, Copy)]
struct Readback {
    visible: bool,
    outer: bool,
    show_cmd: bool,
}

impl Readback {
    fn all(self) -> bool {
        self.visible && self.outer && self.show_cmd
    }

    fn measure(expected: WindowSnapshot) -> Option<Self> {
        let actual = snapshot_for_identity(&expected.identity).ok()?;
        let (WindowFrame::Current(actual_frame), WindowFrame::Current(expected_frame)) =
            (actual.frame, expected.frame)
        else {
            return None;
        };
        if actual_frame.source != FrameSource::Dwm || expected_frame.source != FrameSource::Dwm {
            return None;
        }
        Some(Self {
            visible: actual_frame.visible == expected_frame.visible,
            outer: actual_frame.outer == expected_frame.outer,
            show_cmd: actual.placement.show_cmd == expected.placement.show_cmd,
        })
    }
}

enum Effect {
    Unverified,
    Wrong,
    Frames(Readback, Readback),
}

fn read_effect(ctx: &Ctx, check: UndoCheck<'_>) -> Effect {
    let Some(toast) = ctx.runtime.auto_fit_toast_state_ipc() else {
        return Effect::Unverified;
    };
    if toast.session_id != check.toast.session_id
        || toast.toast_id != check.toast.toast_id
        || toast.toast_seq != check.toast.toast_seq
    {
        return Effect::Unverified;
    }
    if toast.phase == AutoFitToastPhase::UndoFailed {
        return Effect::Wrong;
    }
    let Ok(state) = ctx.runtime.undo_state_ipc() else {
        return Effect::Unverified;
    };
    if toast.phase != AutoFitToastPhase::Consumed || state.phase != UndoPhase::Idle {
        return Effect::Unverified;
    }
    if state.history_depth != 1 || state.failed_count != 0 || state.last_failure.is_some() {
        return Effect::Wrong;
    }
    match Readback::measure(check.new_original).zip(Readback::measure(check.old_adapted)) {
        Some((current, old)) => Effect::Frames(current, old),
        None => Effect::Unverified,
    }
}

fn report_effect((current, old): (Readback, Readback)) {
    println!(
        "OBSERVED stage=stack_readback role=current visible={} outer={} show_cmd={}",
        current.visible, current.outer, current.show_cmd
    );
    println!(
        "OBSERVED stage=stack_readback role=older visible={} outer={} show_cmd={}",
        old.visible, old.outer, old.show_cmd
    );
}
