//! GitHub 托管隔离桌面验收。原始审计只在进程内读取，回执只含固定标签。

use std::sync::{mpsc::RecvTimeoutError, Arc};
use std::time::{Duration, Instant};

use adaptive_wm::runtime::production::{create_guarded_acceptance_runtime, AcceptanceWrite};
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::GeometrySource;
use wm_core::frame_geometry::{outer_for_visible, Rect};

use wm_win::window_actions::{
    is_current_thread_pm_v2, snapshot_for_identity, snapshot_monitor_info,
};
use wm_win::window_observation::{ObservationEvent, ObservedWindow};
use wm_win::window_snapshot::{
    read_window_snapshot, FrameBounds, FrameSource, WindowFrame, WindowSnapshot, WindowState,
};

use crate::ffi::TestWindow;
use crate::hosted_gate::{Guard, OwnedTarget};
use crate::{idle, Ctx};

type Check<T> = Result<T, &'static str>;

const POLL: Duration = Duration::from_millis(40);
const STABILITY: Duration = Duration::from_millis(800);
const OBSERVATION_TIMEOUT: Duration = Duration::from_secs(8);

use crate::click_open_diag::focused_foreground_control;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdout, Command, Stdio};
use wm_core::auto_fit_policy::DisplayState;
use wm_core::layout::first_placement::{
    is_strict_bidirectional_improvement, prepare_monitor_placement, select_first_placement,
    ExistingWindowSnapshot, FirstPlacementDecision,
};

// 生产枚举会忽略本进程。窗口由同一程序的隔离子进程持有，运行时只观察该 PID。
// 句柄只经私有管道传给父进程。测试进程退出或管道断开时由窗口所有者负责清退。
fn own_windows() -> Check<()> {
    wm_win::ensure_per_monitor_v2_aware();
    require(is_current_thread_pm_v2(), "dpi_context")?;
    let mut control = TestWindow::create_prompt_independent("", 30, 30, 480, 390);
    require(control.focus_hosted_control(), "focus_setup")?;
    let mut target = None;
    println!("{}", control.handle().0 as usize);
    std::io::stdout().flush().map_err(|_| "cleanup")?;
    for line in std::io::stdin().lock().lines() {
        let result = match line.map_err(|_| "cleanup")?.as_str() {
            "create" if target.is_none() => {
                let w = TestWindow::create_hosted_target(275, 95);
                let h = w.handle().0 as usize;
                target = Some(w);
                h
            }
            "show" => usize::from(target.as_ref().ok_or("target_binding")?.show_hosted(2)),
            "close" => usize::from(target.take().ok_or("target_binding")?.destroy_hosted(2)),
            "end" if target.is_none() => {
                require(control.destroy_hosted(1), "cleanup")?;
                return Ok(());
            }
            _ => return Err("target_binding"),
        };
        println!("{result}");
        std::io::stdout().flush().map_err(|_| "cleanup")?;
    }
    Err("cleanup")
}

struct Pair {
    child: Child,
    output: BufReader<ChildStdout>,
}
impl Drop for Pair {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.wait();
    }
}
impl Pair {
    fn spawn() -> Check<Self> {
        let mut child = Command::new(std::env::current_exe().map_err(|_| "target_binding")?)
            .args(["--auto", "--hosted"])
            .env("AWM356_WINDOWS", "1")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "target_binding")?;
        let output = BufReader::new(child.stdout.take().ok_or("target_binding")?);
        Ok(Self { child, output })
    }
    fn send(&mut self, cmd: &str) -> Check<()> {
        writeln!(self.child.stdin.as_mut().ok_or("cleanup")?, "{cmd}").map_err(|_| "cleanup")
    }
    fn read(&mut self) -> Check<usize> {
        let mut response = String::new();
        self.output
            .read_line(&mut response)
            .map_err(|_| "target_binding")?;
        response.trim().parse().map_err(|_| "target_binding")
    }
    fn owner(&mut self, stamp: usize) -> Check<(OwnedTarget, WindowSnapshot, usize)> {
        let raw = self.read()?;
        #[link(name = "user32")]
        extern "system" {
            fn GetWindowThreadProcessId(hwnd: *mut std::ffi::c_void, pid: *mut u32) -> u32;
        }
        let mut pid = 0;
        let hwnd = HWND(raw as *mut std::ffi::c_void);
        require(
            raw != 0
                && unsafe { GetWindowThreadProcessId(hwnd.0, &mut pid) } != 0
                && pid == self.child.id(),
            "target_binding",
        )?;
        let snap = read_window_snapshot(hwnd).map_err(|_| "snapshot")?;
        let owner = OwnedTarget::register(snap.identity, raw, stamp).ok_or("target_binding")?;
        require(owner.still_owned(), "target_binding")?;
        Ok((owner, snap, raw))
    }
    fn close(&mut self) -> Check<()> {
        self.send("close")?;
        require(self.read()? == 1, "cleanup")
    }
}

struct Control {
    raw: usize,
    original: WindowSnapshot,
    last_input: u32,
    owner: OwnedTarget,
}
impl Control {
    fn verify(&self) -> Check<()> {
        require(
            idle::last_input_tick() == Some(self.last_input),
            "input_changed",
        )?;
        require(
            focused_foreground_control(self.raw as *mut std::ffi::c_void),
            "focus_changed",
        )?;
        require(
            self.owner.still_owned()
                && snapshot_for_identity(&self.original.identity).ok() == Some(self.original),
            "control_changed",
        )
    }
}

