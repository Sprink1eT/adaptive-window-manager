//! #293 单轮验证与跨轮常驻共用同一线程资源和身份复核，均仅显式启用。
mod resident;
mod tabs;
mod targets;
pub use resident::{run_groups, run_selection_check, GroupCommand, GroupControl};
mod desktop;
mod events;
mod hint;
pub use hint::preview_hint;

use super::{Input, SelectionHost, SelectionSession};
use crate::window_observation::{ForegroundSource, SelectionPolicy};
use desktop::Receiver;
use hint::Hint;
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use wm_core::auto_fit_policy::WindowInstance;
use wm_core::selection::{Groups, Notice, Phase, Snapshot, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Worker,
    Dpi,
    Receiver,
    Observer,
    Rejected(Notice),
    Interrupted,
    Cleanup,
}

struct Host<'a> {
    permission: &'a dyn Fn() -> Option<u64>,
    epoch: Option<u64>,
    policy: SelectionPolicy<'a>,
    source: ForegroundSource,
    hint: Hint,
    clock: Instant,
    timer: Option<(u64, u64)>,
    sampled: HWND,
    targets: Option<targets::Targets>,
}

impl Host<'_> {
    fn allowed(&self) -> bool {
        self.epoch.is_some() && self.epoch == (self.permission)()
    }

    fn pump_batch<T>(&mut self, pump: impl FnOnce() -> T) -> (T, bool) {
        // 最后一次 PeekMessage 后仍可能入队旧输入。只能在泵前换代，
        // 泵后只复核；中途恢复时下一轮仍须丢弃跨代的第一批消息。
        let epoch = (self.permission)();
        let previous = std::mem::replace(&mut self.epoch, epoch);
        let batch = pump();
        (batch, self.allowed() && previous == epoch)
    }

    fn sample(&mut self, h: HWND, thread: Option<u32>) -> Result<Option<Target>, ()> {
        if self.targets.as_ref().is_some_and(|t| !t.contains(h)) {
            return Ok(Some(Target::Excluded));
        }
        let sample = self.source.sample_at(h, thread, self.policy)?;
        if let (Some(id), Some(targets)) = (verified(sample), &self.targets) {
            if !self
                .source
                .identity_for(id)
                .is_some_and(|id| targets.accepts(id))
            {
                return Err(());
            }
        }
        Ok(sample)
    }
}
impl SelectionHost for Host<'_> {
    fn now_ms(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    fn recheck(&mut self, member: WindowInstance) -> Target {
        if self.targets.as_ref().is_some_and(|t| {
            !self
                .source
                .identity_for(member)
                .is_some_and(|id| t.accepts(id))
        }) {
            return Target::Unknown;
        }
        self.source.recheck(member, self.policy)
    }

    fn show_count_and_escape_no_activate(&mut self, count: usize) -> bool {
        if !self.allowed() {
            return false;
        }
        let before = unsafe { GetForegroundWindow() };
        self.hint.show(count, || {
            if before != self.sampled {
                return None;
            }
            hint::near_first(self.source.tracked_identity(self.sampled)?)
        }) && self.hint.visible()
            && unsafe { GetForegroundWindow() } == before
    }

    fn release_hint(&mut self) {
        self.hint.close();
    }

    fn arm_timer(&mut self, round: u64, deadline_ms: u64) -> bool {
        // 消息等待只用这一份期限。替换后没有已排队的 WM_TIMER 或跨轮回调。
        self.timer = Some((round, deadline_ms));
        true
    }

    fn stop_timer(&mut self) {
        self.timer = None;
    }

    fn commit_foreground(&mut self) -> super::Commit {
        let Ok(sample) = self.sample(self.sampled, None) else {
            return super::Commit::Interrupted;
        };
        if self.hint.visible()
            && events::quiet(|h| h == self.sampled || self.source.tracks(h))
            && unsafe { GetForegroundWindow() } == self.sampled
            && !matches!(sample, Some(Target::FullscreenBlocked))
            && self.allowed()
        {
            super::Commit::Stable(verified(sample))
        } else {
            super::Commit::Interrupted
        }
    }
}

fn verified(target: Option<Target>) -> Option<WindowInstance> {
    match target {
        Some(Target::Ordinary(id) | Target::Protected(id)) => Some(id),
        _ => None,
    }
}

type Session<'a, 'b> = SelectionSession<&'a mut Receiver, Host<'b>>;

static ACTIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 新线程独占消息队列、观察源与接收者。函数同步等待，不能在产品 UI 线程调用。
/// 任何未确认清理均返回 Cleanup。只有本线程退出后才允许调用方继续。
pub fn run_once(local_only_apps: Vec<String>) -> Result<Snapshot, Error> {
    // 即使两个调用同时到达，也不能让另一线程短暂再建一套提示和临时键。
    let _owner = ACTIVE.try_lock().map_err(|_| Error::Worker)?;
    std::thread::Builder::new()
        .name("selection".into())
        .spawn(move || worker(&local_only_apps))
        .map_err(|_| Error::Worker)?
        .join()
        .unwrap_or(Err(Error::Worker))
}

