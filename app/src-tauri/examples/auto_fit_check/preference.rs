//! #294 真实手调验收。只在主管持锁、用户配合下运行，永不放行位置写入。
//! 两次向右小移，每次开始拖动后稍停、再缓慢移动，松手等下一条提示。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use adaptive_wm::runtime::production::{
    create_guarded_acceptance_runtime, AcceptanceGuard, AcceptanceWrite,
};
use wm_core::auto_fit_policy::{DisplayState, GeometrySource};
use wm_core::frame_geometry::Rect;
use wm_core::manual_preference::{PreferenceTolerance, WeakPreference};
use wm_core::monitor_geometry::{absolute_to_stored, rect_fully_inside, scale_by_dpi};
use wm_store::ManualGeometry;
use wm_win::monitor::MonitorInfo;
use wm_win::window_actions::{
    is_current_thread_pm_v2, snapshot_for_identity, snapshot_monitor_info,
};
use wm_win::window_observation::{AppKey, ObservationEvent, ObservationSkipReason, ObservedWindow};
use wm_win::window_snapshot::WindowIdentity;

use crate::ffi::TestWindow;
use crate::hosted::{current, depth_is, require, snapshot};
use crate::hosted_gate::OwnedTarget;
use crate::{idle, Ctx};

#[path = "preference_notice.rs"]
mod notice;
use notice::Notice;

type Check<T> = Result<T, &'static str>;

// 仅为人工操作保留余量，非产品参数。单位为 96 DPI 下的逻辑像素。
const TOLERANCE: PreferenceTolerance = PreferenceTolerance {
    size: 0,
    position: 32,
};
const WAIT: Duration = Duration::from_secs(35);
const SETUP: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Guard {
    target: OnceLock<OwnedTarget>,
    observed: OnceLock<(ObservedWindow, AppKey)>,
    hidden_create: OnceLock<ObservedWindow>,
    after_ms: AtomicU64,
    failure: OnceLock<&'static str>,
}

impl Guard {
    fn owned(&self, identity: &WindowIdentity) -> bool {
        self.target
            .get()
            .is_some_and(|target| target.identity == *identity && target.still_owned())
    }

    fn arm(&self, previous_ms: u64, prompt_ms: u64) -> u64 {
        let after = previous_ms.max(prompt_ms);
        self.after_ms.store(after, Ordering::Release);
        after
    }

    fn take_cycle(&self, start_ms: u64) -> bool {
        // 0 表示本轮未开放或已用尽。开始通知可能在提示绘制前发出、绘制后才送达。
        let after = self.after_ms.swap(0, Ordering::AcqRel);
        after != 0 && start_ms > after
    }

    fn reject(&self, reason: &'static str) -> bool {
        let _ = self.failure.set(reason);
        false
    }

    fn status(&self) -> Check<()> {
        self.failure.get().map_or(Ok(()), |&reason| Err(reason))
    }
}

impl AcceptanceGuard for Guard {
    fn confirm_other(&self, input: &wm_win::window_observation::AcceptanceInput<'_>) -> bool {
        let known = self.observed.get().map(|(window, _)| *window);
        let target = self.target.get().filter(|owner| owner.still_owned());
        let relation = target.and_then(|owner| (input.is_target)(&owner.identity, known));
        self.check_input(input, relation, known.is_some())
    }

