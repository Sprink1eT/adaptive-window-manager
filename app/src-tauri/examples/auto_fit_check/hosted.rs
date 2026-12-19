//! GitHub 托管隔离桌面验收。原始审计只在进程内读取，回执只含固定标签。

use std::sync::{mpsc::RecvTimeoutError, Arc};
use std::time::{Duration, Instant};

use adaptive_wm::runtime::production::{create_guarded_acceptance_runtime, AcceptanceWrite};
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::GeometrySource;
use wm_core::frame_geometry::{outer_for_visible, Rect};
use wm_store::ManualGeometry;
use wm_win::window_actions::{
    is_current_thread_pm_v2, snapshot_for_identity, snapshot_monitor_info,
};
use wm_win::window_observation::{ObservationEvent, ObservedWindow};
use wm_win::window_snapshot::{
    read_window_snapshot, FrameBounds, FrameSource, WindowFrame, WindowSnapshot, WindowState,
};

use crate::ffi::TestWindow;
use crate::hosted_gate::{Guard, OwnedTarget};
use crate::ui_native::contrast::Receipt;
use crate::{idle, Ctx};

type Check<T> = Result<T, &'static str>;

const POLL: Duration = Duration::from_millis(40);
const STABILITY: Duration = Duration::from_millis(800);
const OBSERVATION_TIMEOUT: Duration = Duration::from_secs(8);

struct Control {
    window: TestWindow,
    original: WindowSnapshot,
    last_input: u32,
    owner: OwnedTarget,
}

impl Control {
    fn establish() -> Check<Self> {
        let window = TestWindow::create_prompt_independent("", 25, 25, 270, 170);
        require(window.focus_hosted_control(), "focus_setup")?;
        require(
            idle::wait_real_idle(idle::REQUIRED_IDLE_MS, idle::IDLE_WAIT_TIMEOUT).satisfied,
            "input_idle",
        )?;
        let original = snapshot(&window)?;
        let last_input = idle::last_input_tick().ok_or("input_query")?;
        let owner = OwnedTarget::register(original.identity, window.handle().0 as usize, 1)
            .ok_or("target_binding")?;
        let control = Self {
            window,
            original,
            last_input,
            owner,
        };
        control.verify()?;
        Ok(control)
    }

    fn verify(&self) -> Check<()> {
        require(
            idle::last_input_tick() == Some(self.last_input),
            "input_changed",
        )?;
        let handle = self.window.handle();
        require(
            self.window.foreground_hwnd().ok() == Some(handle)
                && self.window.focus_hwnd().ok() == Some(handle),
            "focus_changed",
        )?;
        require(
            self.owner.still_owned() && snapshot(&self.window)? == self.original,
            "control_changed",
        )
    }
}

struct Case<'a> {
    ctx: &'a Ctx,
    gate: &'a Guard,
    control: Option<Control>,
    target: Option<(TestWindow, Option<OwnedTarget>)>,
    next_stamp: usize,
    contrast: bool,
    receipt: Option<Receipt>,
    observer_stopped: bool,
    windows_destroyed: bool,
}