fn open(pair: &mut Pair, control: &Control, gate: Option<&Guard>) -> Check<WindowSnapshot> {
    control.verify()?;
    pair.send("create")?;
    let (owner, hidden, _) = pair.owner(2)?;
    if let Some(g) = gate {
        require(
            g.stage(owner, None, control.last_input, control.owner),
            "target_binding",
        )?;
    }
    pair.send("show")?;
    require(pair.read()? == 1 && owner.still_owned(), "target_show")?;
    let visible = snapshot_for_identity(&hidden.identity).map_err(|_| "baseline_changed")?;
    require(visible.identity == hidden.identity, "target_binding")?;
    Ok(visible)
}
fn require(condition: bool, stage: &'static str) -> Check<()> {
    condition.then_some(()).ok_or(stage)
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

fn exercise(
    pair: &mut Pair,
    ctx: &Ctx,
    gate: &Guard,
    control: &Control,
    negative: bool,
) -> Check<MoveResult> {
    require(
        !ctx.rt().is_auto_fit_dev_enabled()
            && !ctx.rt().is_first_placement_enabled()
            && depth_is(ctx, 0),
        "default_off",
    )?;
    let native = open(pair, control, None)?;
    stable(control, native)?;
    pair.close()?;
    audit(ctx, native, 0, 0)?;
    require(
        gate.totals() == Some((0, 0)) && depth_is(ctx, 0),
        "default_off_history",
    )?;
    let monitor = snapshot_monitor_info(&control.original).map_err(|_| "monitor")?;
    let work = monitor.work_area;
    let original = current(control.original)?.visible;
    let incoming = current(native)?.visible;
    let prepared = prepare_monitor_placement(
        work,
        &[ExistingWindowSnapshot {
            id: 1,
            frame: original,
            display_state: DisplayState::Normal,
        }],
    )
    .map_err(|_| "monitor")?;
    let FirstPlacementDecision::MoveTo(expected) = select_first_placement(&prepared, incoming)
    else {
        return Err("move_baseline");
    };
    require(
        is_strict_bidirectional_improvement(work, original, incoming, expected),
        "move_baseline",
    )?;
    require(
        ctx.enable_dev() && ctx.rt().set_first_placement_enabled(true),
        "enable_move",
    )?;
    let before = open(pair, control, Some(gate))?;
    require(current(before)?.visible == incoming, "baseline_changed")?;
    let (window, app_key) = wait_bound_observation(ctx, control, before)?;
    require(
        ctx.rt().get_auto_fit_manual_geometry(&app_key).is_none(),
        "manual_geometry",
    )?;
    control.verify()?;
    require(gate.approve(window, AcceptanceWrite::Fit), "write_permit")?;
    wait_outcome(ctx, control, window, "succeeded", true)?;
    require(gate.healthy(), "write_permit")?;
    let moved = snapshot_for_identity(&before.identity).map_err(|_| "move_readback")?;
    let adapt_echo = echo(ctx, control, window, expected)?;
    audit(ctx, before, 1, 0)?;
    require(gate.totals() == Some((1, 0)), "native_write_count")?;
    require(depth_is(ctx, 1), "move_history")?;
    control.verify()?;
    require(
        snapshot_for_identity(&moved.identity).ok() == Some(moved),
        "before_undo_changed",
    )?;
    require(gate.approve(window, AcceptanceWrite::Undo), "write_permit")?;
    ctx.rt().execute_auto_fit_undo_last().map_err(|_| "undo")?;
    stable(control, before)?;
    let undo_echo = echo(ctx, control, window, incoming)?;
    require(
        gate.healthy() && gate.totals() == Some((1, 1)),
        "native_write_count",
    )?;
    require(depth_is(ctx, 0), "undo_history")?;
    require(
        ctx.rt().get_auto_fit_manual_geometry(&app_key).is_none(),
        "manual_geometry",
    )?;
    gate.close();
    require(
        ctx.rt().set_auto_fit_dev_enabled(false),
        "observer_shutdown",
    )?;
    pair.close()?;
    audit(ctx, before, 2, 1)?;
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

fn verify(negative: bool) -> Check<MoveResult> {
    wm_win::ensure_per_monitor_v2_aware();
    require(is_current_thread_pm_v2(), "dpi_context")?;
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    let mut pair = Pair::spawn()?;
    let (owner, original, raw) = pair.owner(1)?;
    require(
        idle::wait_real_idle(idle::REQUIRED_IDLE_MS, idle::IDLE_WAIT_TIMEOUT).satisfied,
        "input_idle",
    )?;
    let control = Control {
        owner,
        original,
        raw,
        last_input: idle::last_input_tick().ok_or("input_query")?,
    };
    control.verify()?;
    let gate = Arc::new(Guard::default());
    let ctx = Ctx::new_with("hosted", |root| {
        create_guarded_acceptance_runtime(root, pair.child.id(), gate.clone())
    });
    let result = exercise(&mut pair, &ctx, &gate, &control, negative);
    gate.close();
    let (_, cleaned) = ctx.finish();
    require(cleaned, "cleanup")?;
    if result.is_ok() {
        pair.send("end")?;
        require(pair.child.wait().is_ok_and(|s| s.success()), "cleanup")?;
    }
    result
}
pub(super) fn run(negative: bool) -> i32 {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
    {
        return 2;
    }
    if std::env::var("AWM356_WINDOWS").as_deref() == Ok("1") {
        return if own_windows().is_ok() { 0 } else { 2 };
    }
    match verify(negative) {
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