    fn admit(&self, event: &ObservationEvent) -> bool {
        let target = self.observed.get().map(|(known, _)| *known);
        match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key: Some(app),
                ..
            } => {
                if window.generation == 0
                    || !self.owned(identity)
                    || self
                        .hidden_create
                        .get()
                        .is_some_and(|initial| initial != window)
                {
                    return self.reject("identity");
                }
                if self.observed.set((*window, app.clone())).is_err() {
                    return self.reject("extra_candidate");
                }
            }
            ObservationEvent::ManualMoveSizeEnded {
                window,
                identity,
                app_key: Some(app),
                source: GeometrySource::ManualCompleted,
                started_at_ms,
                ..
            } => {
                if !self.owned(identity)
                    || !self
                        .observed
                        .get()
                        .is_some_and(|(known, key)| known == window && key == app)
                {
                    return self.reject("other_manual_activity");
                }
                if !self.take_cycle(*started_at_ms) {
                    return self.reject("manual_cycle");
                }
            }
            ObservationEvent::GeometryChanged { window, source, .. } => {
                return self.observe_notice(target, Some(*window), Notice::Geometry(*source))
            }
            ObservationEvent::Skipped { window, reason } => {
                return self.observe_notice(target, *window, Notice::Skipped(*reason))
            }
            ObservationEvent::WindowDestroyed { window } => {
                return self.observe_notice(target, Some(*window), Notice::Destroyed)
            }
            ObservationEvent::NewWindowAppeared { .. } => {
                return self.reject("unexpected_candidate")
            }
            ObservationEvent::ManualMoveSizeEnded { .. } => {
                return self.reject("manual_incomplete")
            }
        }
        self.status().is_ok()
    }

    fn before_position_attempt(&self, _: AcceptanceWrite, _: &WindowIdentity) -> bool {
        self.reject("write_attempt")
    }
}

#[derive(Clone, Copy)]
enum Round {
    First,
    Second,
}

fn check_round(
    round: Round,
    before: Rect,
    after: Rect,
    area: Rect,
    dpi: i32,
    actual: Option<WeakPreference>,
) -> Check<()> {
    let position = |rect| {
        let stored = absolute_to_stored(rect, area, dpi)?;
        // 与手调样本相同，分量分别取整时贴边偏移可能多出一个逻辑像素。
        let scale = |v| scale_by_dpi(v, dpi, 96);
        let width = scale(rect.width)?;
        let height = scale(rect.height)?;
        if width <= 0 || height <= 0 {
            return None;
        }
        Some((
            scale(stored.offset_x)?.min(scale(area.width)?.checked_sub(width)?),
            scale(stored.offset_y)?.min(scale(area.height)?.checked_sub(height)?),
        ))
    };
    let (old_x, old_y) = position(before).ok_or("baseline")?;
    let (x, y) = position(after).ok_or("end")?;
    require(
        rect_fully_inside(before, area)
            && rect_fully_inside(after, area)
            && (before.width, before.height) == (after.width, after.height)
            && x > old_x
            && x.abs_diff(old_x) <= TOLERANCE.position
            && y.abs_diff(old_y) <= TOLERANCE.position,
        "expected_small_move_right",
    )?;
    match round {
        Round::First => require(actual.is_none(), "premature_preference"),
        Round::Second => require(
            actual == Some(WeakPreference::Position { x, y }),
            "position_mismatch",
        ),
    }
}

struct Target<'a> {
    ctx: &'a Ctx,
    guard: &'a Guard,
    owner: OwnedTarget,
    window: ObservedWindow,
    key: AppKey,
    monitor: MonitorInfo,
}