impl Case<'_> {
    fn control(&self) -> &Control {
        self.control
            .as_ref()
            .expect("control remains live during the acceptance phases")
    }

    fn show_target(
        &mut self,
        coordinates: (i32, i32),
        guarded: bool,
        app: Option<String>,
    ) -> Check<WindowSnapshot> {
        require(self.target.is_none(), "multiple_candidates")?;
        let (x, y) = coordinates;
        self.next_stamp = self.next_stamp.checked_add(1).ok_or("target_generation")?;
        let window = if self.contrast {
            require(!guarded && app.is_none(), "contrast_read_only")?;
            TestWindow::create_contrast_target(x, y, self.next_stamp)?
        } else {
            TestWindow::create_hosted_target(x, y)
        };
        self.target = Some((window, None));
        let control = self.control();
        let last_input = control.last_input;
        let foreground = control.owner;
        let (window, binding) = self.target.as_mut().ok_or("target_binding")?;
        let hidden = snapshot(window)?;
        let owned = if self.contrast {
            window.bind_contrast(hidden.identity)
        } else {
            OwnedTarget::register(hidden.identity, window.handle().0 as usize, self.next_stamp)
        }
        .ok_or("target_binding")?;
        *binding = Some(owned);
        if guarded {
            require(
                self.gate.stage(owned, app, last_input, foreground),
                "target_binding",
            )?;
        }
        let shown = if self.contrast {
            window.show_contrast()
        } else {
            window.show_hosted(owned.stamp)
        };
        require(shown, "target_show")?;
        let visible = snapshot(window)?;
        require(
            visible.identity == hidden.identity && owned.still_owned(),
            "target_binding",
        )?;
        Ok(visible)
    }

    fn close_target(&mut self) -> Check<()> {
        // 先撤销配额并唤醒等待准入的工作线程，再退订观察、等待正在执行的写入。
        self.gate.close();
        self.observer_stopped &= self.ctx.rt().set_auto_fit_dev_enabled(false);
        if let Some((mut window, binding)) = self.target.take() {
            if self.contrast {
                self.receipt = Some(window.close_contrast(binding)?);
            } else {
                let stamp = binding.map_or(0, |owned| owned.stamp);
                self.windows_destroyed &= window.destroy_hosted(stamp);
            }
        }
        self.cleanup_result()?;
        require(self.gate.healthy(), "write_permit")
    }

    fn cleanup(&mut self) -> Check<()> {
        let target = self.close_target();
        if let Some(mut control) = self.control.take() {
            self.windows_destroyed &= control.window.destroy_hosted(control.owner.stamp);
        }
        self.cleanup_result().and(target)
    }

    fn cleanup_result(&self) -> Check<()> {
        match (self.observer_stopped, self.windows_destroyed) {
            (true, true) => Ok(()),
            (false, true) => Err("observer_shutdown"),
            (true, false) => Err("cleanup"),
            (false, false) => Err("observer_and_window_cleanup"),
        }
    }
}

impl Drop for Case<'_> {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn require(condition: bool, stage: &'static str) -> Check<()> {
    condition.then_some(()).ok_or(stage)
}

fn snapshot(window: &TestWindow) -> Check<WindowSnapshot> {
    read_window_snapshot(HWND(window.handle().0)).map_err(|_| "snapshot")
}

fn current(snapshot: WindowSnapshot) -> Check<FrameBounds> {
    match snapshot.frame {
        WindowFrame::Current(frame)
            if snapshot.state == WindowState::Normal && frame.source == FrameSource::Dwm =>
        {
            Ok(frame)
        }
        _ => Err("frame_source"),
    }
}

fn wait_bound_observation(
    ctx: &Ctx,
    control: &Control,
    baseline: WindowSnapshot,
) -> Check<(ObservedWindow, String)> {
    let deadline = Instant::now() + OBSERVATION_TIMEOUT;
    while Instant::now() < deadline {
        control.verify()?;
        match ctx.events.recv_timeout(POLL) {
            Ok(ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key,
                rect,
                ..
            }) => {
                require(identity == baseline.identity, "wrong_candidate")?;
                require(rect == Some(current(baseline)?.visible), "baseline_changed")?;
                return Ok((window, app_key.ok_or("app_identity")?.as_str().to_owned()));
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("observer_disconnected"),
        }
    }
    Err("observation_timeout")
}

