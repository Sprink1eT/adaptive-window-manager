//! 会话线程独占接收者、前台源、目录和标签。只有验收入口持有靶窗许可和结束时间。
use super::{
    desktop::Owned, events, hint::Hint, matches_key, tabs::Tabs, targets::Targets, verified, Error,
    Host, Input, Receiver, SelectionHost, SelectionPolicy, Session, ACTIVE,
};
use crate::hotkey::HotkeyBackend;
use crate::selection::{
    intent::{dispatch, Access, Intent},
    SelectionSession,
};
use crate::window_observation::ForegroundSource;

use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::UI::WindowsAndMessaging::*;
use wm_core::auto_fit_policy::WindowInstance;
use wm_core::hotkey::{default_bindings, HotkeyCombo, MOD_NOREPEAT};
use wm_core::selection::{GroupError, GroupSession, Groups, Notice, Target};

/// 必须由独立的、已核验 PMv2 的验收进程调用，不读写用户设置。普通启动不调用。
pub fn run_selection_check(targets: String) -> Result<(), Error> {
    let _owner = ACTIVE.try_lock().map_err(|_| Error::Worker)?;
    let stop = Instant::now() + Duration::from_secs(100);
    std::thread::Builder::new()
        .name("selection-check".into())
        .spawn(move || run_session(Some(&targets), &[], || {}, || Instant::now() >= stop))
        .map_err(|_| Error::Worker)?
        .join()
        .unwrap_or(Err(Error::Worker))
}

/// On the application's dedicated group thread only. No target whitelist is
/// inherited from the isolated acceptance entry point.
pub fn run_groups(
    apps: &[String],
    ready: impl FnOnce(),
    stop: impl Fn() -> bool,
) -> Result<(), Error> {
    let _owner = ACTIVE.try_lock().map_err(|_| Error::Worker)?;
    run_session(None, apps, ready, stop)
}

fn run_session(
    targets: Option<&str>,
    apps: &[String],
    ready: impl FnOnce(),
    stop: impl Fn() -> bool,
) -> Result<(), Error> {
    if !crate::current_thread_dpi_awareness().is_pm_v2() {
        return Err(Error::Dpi);
    }
    let mut receiver = Receiver::create()?;
    let mut hooks = events::Hooks::install()?;
    let result = targets
        .map(Targets::bind)
        .transpose()
        .and_then(|bound| worker(&mut receiver, bound, apps, ready, stop));
    let detached = hooks.close();
    if !receiver.close() || !detached {
        Err(Error::Cleanup)
    } else {
        result
    }
}

fn chords() -> [HotkeyCombo; 3] {
    let defaults = default_bindings();
    [
        HotkeyCombo::parse_persistent("Ctrl+Alt+G").unwrap(),
        defaults["cycle_stack"],
        defaults["cycle_stack_back"],
    ]
}

fn register(keys: &mut impl HotkeyBackend, active: &mut Vec<i32>) -> bool {
    for (index, chord) in chords().iter().enumerate() {
        let id = index as i32 + 1;
        if keys
            .register(
                id,
                chord.register_modifiers(false).into(),
                chord.vk().into(),
            )
            .is_err()
        {
            return false;
        }
        active.push(id);
    }
    true
}

fn worker(
    mut receiver: &mut Receiver,
    targets: Option<Targets>,
    apps: &[String],
    ready: impl FnOnce(),
    stop: impl Fn() -> bool,
) -> Result<(), Error> {
    let mut keys = vec![];
    let mut notice = Flash::default();
    let result = if register(&mut receiver, &mut keys) {
        let host = Host {
            policy: SelectionPolicy {
                local_only_apps: apps,
                fullscreen_hint_guaranteed: false,
            },
            source: ForegroundSource::default(),
            hint: Hint::default(),
            clock: Instant::now(),
            timer: None,
            sampled: unsafe { GetForegroundWindow() },
            targets,
        };
        let mut session = SelectionSession::new(&mut *receiver, host);
        // 同一消息窗口上永久保留 1..=3，模式键从未使用的 4 开始，不回绕。
        session.next_id = 4;
        let mut groups = Groups::new();
        let result = match Tabs::new() {
            Ok(mut tabs) => {
                ready();
                let result = drive(&mut session, &mut groups, &mut notice, &mut tabs, stop);
                let cleanup = session.shutdown(&mut groups);
                if !tabs.close() || cleanup.receiver_retired {
                    Err(Error::Cleanup)
                } else {
                    result
                }
            }
            Err(err) => Err(err),
        };
        if !session.host.hint.close() {
            Err(Error::Cleanup)
        } else {
            result
        }
    } else {
        Err(Error::Rejected(Notice::PartialKeys))
    };
    let clean = unregister(&mut receiver, keys);
    if result == Err(Error::Rejected(Notice::PartialKeys)) {
        notice.show("快捷键已占用，未启用选窗")?;
        // 失败时已释放所有本次注册的键，不阻塞产品 UI。
        std::thread::sleep(Duration::from_millis(1400));
    }
    if !notice.window.close() || !clean {
        return Err(Error::Cleanup);
    }
    result
}