impl Target<'_> {
    fn verify(&self, rect: Rect) -> Check<()> {
        self.guard.status()?;
        require(self.owner.still_owned(), "ownership")?;
        let snap = snapshot_for_identity(&self.owner.identity).map_err(|_| "identity")?;
        require(
            current(snap)?.visible == rect
                && snapshot_monitor_info(&snap).ok().as_ref() == Some(&self.monitor)
                && self.owner.still_owned(),
            "readback",
        )
    }

    fn wait_end(&self, after_ms: u64) -> Check<(Rect, u64)> {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            self.guard.status()?;
            require(!left.is_zero(), "manual_timeout")?;
            // 其他窗口只发 START 时审计通道没有通知，短等后复查锁存结果。
            let event = match self
                .ctx
                .events
                .recv_timeout(left.min(Duration::from_millis(100)))
            {
                Ok(event) => event,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Err("manual_timeout"),
            };
            match event {
                // Guard 先于旁路执行。此处只等待 END，避免两处分类互相覆盖。
                ObservationEvent::GeometryChanged { .. }
                | ObservationEvent::Skipped { .. }
                | ObservationEvent::WindowDestroyed { .. } => {}
                ObservationEvent::ManualMoveSizeEnded {
                    window,
                    identity,
                    app_key: Some(key),
                    source: GeometrySource::ManualCompleted,
                    rect: Some(rect),
                    work_area: Some(area),
                    display_state: DisplayState::Normal,
                    started_at_ms,
                    ended_at_ms,
                    ..
                } => {
                    require(
                        window == self.window
                            && identity == self.owner.identity
                            && key == self.key
                            && area == self.monitor.work_area
                            && started_at_ms > after_ms
                            && ended_at_ms >= started_at_ms,
                        "manual_cycle",
                    )?;
                    return Ok((rect, ended_at_ms));
                }
                ObservationEvent::NewWindowAppeared { .. } => return Err("extra_candidate"),
                ObservationEvent::ManualMoveSizeEnded { .. } => return Err("manual_incomplete"),
            }
        }
    }

    fn wait_processed(&self, rect: Rect, dpi: i32) -> Check<()> {
        let stored = absolute_to_stored(rect, self.monitor.work_area, dpi).ok_or("offset")?;
        let expected = ManualGeometry {
            app_key: self.key.as_str().to_owned(),
            monitor_key: self.monitor.monitor_key.clone(),
            offset_x: stored.offset_x,
            offset_y: stored.offset_y,
            width: rect.width,
            height: rect.height,
            dpi,
        };
        let deadline = Instant::now() + SETUP;
        while self
            .ctx
            .rt()
            .get_auto_fit_manual_geometry(self.key.as_str())
            .as_ref()
            != Some(&expected)
        {
            self.guard.status()?;
            require(Instant::now() < deadline, "manual_not_saved")?;
            std::thread::sleep(Duration::from_millis(20));
        }
        // 观察旁路早于入队，几何快照早于 sample.finish。已开状态下幂等调用只等
        // 同一生命周期锁，不切换代次。等写入该新几何的分发结束后才能断言首轮为空。
        require(
            self.ctx.rt().is_auto_fit_dev_enabled() && self.ctx.enable_dev(),
            "dispatch",
        )?;
        self.verify(rect)
    }

    fn exercise(&self, mut before: Rect) -> Check<()> {
        let dpi = self.monitor.dpi.ok_or("dpi")?;
        self.verify(before)?;
        let session = self
            .ctx
            .rt()
            .start_manual_preferences(self.window, TOLERANCE)
            .ok_or("session")?;
        let mut previous_ms = 0;
        for round in [Round::First, Round::Second] {
            let prompt = match round {
                Round::First => "1/2 请按住本窗标题栏，缓慢向右拖约 15 像素。松手后等 2/2 提示。",
                Round::Second => {
                    "2/2 请再次按住本窗标题栏，缓慢向右拖约 15 像素。松手后等待自动关闭。"
                }
            };
            require(
                crate::ui_thread::ui_thread().preference_step(self.owner, prompt),
                "prompt",
            )?;
            // 建窗线程同步重绘返回后才按 WinEvent 同源时钟放行，拒绝同一刻度。
            let after_ms = self.guard.arm(previous_ms, idle::tick_ms());
            println!("READY {prompt}");
            let (after, end) = self.wait_end(after_ms)?;
            require(
                self.guard.after_ms.load(Ordering::Acquire) == 0,
                "missing_cycle",
            )?;
            self.wait_processed(after, dpi)?;
            check_round(
                round,
                before,
                after,
                self.monitor.work_area,
                dpi,
                session.take(),
            )?;
            require(session.take().is_none(), "repeated_result")?;
            match round {
                Round::First => println!("FIRST manual_completed preference=none"),
                Round::Second => {
                    println!("SECOND manual_completed preference=position matched=true")
                }
            }
            before = after;
            previous_ms = end;
        }
        drop(session);
        Ok(())
    }
}

