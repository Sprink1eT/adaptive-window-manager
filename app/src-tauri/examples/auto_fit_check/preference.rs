//! #294 真实手调验收。只在主管持锁、用户配合下运行，永不放行位置写入。
//! 两次向右小移，每次开始拖动后稍停、再缓慢移动，松手等下一条提示。

use std::sync::atomic::{AtomicBool, Ordering};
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
    awaiting_end: AtomicBool,
    rejected: AtomicBool,
}

impl Guard {
    fn owned(&self, identity: &WindowIdentity) -> bool {
        self.target
            .get()
            .is_some_and(|target| target.identity == *identity && target.still_owned())
    }

    fn healthy(&self) -> bool {
        !self.rejected.load(Ordering::Acquire)
    }
}

impl AcceptanceGuard for Guard {
    fn admit(&self, event: &ObservationEvent) -> bool {
        let ok = match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key: Some(app),
                ..
            } => {
                window.generation > 0
                    && self.owned(identity)
                    && self.observed.set((*window, app.clone())).is_ok()
            }
            ObservationEvent::ManualMoveSizeEnded {
                window,
                identity,
                app_key: Some(app),
                source: GeometrySource::ManualCompleted,
                ..
            } => {
                self.owned(identity)
                    && self
                        .observed
                        .get()
                        .is_some_and(|(known, key)| known == window && key == app)
                    && self.awaiting_end.swap(false, Ordering::AcqRel)
            }
            // 旁路仍收到原始事件，其他通知无需进入运行时执行任何动作。
            ObservationEvent::GeometryChanged { .. } | ObservationEvent::Skipped { .. } => {
                return false
            }
            _ => false,
        };
        if !ok {
            self.rejected.store(true, Ordering::Release);
        }
        ok && self.healthy()
    }

    fn before_position_attempt(&self, _: AcceptanceWrite, _: &WindowIdentity) -> bool {
        self.rejected.store(true, Ordering::Release);
        false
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
        Some((
            scale_by_dpi(stored.offset_x, dpi, 96)?,
            scale_by_dpi(stored.offset_y, dpi, 96)?,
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
        require(
            self.guard.healthy() && self.owner.still_owned(),
            "ownership",
        )?;
        let snap = snapshot_for_identity(&self.owner.identity).map_err(|_| "identity")?;
        require(
            current(snap)?.visible == rect
                && snapshot_monitor_info(&snap).ok().as_ref() == Some(&self.monitor)
                && self.owner.still_owned(),
            "readback",
        )
    }

    fn wait_end(&self, previous_ms: u64) -> Check<(Rect, u64)> {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            require(
                !left.is_zero() && self.guard.healthy(),
                "timeout_or_rejected",
            )?;
            match self
                .ctx
                .events
                .recv_timeout(left)
                .map_err(|_| "manual_timeout")?
            {
                ObservationEvent::GeometryChanged {
                    window,
                    source: GeometrySource::ManualInProgress,
                    ..
                } if window == self.window => {}
                ObservationEvent::Skipped {
                    window: Some(window),
                    reason: ObservationSkipReason::DuplicateEvent,
                } if window == self.window => {}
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
                            && started_at_ms > previous_ms
                            && ended_at_ms >= started_at_ms,
                        "manual_cycle",
                    )?;
                    return Ok((rect, ended_at_ms));
                }
                _ => return Err("unexpected_event"),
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
            require(
                Instant::now() < deadline && self.guard.healthy(),
                "manual_not_saved",
            )?;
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
            // 每次只接收一个结束事件。额外手调不能顶替下一轮或覆盖本轮结果。
            self.guard.awaiting_end.store(true, Ordering::Release);
            require(
                crate::ui_thread::ui_thread().preference_step(self.owner, prompt),
                "prompt",
            )?;
            println!("READY {prompt}");
            let (after, end) = self.wait_end(previous_ms)?;
            require(
                !self.guard.awaiting_end.load(Ordering::Acquire),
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
        require(!left.is_zero() && guard.healthy(), "discovery")?;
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

fn check(ctx: &Ctx, guard: &Guard) -> Check<()> {
    require(
        !ctx.rt().is_auto_fit_dev_enabled() && depth_is(ctx, 0),
        "default_off",
    )?;
    require(ctx.enable_dev(), "enable")?;
    let mut blank = TestWindow::create_preference_target();
    let result = (|| {
        let hidden = snapshot(&blank)?;
        let owner = OwnedTarget::register(hidden.identity, blank.handle().0 as usize, 1)
            .ok_or("register")?;
        guard.target.set(owner).map_err(|_| "multiple_targets")?;
        observe(ctx, guard, &blank, owner)
    })();
    let stopped = ctx.rt().set_auto_fit_dev_enabled(false);
    let closed = blank.destroy_hosted(guard.target.get().map_or(0, |owner| owner.stamp));
    println!("CLEANUP observer={stopped} target={closed}");
    require(stopped && closed, "cleanup")?;
    result?;
    require(guard.healthy() && depth_is(ctx, 0), "write_attempt")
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