fn key_id(s: &Session, msg: &MSG) -> Option<i32> {
    let id = i32::try_from(msg.wParam.0).ok()?;
    if (1..=3).contains(&id) {
        let combo = chords()[(id - 1) as usize];
        let expected = (isize::from(combo.modifiers())) | ((combo.vk() as isize) << 16);
        return (msg.lParam.0 & !(MOD_NOREPEAT as isize) == expected).then_some(id);
    }
    s.held
        .iter()
        .any(|&(held, vk)| held == id && matches_key(msg.lParam.0, vk.0))
        .then_some(id)
}

fn cancel(s: &mut Session, g: &mut Groups) {
    if let Some(snapshot) = s.snapshot() {
        let _ = s.handle(snapshot.round, Input::Cancel, g);
    }
}

fn lost(
    s: &mut Session,
    g: &mut Groups,
    source: &GroupSession,
    id: WindowInstance,
) -> Result<(), Error> {
    let (out, _) = s
        .invalidate(source, id, g)
        .map_err(|_| Error::Interrupted)?;
    if out.receiver_retired {
        return Err(Error::Cleanup);
    }
    Ok(())
}

mod presentation;
use presentation::Frame;

fn drive(
    s: &mut Session,
    g: &mut Groups,
    flash: &mut Flash,
    tabs: &mut Tabs,
    stop: impl Fn() -> bool,
) -> Result<(), Error> {
    let source = g.session();
    let mut next = 0;
    let mut thread = None;
    let mut shown = None;
    let mut tracking = false;
    while !stop() {
        if s.retired.is_some() || g.retired() {
            return Err(Error::Cleanup);
        }
        let receiver = s.backend.window.live().ok_or(Error::Receiver)?;
        let wait = s
            .host
            .timer
            .map_or(40, |(_, end)| end.saturating_sub(s.host.now_ms()).min(40));
        if !events::wait(wait as u32) {
            return Err(Error::Observer);
        }
        let (batch, msg) = events::pump(receiver).ok_or(Error::Observer)?;
        if stop() {
            break;
        }
        flash.tick()?;
        let current = unsafe { GetForegroundWindow() };
        let collecting = s.snapshot().is_some();
        let key = msg.as_ref().and_then(|m| key_id(s, m));
        // Without a group or an explicit start, keep no foreground identities.
        if !collecting && g.active().is_empty() && key != Some(1) && s.host.targets.is_none() {
            if tracking {
                tabs.withdraw()?;
                shown = None;
                s.host.source = ForegroundSource::default();
                tracking = false;
            }
            if s.host.sampled != current {
                thread = None;
            }
            s.host.sampled = current;
            continue;
        }
        tracking = true;
        let route = if batch.ambiguous_key {
            Err(Error::Interrupted)
        } else {
            batch.route(
                current,
                s.host.sampled,
                msg.as_ref().map(|m| m.time),
                |h| s.host.source.tracks(h),
                // 验收时授权域外均排除，不能为判定历史排除项读取别的用户窗口。
                |h, tid| match &s.host.targets {
                    Some(t) => !t.contains(h),
                    None => ForegroundSource::excluded_surface(h, tid),
                },
            )
        };
        for &(kind, h, _) in &batch.lifecycle {
            if let Some(t) = &mut s.host.targets {
                t.revoke(h);
            }
            if let Some(id) = s.host.source.lifecycle(kind, h, 0, 0) {
                lost(s, g, &source, id)?;
            }
        }
        // 先于任何可能跳过同步的短路。消息时间不能证明与后续前台仍属同一次展示。
        let authorized = s.host.targets.as_ref().is_none_or(|t| t.contains(current));
        if route.is_err() || !authorized {
            tabs.withdraw()?;
            shown = None;
        } else if batch.foreground_seen() {
            tabs.discard_input()?;
        }
        if let Some((round, deadline_ms)) = s.host.timer {
            if !s.host.hint.visible() || route.is_err() {
                cancel(s, g);
            } else if s.host.now_ms() >= deadline_ms {
                let _ = s.handle(round, Input::Timer { deadline_ms }, g);
            }
        }
        if s.retired.is_some() {
            return Err(Error::Cleanup);
        }

        if route.is_ok()
            && !batch.foreground_seen()
            && msg.is_none()
            && batch.pointer.is_empty()
            && !tabs.due()
            && batch.lifecycle.is_empty()
            && next > s.host.now_ms()
        {
            continue;
        }
        next = s.host.now_ms() + 180;
        if route.is_err() {
            cancel(s, g);
            s.host.sampled = current;
            thread = None;
            continue;
        }
        thread = batch.last_thread().or(thread);
        let Ok(sample) = s.host.sample(current, thread) else {
            tabs.withdraw()?;
            shown = None;
            cancel(s, g);
            continue;
        };
        for old in s.host.source.take_invalidated() {
            lost(s, g, &source, old)?;
        }
        let stable = || (unsafe { GetForegroundWindow() }) == current;
        if !events::quiet(|h| h == current || batch.includes(h) || s.host.source.tracks(h))
            || !stable()
        {
            tabs.withdraw()?;
            shown = None;
            cancel(s, g);
            continue;
        }
        s.host.sampled = current;
        let fullscreen = matches!(sample, Some(Target::FullscreenBlocked));
        let foreground = if fullscreen {
            // 真全屏不能显示提示，仍允许已存在组通过切换键退出全屏成员。
            s.host.group_foreground(current)
        } else {
            verified(sample)
        };
        if let Some(snapshot) = s.snapshot() {
            for t in super::foreground_targets(route.unwrap(), sample) {
                let out = s.handle(snapshot.round, Input::Foreground(t), g);
                if batch.foreground_seen() {
                    flash.reason(out.update.notice)?;
                }
            }
        }
        // Enter 的最终回读与建组同一次提交。其它输入先按本次回读纠正当前项。
        if !matches!(key,Some(id) if s.held.iter().any(|&(k,v)|k==id && v==windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN))
        {
            g.observe_foreground(foreground)
                .map_err(|_| Error::Interrupted)?;
        }
        let frame = Frame {
            shown,
            current: foreground,
            changed: batch.foreground_seen(),
            stable: events::quiet(|h| h == current || s.host.source.tracks(h)) && stable(),
            hidden: fullscreen || !authorized,
        };
        if frame.hide() {
            tabs.withdraw()?;
            shown = None;
        } else if !frame.accept() {
            tabs.discard_input()?;
        }
        if !frame.stable {
            cancel(s, g);
            continue;
        }
        let intent = if msg.is_none() && frame.accept() {
            tabs.input(&batch.pointer, g)?
        } else {
            None
        };
        match key {
            Some(1) if !collecting && s.snapshot().is_none() => {
                let out = s.start(sample.unwrap_or(Target::Unknown), g);
                flash.reason(out.update.notice)?;
                if s.snapshot().is_some()
                    && !matches!(s.host.commit_foreground(),crate::selection::Commit::Stable(Some(id)) if Some(id)==foreground)
                {
                    cancel(s, g);
                }
            }
            Some(direction @ (2 | 3)) => {
                if let Some(action) = foreground.and_then(|id| Intent::cycle(g, id, direction == 3))
                {
                    perform(s, g, action)?;
                }
            }
            Some(id) if id > 3 => {
                if let Some(r) = s.snapshot() {
                    let out = s.handle(r.round, Input::Hotkey(id), g);
                    flash.reason(out.update.notice)?;
                }
            }
            None => {
                if let Some(intent) = intent {
                    perform(s, g, intent)?;
                }
            }
            _ => {}
        }
        for old in s.host.source.take_invalidated() {
            lost(s, g, &source, old)?;
        }
        if s.retired.is_some() || g.retired() {
            return Err(Error::Cleanup);
        }
        if !frame.hide() {
            if stable() && events::quiet(|h| h == current || s.host.source.tracks(h)) {
                tabs.sync(g, &mut s.host)?;
                shown = foreground;
            }
            if !stable() || !events::quiet(|h| h == current || s.host.source.tracks(h)) {
                tabs.withdraw()?;
                shown = None;
            }
        }
        for old in s.host.source.take_invalidated() {
            lost(s, g, &source, old)?;
        }
    }
    Ok(())
}