fn observe(ctx: &Ctx, guard: &Guard, blank: &TestWindow, owner: OwnedTarget) -> Check<()> {
    require(
        blank.show_hosted(owner.stamp) && owner.still_owned(),
        "show",
    )?;
    let baseline = snapshot(blank)?;
    require(
        owner.identity == baseline.identity && owner.still_owned(),
        "binding",
    )?;
    blank.verify_clickable_hit_test().map_err(|_| "caption")?;
    let visible = current(baseline)?.visible;
    let monitor = snapshot_monitor_info(&baseline).map_err(|_| "monitor")?;
    require(
        rect_fully_inside(visible, monitor.work_area),
        "outside_work_area",
    )?;
    let deadline = Instant::now() + SETUP;
    let (window, key) = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        guard.status()?;
        require(!left.is_zero(), "discovery")?;
        match ctx
            .events
            .recv_timeout(left)
            .map_err(|_| "discovery_timeout")?
        {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key: Some(key),
                rect,
                ..
            } if owner.identity == identity && rect == Some(visible) => break (window, key),
            ObservationEvent::Skipped { .. } => {}
            _ => return Err("unexpected_candidate"),
        }
    };
    let outcome = ctx
        .outcomes
        .recv_timeout(SETUP)
        .map_err(|_| "outcome_timeout")?;
    require(
        outcome.serial == window.window_id.raw()
            && !outcome.changed
            && !outcome.adapted
            && outcome.reason_code == "no_cached_geometry"
            && ctx
                .rt()
                .get_auto_fit_manual_geometry(key.as_str())
                .is_none(),
        "empty_baseline",
    )?;
    Target {
        ctx,
        guard,
        owner,
        window,
        key,
        monitor,
    }
    .exercise(visible)
}

fn prepare_ui() -> Check<Arc<crate::ui_thread::TargetUiThread>> {
    let ui = crate::ui_thread::ui_thread();
    let mut blank = TestWindow::create_preference_target(ui.clone(), "");
    let owner = snapshot(&blank)
        .ok()
        .and_then(|s| OwnedTarget::register(s.identity, blank.handle().0 as usize, 1));
    let closed = blank.destroy_hosted(owner.map_or(0, |o| o.stamp));
    println!("CLEANUP warmup={closed}");
    require(closed, "warmup_cleanup")?;
    Ok(ui)
}

fn check(ctx: &Ctx, guard: &Guard) -> Check<()> {
    require(
        !ctx.rt().is_auto_fit_dev_enabled() && depth_is(ctx, 0),
        "default_off",
    )?;
    let ui = notice::start_observer(prepare_ui, || ctx.enable_dev())?;
    let mut blank = TestWindow::create_preference_target(ui, "请等 1/2 提示后再拖动。");
    let result = (|| {
        let hidden = snapshot(&blank)?;
        let owner = OwnedTarget::register(hidden.identity, blank.handle().0 as usize, 2)
            .ok_or("register")?;
        guard.target.set(owner).map_err(|_| "multiple_targets")?;
        observe(ctx, guard, &blank, owner)
    })();
    // 停观察会同步等待观察线程退出。随后才销毁靶窗，不给目标销毁通知开例外。
    let stopped = ctx.rt().set_auto_fit_dev_enabled(false);
    let closed = blank.destroy_hosted(guard.target.get().map_or(0, |owner| owner.stamp));
    println!("CLEANUP observer={stopped} target={closed}");
    require(stopped && closed, "cleanup")?;
    result?;
    require(depth_is(ctx, 0), "write_attempt")
}

