//! #293 独立的一轮。调用方先核验 PMv2，在非 UI 线程等待结果。
//! 仅用进程内空组目录验证建组，返回脱敏终态后即销毁，不接常驻入口。
mod desktop;
mod events;

use super::{Input, SelectionHost, SelectionSession};
use crate::window_observation::{ForegroundSource, SelectionPolicy};
use desktop::{Owned, Receiver};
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
    policy: SelectionPolicy<'a>,
    source: ForegroundSource,
    hint: Owned,
    clock: Instant,
    timer: Option<(u64, u64)>,
    sampled: HWND,
}

impl SelectionHost for Host<'_> {
    fn now_ms(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    fn recheck(&mut self, member: WindowInstance) -> Target {
        self.source.recheck(member, self.policy)
    }

    fn show_count_and_escape_no_activate(&mut self, count: usize) -> bool {
        self.hint.show(&format!("已选 {count}    Esc 取消"))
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

    fn can_commit(&self) -> bool {
        self.hint.visible() && events::quiet() && unsafe { GetForegroundWindow() } == self.sampled
    }
}

type Session<'a, 'b> = SelectionSession<&'a mut Receiver, Host<'b>>;

/// 新线程独占消息队列、观察源与接收者。函数同步等待，不能在产品 UI 线程调用。
/// 任何未确认清理均返回 Cleanup。只有本线程退出后才允许调用方继续。
pub fn run_once(local_only_apps: Vec<String>) -> Result<Snapshot, Error> {
    // 即使两个调用同时到达，也不能让另一线程短暂再建一套提示和临时键。
    static ACTIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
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
        policy: SelectionPolicy {
            local_only_apps: apps,
            fullscreen_hint_guaranteed: false,
        },
        source: ForegroundSource::default(),
        hint: Owned::default(),
        clock: Instant::now(),
        timer: None,
        sampled: unsafe { GetForegroundWindow() },
    };
    let mut session = SelectionSession::new(&mut receiver, host);
    let mut groups = vec![];
    let result = drive(&mut session, &mut groups);
    let cleanup = session.shutdown(&mut groups);
    let hint_closed = session.host.hint.close();
    drop(session);
    let unhooked = hooks.close();
    let destroyed = receiver.close();
    if cleanup.receiver_retired || !unhooked || !hint_closed || !destroyed {
        return Err(Error::Cleanup);
    }
    result
}

fn drive(s: &mut Session, groups: &mut Groups) -> Result<Snapshot, Error> {
    let first = s.host.source.initial(s.host.policy);
    if !events::quiet() || unsafe { GetForegroundWindow() } != s.host.sampled {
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
    const PROBE_MS: u64 = 250;
    let mut next_probe = s.host.now_ms() + PROBE_MS;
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
        if !s.host.hint.visible() || s.backend.window.live() != Some(receiver) {
            return Err(Error::Interrupted);
        }

        // 每批先切断旧代，绝不为队列中的旧 HWND 猜测历史身份。
        for &(kind, hwnd) in &batch.lifecycle {
            if let Some(old) = s.host.source.lifecycle(kind, hwnd, 0, 0) {
                if let Some(done) = apply(s, groups, round, Input::Lost(old)) {
                    return Ok(done);
                }
            }
        }
        if s.host.now_ms() >= deadline_ms {
            if let Some(done) = apply(s, groups, round, Input::Timer { deadline_ms }) {
                return Ok(done);
            }
        }

        // 前台通知只用于唤醒。每批仅核实当前前台一次，定期复查同窗变全屏和提示中断。
        if !batch.foreground_seen() && key.is_none() && s.host.now_ms() < next_probe {
            continue;
        }
        let current = unsafe { GetForegroundWindow() };
        // 切换中可能短暂读到空句柄。没有前台事件及按键时等下次唤醒。
        if current.0.is_null() && !batch.foreground_seen() && key.is_none() {
            continue;
        }
        if !batch.coherent(current, s.host.sampled, key.map(|k| k.time)) {
            return Err(Error::Interrupted);
        }
        next_probe = s.host.now_ms() + PROBE_MS;
        let target = s.host.source.foreground_event(s.host.policy);
        for old in s.host.source.take_invalidated() {
            if let Some(done) = apply(s, groups, round, Input::Lost(old)) {
                return Ok(done);
            }
        }
        if (target.is_none() && current != s.host.sampled)
            || !events::quiet()
            || unsafe { GetForegroundWindow() } != current
        {
            return Err(Error::Interrupted);
        }
        s.host.sampled = current;
        if let Some(t) = target {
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
    fn hotkey_checks_virtual_key_and_rejects_modified_keys() {
        let enter = (usize::from(VK_RETURN.0) << 16) as isize;
        assert!(matches_key(enter, VK_RETURN.0));
        assert!(matches_key(enter | MOD_NOREPEAT.0 as isize, VK_RETURN.0));
        assert!(!matches_key(enter, VK_BACK.0));
        assert!(!matches_key(enter | MOD_ALT.0 as isize, VK_RETURN.0));
    }
}