fn perform(s: &mut Session, g: &mut Groups, action: Intent) -> Result<(), Error> {
    match dispatch(g, action, &mut s.host) {
        Err(GroupError::VersionExhausted) => Err(Error::Interrupted),
        _ => Ok(()),
    }
}

impl Host<'_> {
    fn group_foreground(
        &mut self,
        hwnd: windows::Win32::Foundation::HWND,
    ) -> Option<WindowInstance> {
        if self.targets.as_ref().is_some_and(|t| !t.contains(hwnd)) {
            return None;
        }
        let policy = SelectionPolicy {
            fullscreen_hint_guaranteed: true,
            ..self.policy
        };
        let id = verified(self.source.sample_at(hwnd, None, policy).ok()?)?;
        let identity = self.source.identity_for(id)?;
        self.targets
            .as_ref()
            .is_none_or(|t| t.accepts(identity))
            .then_some(id)
    }
}
impl Access for Host<'_> {
    fn check(&mut self, id: WindowInstance) -> Target {
        let mut result = self.recheck(id);
        if result == Target::FullscreenBlocked {
            let policy = SelectionPolicy {
                fullscreen_hint_guaranteed: true,
                ..self.policy
            };
            result = self.source.recheck(id, policy);
        }
        if self
            .targets
            .as_ref()
            .is_some_and(|t| !t.contains(self.sampled))
            || !events::quiet(|h| self.source.tracks(h))
            || unsafe { GetForegroundWindow() } != self.sampled
        {
            return Target::Unknown;
        }
        result
    }
    fn focus_and_read(&mut self, id: WindowInstance) -> Option<Option<WindowInstance>> {
        let identity = self.source.identity_for(id)?;
        if verified(Some(self.check(id))) != Some(id)
            || self.targets.as_ref().is_some_and(|t| !t.accepts(identity))
        {
            return None;
        }
        // 只有显式意图走到这里。系统可拒绝前台请求，绝不模拟输入或强制夺焦点。
        let _ = unsafe { SetForegroundWindow(identity.hwnd()) };
        let hwnd = unsafe { GetForegroundWindow() };
        let actual = self.group_foreground(hwnd);
        let read = if events::continuous(|h| self.source.tracks(h) || h == identity.hwnd())
            && unsafe { GetForegroundWindow() } == hwnd
        {
            actual
        } else {
            None
        };
        Some(read)
    }
}