fn worker(apps: &[String]) -> Result<Snapshot, Error> {
    if !crate::current_thread_dpi_awareness().is_pm_v2() {
        return Err(Error::Dpi);
    }
    let mut receiver = Receiver::create()?;
    let mut hooks = match events::Hooks::install() {
        Ok(hooks) => hooks,
        Err(error) => {
            return Err(if receiver.close() {
                error
            } else {
                Error::Cleanup
            })
        }
    };
    let host = Host {
        permission: &|| Some(0),
        epoch: Some(0),
        policy: SelectionPolicy {
            local_only_apps: apps,
            fullscreen_hint_guaranteed: false,
        },
        source: ForegroundSource::default(),
        hint: Hint::default(),
        clock: Instant::now(),
        timer: None,
        sampled: unsafe { GetForegroundWindow() },
        targets: None,
    };
    let mut session = SelectionSession::new(&mut receiver, host);
    let mut groups = Groups::new();
    let result = drive(&mut session, &mut groups);
    let cleanup = session.shutdown(&mut groups);
    let hint_closed = session.host.hint.close();
    drop(session);
    let unhooked = hooks.close();
    let destroyed = receiver.close();
    terminal(
        result,
        cleanup.update.changed,
        !cleanup.receiver_retired && unhooked && hint_closed && destroyed,
    )
}

fn terminal(
    result: Result<Snapshot, Error>,
    cancelled: Option<Snapshot>,
    clean: bool,
) -> Result<Snapshot, Error> {
    if !clean {
        return Err(Error::Cleanup);
    }
    match (result, cancelled) {
        (Err(Error::Interrupted), Some(snapshot)) if snapshot.phase == Phase::Cancelled => {
            Ok(snapshot)
        }
        _ => result,
    }
}

fn drive(s: &mut Session, groups: &mut Groups) -> Result<Snapshot, Error> {
    let source = groups.session();
    let first = s
        .host
        .source
        .sample_at(s.host.sampled, None, s.host.policy)
        .map_err(|_| Error::Interrupted)?
        .unwrap_or(Target::Unknown);
    if !events::quiet(|h| h == s.host.sampled) || unsafe { GetForegroundWindow() } != s.host.sampled
    {
        return Err(Error::Interrupted);
    }
    let started = s.start(first, groups);
    if let Some(reason) = started.update.notice {
        return Err(Error::Rejected(reason));
    }
    let initial = started.update.changed.ok_or(Error::Interrupted)?;
    if initial.phase != Phase::Collecting {
        return Ok(initial);
    }
    // 独立验证工具只跑一轮，成功前始终是空目录，不应产生已有组的变化。
    let lost = |s: &mut Session, groups: &mut Groups, old| match s.invalidate(&source, old, groups)
    {
        Ok((outcome, None)) => Ok(outcome
            .update
            .changed
            .filter(|snap| snap.phase != Phase::Collecting)),
        _ => Err(Error::Interrupted),
    };
    const PROBE_MS: u64 = 250;
    let mut next_probe = s.host.now_ms() + PROBE_MS;
    let mut foreground_thread = None;
    loop {
        let (round, deadline_ms) = s.host.timer.ok_or(Error::Interrupted)?;
        let wait_ms = deadline_ms.saturating_sub(s.host.now_ms()).min(64) as u32;
        let Some(receiver) = s.backend.window.live() else {
            return Err(Error::Interrupted);
        };
        if !events::wait(wait_ms) {
            return Err(Error::Interrupted);
        }
        let (batch, key) = events::pump(receiver).ok_or(Error::Interrupted)?;
        if batch.ambiguous_key
            || !s.host.hint.visible()
            || s.backend.window.live() != Some(receiver)
        {
            return Err(Error::Interrupted);
        }

        let current = unsafe { GetForegroundWindow() };
        let sample = batch.foreground_seen()
            || key.is_some()
            || (s.host.now_ms() >= next_probe && !current.0.is_null());
        // 先核实历史排除项及按键顺序，尚不提交前台变化。
        let departed = sample
            && batch.route(
                current,
                s.host.sampled,
                key.map(|k| k.time),
                |h| s.host.source.tracks(h),
                ForegroundSource::excluded_surface,
            )?;
        for &(kind, hwnd, _) in &batch.lifecycle {
            if let Some(old) = s.host.source.lifecycle(kind, hwnd, 0, 0) {
                if let Some(done) = lost(s, groups, old)? {
                    return Ok(done);
                }
            }
        }
        if s.host.now_ms() >= deadline_ms {
            if let Some(done) = apply(s, groups, round, Input::Timer { deadline_ms }) {
                return Ok(done);
            }
        }

        if !sample {
            continue;
        }
        next_probe = s.host.now_ms() + PROBE_MS;
        // 首次探测可能暂不可读。没有新前台时，按键和定时复查仍受上一条通知约束。
        foreground_thread = batch.last_thread().or(foreground_thread);
        let target = s
            .host
            .source
            .sample_at(current, foreground_thread, s.host.policy)
            .map_err(|_| Error::Interrupted)?;
        for old in s.host.source.take_invalidated() {
            if let Some(done) = lost(s, groups, old)? {
                return Ok(done);
            }
        }
        if (target.is_none() && current != s.host.sampled)
            || !events::quiet(|h| h == current || batch.includes(h) || s.host.source.tracks(h))
            || unsafe { GetForegroundWindow() } != current
        {
            return Err(Error::Interrupted);
        }
        s.host.sampled = current;
        for t in foreground_targets(departed, target) {
            if let Some(done) = apply(s, groups, round, Input::Foreground(t)) {
                return Ok(done);
            }
        }

        if let Some(msg) = key {
            let id = i32::try_from(msg.wParam.0).map_err(|_| Error::Interrupted)?;
            if !s
                .held
                .iter()
                .any(|&(held, vk)| held == id && matches_key(msg.lParam.0, vk.0))
            {
                return Err(Error::Interrupted);
            }
            if let Some(done) = apply(s, groups, round, Input::Hotkey(id)) {
                return Ok(done);
            }
        }
    }
}