fn wait_outcome(
    ctx: &Ctx,
    control: &Control,
    window: ObservedWindow,
    expected: &str,
    changed: bool,
) -> Check<()> {
    let deadline = Instant::now() + OBSERVATION_TIMEOUT;
    while Instant::now() < deadline {
        control.verify()?;
        match ctx.outcomes.recv_timeout(POLL) {
            Ok(outcome) => {
                require(outcome.serial == window.window_id.raw(), "wrong_outcome")?;
                return require(
                    outcome.changed == changed
                        && outcome.adapted == changed
                        && outcome.reason_code == expected,
                    "outcome",
                );
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("outcome_disconnected"),
        }
    }
    Err("outcome_timeout")
}

fn seed(case: &mut Case<'_>) -> Check<(ManualGeometry, Rect)> {
    let ctx = case.ctx;
    require(ctx.enable_dev(), "enable_probe")?;
    let baseline = case.show_target((60, 60), true, None)?;
    let (window, app_key) = wait_bound_observation(ctx, case.control(), baseline)?;
    wait_outcome(ctx, case.control(), window, "no_cached_geometry", false)?;
    let monitor = snapshot_monitor_info(&baseline).map_err(|_| "monitor")?;
    let record = ManualGeometry {
        app_key,
        offset_x: 100,
        offset_y: 90,
        width: 600,
        height: 440,
        dpi: monitor.dpi.ok_or("monitor_dpi")?,
        monitor_key: monitor.monitor_key,
    };
    let target = Rect {
        x: monitor.work_area.x + record.offset_x,
        y: monitor.work_area.y + record.offset_y,
        width: record.width,
        height: record.height,
    };
    case.close_target()?;
    audit(ctx, baseline, 0, 0)?;
    require(case.gate.totals() == Some((0, 0)), "native_write_count")?;
    ctx.rt()
        .put_auto_fit_manual_geometry(&record)
        .map_err(|_| "seed_store")?;
    ctx.rt().seed_auto_fit_policy_from_store();
    Ok((record, target))
}

fn stable(control: &Control, expected: WindowSnapshot) -> Check<()> {
    let deadline = Instant::now() + STABILITY;
    loop {
        control.verify()?;
        require(
            snapshot_for_identity(&expected.identity).ok() == Some(expected),
            "unstable",
        )?;
        if Instant::now() >= deadline {
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
}

fn depth_is(ctx: &Ctx, depth: u32) -> bool {
    ctx.rt()
        .undo_state_ipc()
        .is_ok_and(|state| state.history_depth == depth && state.can_undo == (depth != 0))
}

fn audit(ctx: &Ctx, target: WindowSnapshot, count: usize, restores: usize) -> Check<()> {
    let log = std::fs::read_to_string(wm_core::log_dir(ctx.guard.path()).join("adaptive-wm.log"))
        .map_err(|_| "audit_unreadable")?;
    audit_text(&log, target.identity.anonymous_log_id(), count, restores)
}

fn audit_text(log: &str, id: u64, count: usize, restores: usize) -> Check<()> {
    let expected_write = format!("window write id={id} ");
    let expected_restore = format!("window restore id={id} ");
    let mut writes = 0;
    let mut recovered = 0;
    for line in log
        .lines()
        .filter_map(|line| line.split_once("] ").map(|(_, body)| body))
    {
        if line.starts_with("window write ") {
            require(
                line.starts_with(&expected_write)
                    && line.ends_with(" outcome=succeeded reason=succeeded"),
                "unexpected_write",
            )?;
            writes += 1;
        } else if line.starts_with("window restore ") {
            require(
                line.starts_with(&expected_restore)
                    && line.ends_with(" outcome=succeeded reason=succeeded"),
                "unexpected_restore",
            )?;
            recovered += 1;
        }
        require(
            !line.starts_with("auto_fit manual_recorded "),
            "unexpected_manual_save",
        )?;
    }
    require(writes == count && recovered == restores, "write_count")
}

fn echo(
    ctx: &Ctx,
    control: &Control,
    expected_window: ObservedWindow,
    expected_rect: Rect,
) -> Check<bool> {
    let deadline = Instant::now() + STABILITY;
    let mut programmatic = false;
    while Instant::now() < deadline {
        control.verify()?;
        match ctx.events.recv_timeout(POLL) {
            Ok(ObservationEvent::GeometryChanged {
                window,
                source,
                rect,
                ..
            }) if window == expected_window && rect == Some(expected_rect) => {
                programmatic |= source == GeometrySource::Programmatic;
            }
            Ok(ObservationEvent::ManualMoveSizeEnded { .. }) => {
                return Err("unexpected_manual_end")
            }
            Ok(ObservationEvent::NewWindowAppeared { .. }) => return Err("multiple_candidates"),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("observer_disconnected"),
        }
    }
    Ok(programmatic)
}

fn exact_move(before: WindowSnapshot, moved: WindowSnapshot, expected_visible: Rect) -> bool {
    let (Ok(original), Ok(actual)) = (current(before), current(moved)) else {
        return false;
    };
    exact_frames(
        original,
        actual,
        expected_visible,
        before.placement.show_cmd,
        moved.placement.show_cmd,
    )
}

fn exact_frames(
    original: FrameBounds,
    actual: FrameBounds,
    expected_visible: Rect,
    original_show_cmd: u32,
    actual_show_cmd: u32,
) -> bool {
    outer_for_visible(expected_visible, original.margins).ok() == Some(actual.outer)
        && expected_visible == actual.visible
        && original_show_cmd == actual_show_cmd
        && original.visible != actual.visible
}

struct MoveResult {
    exact: bool,
    adapt_echo: bool,
    undo_echo: bool,
}

fn verify_default_off(case: &mut Case<'_>) -> Check<WindowSnapshot> {
    let ctx = case.ctx;
    require(
        !ctx.rt().is_auto_fit_dev_enabled() && depth_is(ctx, 0),
        "default_off",
    )?;
    let before = case.show_target((300, 225), false, None)?;
    stable(case.control(), before)?;
    case.close_target()?;
    audit(ctx, before, 0, 0)?;
    require(case.gate.totals() == Some((0, 0)), "native_write_count")?;
    require(depth_is(ctx, 0), "default_off_history")?;
    Ok(before)
}

fn exercise(
    case: &mut Case<'_>,
    record: ManualGeometry,
    expected: Rect,
    negative: bool,
) -> Check<MoveResult> {
    verify_default_off(case)?;
    let ctx = case.ctx;
    case.control().verify()?;
    require(ctx.enable_dev(), "enable_move")?;
    let before = case.show_target((320, 250), true, Some(record.app_key.clone()))?;
    let control = case.control();
    let (window, app_key) = wait_bound_observation(ctx, control, before)?;
    require(app_key == record.app_key, "app_identity")?;
    // 保留一个观察队列的采样区间，让同时存在的候选在准许写入前导致关闭。
    std::thread::sleep(POLL * 3);
    control.verify()?;
    require(
        case.gate.approve(window, AcceptanceWrite::Fit),
        "write_permit",
    )?;
    let fit = wait_outcome(ctx, control, window, "succeeded", true);
    require(case.gate.healthy(), "write_permit")?;
    fit?;
    let moved = snapshot_for_identity(&before.identity).map_err(|_| "move_readback")?;
    let adapt_echo = echo(ctx, control, window, expected)?;
    audit(ctx, before, 1, 0)?;
    require(case.gate.totals() == Some((1, 0)), "native_write_count")?;
    require(depth_is(ctx, 1), "move_history")?;

    control.verify()?;
    require(
        snapshot_for_identity(&moved.identity).ok() == Some(moved),
        "before_undo_changed",
    )?;
    require(
        case.gate.approve(window, AcceptanceWrite::Undo),
        "write_permit",
    )?;
    let undo = ctx.rt().execute_auto_fit_undo_last();
    require(case.gate.healthy(), "write_permit")?;
    undo.map_err(|_| "undo")?;
    stable(control, before)?;
    let undo_echo = echo(ctx, control, window, current(before)?.visible)?;
    case.close_target()?;
    audit(ctx, before, 2, 1)?;
    require(case.gate.healthy(), "write_permit")?;
    require(case.gate.totals() == Some((1, 1)), "native_write_count")?;
    require(depth_is(ctx, 0), "undo_history")?;
    require(
        ctx.rt().get_auto_fit_manual_geometry(&app_key) == Some(record),
        "manual_geometry",
    )?;
    // 只更改断言的期望值，真实写入、计数、焦点和清场均走同一路径。
    require(exact_move(before, moved, expected), "move_baseline")?;
    let checked = Rect {
        x: expected.x + i32::from(negative),
        ..expected
    };
    Ok(MoveResult {
        exact: exact_move(before, moved, checked),
        adapt_echo,
        undo_echo,
    })
}

fn verify_case<T>(
    contrast: bool,
    exercise_case: impl FnOnce(&mut Case<'_>) -> Check<T>,
) -> Check<T> {
    wm_win::ensure_per_monitor_v2_aware();
    require(is_current_thread_pm_v2(), "dpi_context")?;
    let (tag, permission) = if contrast {
        ("hosted-contrast", "0")
    } else {
        ("hosted", "1")
    };
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", permission);
    let gate = Arc::new(Guard::default());
    let ctx = Ctx::new_with(tag, |root| {
        create_guarded_acceptance_runtime(root, std::process::id(), gate.clone())
    });
    let result = (|| {
        require(
            !ctx.rt().is_auto_fit_dev_enabled() && depth_is(&ctx, 0),
            "default_off",
        )?;
        let mut case = Case {
            ctx: &ctx,
            gate: &gate,
            control: Some(Control::establish()?),
            target: None,
            next_stamp: 1,
            contrast,
            receipt: None,
            observer_stopped: true,
            windows_destroyed: true,
        };
        let checked = exercise_case(&mut case);
        case.cleanup()?;
        checked
    })();
    let (_, cleaned) = ctx.finish();
    match (result, cleaned) {
        (result, true) => result,
        (Err("observer_shutdown" | "observer_and_window_cleanup"), false) => {
            Err("observer_and_window_cleanup")
        }
        (_, false) => Err("cleanup"),
    }
}

fn hosted_environment() -> bool {
    std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
}

pub(super) fn run_contrast() -> i32 {
    if !hosted_environment() {
        return 2;
    }
    let result = verify_case(true, |case| {
        let outer = current(verify_default_off(case)?)?.outer;
        let receipt = case.receipt.take().ok_or("contrast_evidence")?;
        Ok((receipt, outer))
    });
    match result {
        Ok((receipt, outer)) => {
            receipt.report(outer);
            println!("VM184 contrast_audit disabled=true fit=0 undo=0 history=0");
            0
        }
        Err(stage) => {
            println!("VM184 contrast_unverified reason={stage}");
            2
        }
    }
}

pub(super) fn run(negative: bool) -> i32 {
    if !hosted_environment() {
        return 2;
    }
    match verify_case(false, |case| {
        let (record, target) = seed(case)?;
        exercise(case, record, target, negative)
    }) {
        Ok(done) => {
            let status = if done.exact { "passed" } else { "move_exact" };
            println!("VM248 {status} {} {}", done.adapt_echo, done.undo_echo);
            if done.exact {
                0
            } else {
                23
            }
        }
        Err(stage) => {
            println!("VM248 {stage} false false");
            2
        }
    }
}

// 这些纯用例仅构造快照和日志文本，不启动运行时、消息泵或窗口。
#[cfg(test)]
mod tests {
    use super::*;
    use wm_core::frame_geometry::FrameMargins;

    #[test]
    fn exact_pair_rejects_a_pixel_in_either_frame_or_changed_show_cmd() {
        let visible = Rect {
            x: 100,
            y: 100,
            width: 600,
            height: 440,
        };
        let original = Rect { x: 320, ..visible };
        let margins = FrameMargins {
            left: 8,
            top: 0,
            right: 8,
            bottom: 8,
        };
        let frame = |rect| FrameBounds {
            visible: rect,
            outer: outer_for_visible(rect, margins).unwrap(),
            margins,
            source: FrameSource::Dwm,
        };
        let before = frame(original);
        let moved = frame(visible);
        assert!(exact_frames(before, moved, visible, 1, 1));
        let offset_outer = FrameBounds {
            outer: Rect {
                x: moved.outer.x + 1,
                ..moved.outer
            },
            ..moved
        };
        assert!(!exact_frames(before, offset_outer, visible, 1, 1));
        assert!(!exact_frames(
            before,
            moved,
            Rect {
                x: visible.x + 1,
                ..visible
            },
            1,
            1
        ));
        assert!(!exact_frames(before, moved, visible, 1, 3));
    }

    #[test]
    fn audit_rejects_wrong_duplicate_or_failed_write_and_manual_save() {
        let write = "[1] window write id=17 target=(0,0,1,1) actual=(0,0,1,1) outcome=succeeded reason=succeeded";
        let restore = "[1] window restore id=17 target_state=Normal target_visible=(0,0,1,1) outcome=succeeded reason=succeeded";
        assert_eq!(
            audit_text(&format!("{write}\n{write}\n{restore}"), 17, 2, 1),
            Ok(())
        );
        assert_eq!(audit_text(write, 18, 1, 0), Err("unexpected_write"));
        assert_eq!(
            audit_text(&format!("{write}\n{write}"), 17, 1, 0),
            Err("write_count")
        );
        assert_eq!(
            audit_text(
                &write.replace("reason=succeeded", "reason=partial"),
                17,
                1,
                0
            ),
            Err("unexpected_write"),
        );
        assert_eq!(
            audit_text(
                &format!("{write}\n[2] auto_fit manual_recorded window=1 revision=2"),
                17,
                1,
                0
            ),
            Err("unexpected_manual_save"),
        );
    }
}