#[derive(Default)]
struct Flash {
    window: Owned,
    until: Option<Instant>,
}
impl Flash {
    fn reason(&mut self, reason: Option<Notice>) -> Result<(), Error> {
        let Some(reason) = reason else { return Ok(()) };
        self.show(match reason {
            Notice::Full => "已达到组数上限",
            Notice::Owned => "已在其他组",
            Notice::PartialKeys => "选择按键已被占用",
            Notice::HintFailed => "无法持续显示选择提示",
            Notice::Elevated => "窗口权限不足",
            Notice::FullscreenBlocked => "全屏时无法显示提示",
            Notice::Unknown => "无法核实窗口身份",
            _ => "无法选择这个窗口",
        })
    }
    fn show(&mut self, text: &str) -> Result<(), Error> {
        if !self.window.close() {
            return Err(Error::Cleanup);
        }
        let msg: Vec<_> = text.encode_utf16().chain([0]).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                PCWSTR(msg.as_ptr()),
                WS_POPUP | WS_BORDER | WINDOW_STYLE(0x201),
                32,
                32,
                320,
                48,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|_| Error::Receiver)?;
        self.window = Owned::bind(hwnd)?;
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE,
            )
        }
        .map_err(|_| Error::Receiver)?;
        self.until = Some(Instant::now() + Duration::from_millis(1400));
        Ok(())
    }
    fn tick(&mut self) -> Result<(), Error> {
        if self.until.is_some_and(|t| Instant::now() >= t) {
            if !self.window.close() {
                return Err(Error::Cleanup);
            }
            self.until = None;
        }
        Ok(())
    }
}

fn unregister(receiver: &mut impl HotkeyBackend, keys: Vec<i32>) -> bool {
    let mut clean = true;
    for id in keys {
        clean &= receiver.unregister(id).is_ok();
    }
    clean
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        fail: i32,
        active: Vec<i32>,
        released: Vec<i32>,
    }
    impl HotkeyBackend for Fake {
        fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
            assert_eq!(modifiers, 0x4003);
            assert_eq!(vk, [0x47, 0xbe, 0xbc][id as usize - 1]);
            if id == self.fail {
                return Err(1409);
            }
            self.active.push(id);
            Ok(())
        }
        fn unregister(&mut self, id: i32) -> Result<(), u32> {
            self.released.push(id);
            if id == 1 {
                return Err(5);
            }
            Ok(())
        }
    }
    #[test]
    fn registration_conflict_releases_only_successes_and_continues_after_failure() {
        for fail in 1..=4 {
            let mut fake = Fake {
                fail,
                ..Fake::default()
            };
            let mut keys = vec![];
            assert_eq!(register(&mut fake, &mut keys), fail == 4);
            assert_eq!(fake.active, (1..fail).collect::<Vec<_>>());
            assert_eq!(unregister(&mut fake, keys), fail == 1);
            assert_eq!(fake.released, fake.active);
        }
    }
}