fn verify() -> Check<()> {
    wm_win::ensure_per_monitor_v2_aware();
    require(is_current_thread_pm_v2(), "dpi_context")?;
    require(
        idle::wait_real_idle(idle::REQUIRED_IDLE_MS, idle::IDLE_WAIT_TIMEOUT).satisfied,
        "idle",
    )?;
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    let guard = Arc::new(Guard::default());
    let ctx = Ctx::new_with("preference", |root| {
        create_guarded_acceptance_runtime(root, std::process::id(), guard.clone())
    });
    let result = check(&ctx, &guard);
    let (_, cleaned) = ctx.finish();
    println!("CLEANUP temp={cleaned}");
    // 停观察并完成清理后再读首因，末轮之后到达的拒绝也不能漏掉。
    guard.status()?;
    require(cleaned, "temp_cleanup")?;
    result
}

pub(super) fn run() -> i32 {
    match verify() {
        Ok(()) => {
            println!("PASS manual_preference position_only writes=0");
            0
        }
        Err(stage) => {
            println!("UNVERIFIED manual_preference stage={stage}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const AREA: Rect = Rect {
        x: -2000,
        y: 100,
        width: 1800,
        height: 1200,
    };
    const START: Rect = Rect {
        x: -1850,
        y: 250,
        width: 600,
        height: 450,
    };
    const FIRST: Rect = Rect { x: -1820, ..START };
    const SECOND: Rect = Rect { x: -1790, ..START };
    const EXPECTED: WeakPreference = WeakPreference::Position { x: 140, y: 100 };

    #[test]
    fn start_must_follow_prompt_and_previous_end() {
        for (previous, prompt) in [(0, 100), (120, 160), (170, 160)] {
            let guard = Guard::default();
            let accepts = |start: u64| {
                guard.arm(previous, prompt);
                guard.take_cycle(start)
            };
            assert!(!guard.take_cycle(prompt + 1));
            assert!(!accepts(prompt - 1));
            assert!(!accepts(prompt));
            assert!(!accepts(previous));
            assert!(accepts(previous.max(prompt) + 1));
            assert!(!guard.take_cycle(previous.max(prompt) + 2));
        }
    }

    #[test]
    fn high_dpi_rounding_keeps_right_and_bottom_edges_inside() {
        let area = Rect {
            width: 992,
            height: 992,
            ..AREA
        };
        let after = Rect {
            x: area.x + 490,
            y: area.y + 490,
            width: 502,
            height: 502,
        };
        let before = Rect {
            x: after.x - 15,
            ..after
        };
        let matches = |x, y| {
            check_round(
                Round::Second,
                before,
                after,
                area,
                144,
                Some(WeakPreference::Position { x, y }),
            )
            .is_ok()
        };
        assert!(matches(326, 326));
        assert!(!matches(327, 326));
        assert!(!matches(326, 327));
        assert!(!matches(327, 327));
    }

    #[test]
    fn first_cannot_publish_and_second_must_match_its_own_logical_position() {
        assert!(check_round(Round::First, START, FIRST, AREA, 144, None).is_ok());
        assert!(check_round(Round::First, START, FIRST, AREA, 144, Some(EXPECTED)).is_err());
        assert!(check_round(Round::Second, FIRST, SECOND, AREA, 144, Some(EXPECTED)).is_ok());
        for wrong in [
            None,
            Some(WeakPreference::Position { x: 120, y: 100 }),
            Some(WeakPreference::Position { x: 140, y: 101 }),
            Some(WeakPreference::Size {
                width: 140,
                height: 100,
            }),
        ] {
            assert!(check_round(Round::Second, FIRST, SECOND, AREA, 144, wrong).is_err());
        }
    }

    #[test]
    fn reject_resize_reversal_noop_outside_area_and_over_tolerance() {
        for after in [
            Rect {
                width: 610,
                ..SECOND
            },
            START,
            FIRST,
            Rect { x: -400, ..SECOND },
            Rect {
                x: FIRST.x + 49,
                ..SECOND
            },
        ] {
            assert!(check_round(Round::First, FIRST, after, AREA, 144, None).is_err());
        }
    }
}