fn foreground_targets(departed: bool, current: Option<Target>) -> impl Iterator<Item = Target> {
    departed
        .then_some(Target::Excluded)
        .into_iter()
        .chain(current)
}

fn matches_key(value: isize, vk: u16) -> bool {
    // MOD_NOREPEAT 只是注册标记，不能把携带 Alt、Ctrl 或 Shift 的消息当模式键。
    use windows::Win32::UI::Input::KeyboardAndMouse::MOD_NOREPEAT;
    value & !(MOD_NOREPEAT.0 as isize) == (usize::from(vk) << 16) as isize
}

fn apply(s: &mut Session, groups: &mut Groups, round: u64, input: Input) -> Option<Snapshot> {
    s.handle(round, input, groups)
        .update
        .changed
        .filter(|snap| snap.phase != Phase::Collecting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_NOREPEAT, VK_BACK, VK_RETURN};

    #[test]
    fn review_interrupted_round_returns_shutdown_snapshot_only_after_verified_cleanup() {
        let cancelled = Snapshot {
            round: 1,
            version: 2,
            count: 0,
            phase: Phase::Cancelled,
        };
        let interrupted = Err(Error::Interrupted);
        assert_eq!(terminal(interrupted, None, true), interrupted);
        assert_eq!(
            terminal(interrupted, Some(cancelled), false),
            Err(Error::Cleanup)
        );
        assert_eq!(terminal(interrupted, Some(cancelled), true), Ok(cancelled));
    }

    fn host_with_permission(permission: &dyn Fn() -> Option<u64>) -> Host<'_> {
        Host {
            permission,
            epoch: permission(),
            policy: SelectionPolicy {
                local_only_apps: &[],
                fullscreen_hint_guaranteed: false,
            },
            source: ForegroundSource::default(),
            hint: Hint::default(),
            clock: Instant::now(),
            timer: None,
            sampled: HWND::default(),
            targets: None,
        }
    }

    #[test]
    fn queued_after_the_last_peek_during_pause_cannot_replay_on_resume() {
        for initial in [Some(0), None] {
            let epoch = std::cell::Cell::new(initial);
            let permission = || epoch.get();
            let mut host = host_with_permission(&permission);
            let mut queued = None;
            let empty = host.pump_batch(|| {
                let drained = queued.take();
                epoch.set(None);
                queued = Some("paused");
                epoch.set(Some(1));
                drained
            });
            assert_eq!(empty, (None, false));
            assert_eq!(host.pump_batch(|| queued.take()), (Some("paused"), false));
            assert_eq!(host.pump_batch(|| Some("fresh")), (Some("fresh"), true));
        }
    }

    #[test]
    fn pause_during_sampling_and_fast_resume_reject_the_old_batch() {
        let epoch = std::cell::Cell::new(Some(0));
        let permission = || epoch.get();
        let mut host = host_with_permission(&permission);
        assert!(host.pump_batch(|| ()).1);
        epoch.set(None);
        assert!(!host.allowed());
        epoch.set(Some(1));
        assert!(!host.allowed());
        assert!(!host.pump_batch(|| ()).1);
        assert!(host.pump_batch(|| ()).1);
        epoch.set(None);
        assert!(!host.pump_batch(|| ()).1);
        assert!(!host.pump_batch(|| ()).1);
        epoch.set(Some(2));
        assert!(!host.pump_batch(|| ()).1);
        assert!(host.pump_batch(|| ()).1);
    }

    #[test]
    fn hotkey_checks_virtual_key_and_rejects_modified_keys() {
        let enter = (usize::from(VK_RETURN.0) << 16) as isize;
        assert!(matches_key(enter, VK_RETURN.0));
        assert!(matches_key(enter | MOD_NOREPEAT.0 as isize, VK_RETURN.0));
        assert!(!matches_key(enter, VK_BACK.0));
        assert!(!matches_key(enter | MOD_ALT.0 as isize, VK_RETURN.0));
    }
}
