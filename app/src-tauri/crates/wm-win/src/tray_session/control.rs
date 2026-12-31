//! 单个本地请求槽。系统消息只负责唤醒，不携带动作、地址或确认结果。
pub(crate) mod exceptions;
pub(crate) mod groups;
mod home;
#[cfg(any(windows, test))]
mod hotkeys;
pub(crate) mod login;
#[cfg(any(windows, test))]
pub(crate) mod undo;
use super::{Mode, Reader};
use groups::GroupState;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc, Arc, Mutex,
};

#[derive(Clone, Default)]
pub(crate) struct Route(Arc<Mutex<Option<Binding>>>);

struct Binding {
    generation: Arc<AtomicU64>,
    connected: Arc<AtomicBool>,
    wake: Box<dyn Fn() -> bool + Send>,
    slot: Option<Request>,
    home_failed: bool,
    reading: Arc<AtomicBool>,
    login: login::Revisions,
    groups: Option<(GroupState, u32)>,
    #[cfg(any(windows, test))]
    hotkeys: Option<hotkeys::Snapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Login(bool, u32),
    Check,
    Pause,
    Resume,
    Grant,
    Remember,
    ForgetGrant,
    Revoke,
    #[cfg(any(windows, test))]
    Undo {
        page: usize,
    },
    ExceptionActions,
    Exceptions,
    Exclusions,
    Rules,
    Groups {
        enabled: bool,
        revision: u32,
    },
    #[cfg(any(windows, test))]
    Hotkeys {
        bindings: crate::smart_tray::keys::Profile,
        revision: u32,
    },
}

impl Action {
    pub fn needs_confirmation(self) -> bool {
        matches!(self, Self::Resume | Self::Grant | Self::Remember)
    }

    pub fn changes_scope(self) -> bool {
        matches!(
            self,
            Self::Pause | Self::Grant | Self::Revoke | Self::Remember | Self::ForgetGrant
        )
    }
}

impl Mode {
    fn global(self, enable: bool) -> Option<Action> {
        match (self, enable) {
            (Self::Paused, _) => None,
            (Self::Global, false) => Some(Action::Revoke),
            (Self::Global, true) | (_, false) => Some(Action::Check),
            (_, true) => Some(Action::Grant),
        }
    }

    fn action(self, pause: bool) -> Option<Action> {
        match (self, pause) {
            (Self::Global | Self::Listed, true) => Some(Action::Pause),
            (Self::Paused, false) => Some(Action::Resume),
            (Self::Manual | Self::Disabled, _) => None,
            _ => Some(Action::Check),
        }
    }
}

pub(crate) struct Request {
    pub action: Action,
    before: Mode,
    // 仅由原生确认框写入。paused 本身不区分全局与列表。
    pub confirmed_scope: Option<bool>,
    pub generation: u64,
    live: Arc<AtomicBool>,
    busy: Busy,
    connected: Arc<AtomicBool>,
    #[cfg(any(windows, test))]
    undo: Option<undo::Intent>,
    login: Option<login::Ticket>,
    reply: Reply,
}

enum Reply {
    Outcome(mpsc::Sender<&'static str>),
    Actions(mpsc::Sender<exceptions::ExceptionActions>),
}

struct Busy(Arc<AtomicBool>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Request {
    #[cfg(windows)]
    pub fn page(&self) -> Arc<AtomicBool> {
        self.live.clone()
    }

    pub fn valid(&self, generation: u64, mode: Mode, busy: bool) -> Result<(), &'static str> {
        self.current(generation)?;
        if busy || self.before != mode {
            return Err("conflict");
        }
        Ok(())
    }

    // 引擎串行执行，写库期间只有外部代次、页面和连接的存活状态会变化。
    pub fn current(&self, generation: u64) -> Result<(), &'static str> {
        if !self.live.load(Ordering::Acquire) || !self.connected.load(Ordering::Acquire) {
            Err("unavailable")
        } else if self.generation != generation {
            Err("conflict")
        } else {
            Ok(())
        }
    }

    pub fn scope_matches(&self, broad: bool) -> bool {
        match self.action {
            Action::Resume => self.confirmed_scope == Some(broad),
            Action::Remember => self.confirmed_scope == Some(broad),
            Action::Grant => !broad && self.confirmed_scope == Some(false),
            Action::ForgetGrant | Action::Revoke | Action::Exceptions => broad,
            _ => true,
        }
    }

    // 单独持有守卫，发送前消耗它。丢弃整笔请求也会释放，且绝无第二次清位。
    fn release(self) -> Reply {
        drop(self.busy);
        self.reply
    }

    pub fn finish(self, outcome: &'static str) {
        // 读请求被拒绝时断开发送端，宿主只回报不可核实。
        if let Reply::Outcome(reply) = self.release() {
            let _ = reply.send(outcome);
        }
    }
}

impl Route {
    pub fn attach(&self, generation: Arc<AtomicU64>, wake: impl Fn() -> bool + Send + 'static) {
        self.0.lock().unwrap().replace(Binding {
            generation,
            wake: Box::new(wake),
            connected: Arc::new(AtomicBool::new(true)),
            slot: None,
            home_failed: false,
            reading: Arc::default(),
            login: login::Revisions::default(),
            groups: Some((GroupState::Off, 1)),
            #[cfg(any(windows, test))]
            hotkeys: Some(hotkeys::Snapshot::default()),
        });
    }

    pub fn take(&self) -> Option<Request> {
        self.0.lock().ok()?.as_mut()?.slot.take()
    }

    pub fn disconnect(&self) {
        if let Some(binding) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() {
            binding.connected.store(false, Ordering::Release);
        }
    }
}

impl Reader {
    /// 在 IPC 入口捆绑定单和代次，只把等待回执交给后台任务。
    pub fn request_pause(
        &self,
        paused: bool,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |mode| mode.action(paused))
    }

    pub fn request_memory(
        &self,
        enable: bool,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |mode| match (enable, mode) {
            (true, Mode::Paused) => None,
            (true, _) => Some(Action::Remember),
            (false, Mode::Paused | Mode::Global) => Some(Action::ForgetGrant),
            _ => None,
        })
    }

    pub fn request_global(
        &self,
        enabled: bool,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |mode| mode.global(enabled))
    }

    pub fn request_rules(
        &self,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |_| Some(Action::Rules))
    }

    pub fn request_exclusions(
        &self,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |_| Some(Action::Exclusions))
    }

    pub fn request_exceptions(
        &self,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |mode| {
            (mode == Mode::Global).then_some(Action::Exceptions)
        })
    }

    fn request(
        &self,
        live: Arc<AtomicBool>,
        decide: impl FnOnce(Mode) -> Option<Action>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.submit(live, decide, Reply::Outcome)
    }

    fn submit<T>(
        &self,
        live: Arc<AtomicBool>,
        decide: impl FnOnce(Mode) -> Option<Action>,
        wrap: impl FnOnce(mpsc::Sender<T>) -> Reply,
    ) -> Result<mpsc::Receiver<T>, &'static str> {
        let (reply, result) = mpsc::channel();
        let mut route = self.route.0.lock().map_err(|_| "unavailable")?;
        let binding = route.as_mut().ok_or("unavailable")?;
        if self.busy.load(Ordering::Acquire) {
            return Err("conflict");
        }
        let generation = binding.generation.load(Ordering::Acquire);
        let (before, remembered) = self
            .mode
            .lock()
            .ok()
            .and_then(|m| *m)
            .ok_or("unavailable")?;
        if !live.load(Ordering::Acquire)
            || (remembered && !matches!(before, Mode::Global | Mode::Paused))
        {
            return Err("unavailable");
        }
        let action = decide(before).ok_or("conflict")?;
        if (remembered && matches!(action, Action::Remember | Action::Revoke | Action::Grant))
            || (!remembered && action == Action::ForgetGrant)
        {
            return Err("conflict");
        }
        // 只读核对最多一笔，不能占用授权或暂停的锁。尚未取走的读取让位给新操作。
        let busy = if action == Action::ExceptionActions {
            if binding.reading.load(Ordering::Acquire) {
                return Err("conflict");
            }
            binding.reading.clone()
        } else {
            self.busy.clone()
        };
        #[cfg(any(windows, test))]
        let undo = if matches!(action, Action::Undo { .. }) {
            Some(self.undo_intent()?)
        } else {
            None
        };
        // 唤醒是异步投递。接收方拿到同一把锁后才能取出请求。
        if !(binding.wake)() {
            return Err("unavailable");
        }
        let login = binding.login.claim(action, &live, generation)?;
        busy.store(true, Ordering::Release);
        binding.slot = Some(Request {
            action,
            login,
            before,
            confirmed_scope: None,
            generation,
            live,
            busy: Busy(busy),
            connected: binding.connected.clone(),
            #[cfg(any(windows, test))]
            undo,
            reply: wrap(reply),
        });
        Ok(result)
    }

    pub fn page_closed(&self) {
        if let Ok(route) = self.route.0.lock() {
            if let Some(binding) = route.as_ref() {
                (binding.wake)();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_session::channel;

    #[test]
    fn exclusions_can_restore_in_every_trusted_mode_and_share_the_request_slot() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        let live = Arc::new(AtomicBool::new(true));
        assert_eq!(
            reader.request_exclusions(live.clone()).unwrap_err(),
            "unavailable"
        );
        publisher.publish_policy(Some((Mode::Manual, true)), false);
        assert_eq!(
            reader.request_exclusions(live.clone()).unwrap_err(),
            "unavailable"
        );
        for mode in [
            Mode::Manual,
            Mode::Disabled,
            Mode::Listed,
            Mode::Paused,
            Mode::Global,
        ] {
            publisher.publish(Some(mode), false);
            let result = reader.request_exclusions(live.clone()).unwrap();
            let req = route.take().unwrap();
            assert_eq!(req.action, Action::Exclusions);
            assert!(req.scope_matches(false));
            assert_eq!(
                reader.request_exclusions(live.clone()).unwrap_err(),
                "conflict"
            );
            req.finish("empty");
            assert_eq!(result.recv().unwrap(), "empty");
        }
    }

    #[test]
    fn remembered_permission_requires_distinct_confirmation_and_supports_paused_revocation() {
        let (tx, rx) = mpsc::channel();
        let (reader, publisher) = channel(move || tx.send(()).unwrap());
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        let live = Arc::new(AtomicBool::new(true));
        publisher.publish(Some(Mode::Global), false);
        assert_eq!(reader.policy(), ("global", "off"));
        let response = reader.request_memory(true, live.clone()).unwrap();
        let mut req = route.take().unwrap();
        assert!(req.action.needs_confirmation());
        assert!(!req.scope_matches(true));
        req.confirmed_scope = Some(true);
        assert!(req.scope_matches(true));
        assert!(!req.scope_matches(false));
        req.finish("settled");
        assert_eq!(response.recv().unwrap(), "settled");
        publisher.publish_policy(Some((Mode::Global, true)), false);
        assert_eq!(reader.policy(), ("global", "active"));
        assert_eq!(rx.try_iter().count(), 2);
        assert_eq!(
            reader.request_global(false, live.clone()).unwrap_err(),
            "conflict"
        );
        publisher.publish_policy(Some((Mode::Paused, true)), false);
        assert_eq!(reader.policy(), ("paused", "paused"));
        assert_eq!(
            reader.request_memory(true, live.clone()).unwrap_err(),
            "conflict"
        );
        let _reply = reader.request_memory(false, live).unwrap();
        let req = route.take().unwrap();
        assert_eq!(req.action, Action::ForgetGrant);
        assert!(!req.action.needs_confirmation());
        assert!(req.scope_matches(true));
        assert!(!req.scope_matches(false));
        publisher.publish(None, false);
        assert_eq!(reader.policy(), ("unavailable", "unknown"));
    }

    #[test]
    fn global_requests_cannot_resume_and_a_grant_needs_native_confirmation() {
        use Mode::*;
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        let live = Arc::new(AtomicBool::new(true));
        for mode in [Manual, Listed, Disabled] {
            publisher.publish(Some(mode), false);
            assert_eq!(mode.global(false), Some(Action::Check));
            let result = reader.request_global(true, live.clone()).unwrap();
            let mut request = route.take().unwrap();
            assert_eq!(request.action, Action::Grant);
            assert!(request.action.changes_scope());
            assert!(!request.scope_matches(false));
            request.confirmed_scope = Some(false);
            assert!(request.scope_matches(false));
            assert!(!request.scope_matches(true));
            assert_eq!(request.valid(1, mode, false), Err("conflict"));
            request.finish("conflict");
            assert_eq!(result.recv().unwrap(), "conflict");
        }
        publisher.publish(Some(Paused), false);
        for enable in [false, true] {
            assert_eq!(
                reader.request_global(enable, live.clone()).unwrap_err(),
                "conflict"
            );
        }
        assert!(route.take().is_none());
        assert_eq!(Global.global(true), Some(Action::Check));
        assert_eq!(Global.global(false), Some(Action::Revoke));
        assert!(Action::Revoke.changes_scope());
    }

    #[test]
    fn exceptions_share_one_slot_and_only_apply_to_a_live_global_session() {
        use Mode::*;
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        let live = Arc::new(AtomicBool::new(true));
        for mode in [Manual, Listed, Disabled, Paused] {
            publisher.publish(Some(mode), false);
            assert_eq!(
                reader.request_exceptions(live.clone()).unwrap_err(),
                "conflict"
            );
        }
        publisher.publish(Some(Global), false);
        let result = reader.request_exceptions(live.clone()).unwrap();
        assert_eq!(
            reader.request_pause(true, live.clone()).unwrap_err(),
            "conflict"
        );
        assert_eq!(
            reader.request_global(false, live.clone()).unwrap_err(),
            "conflict"
        );
        let request = route.take().unwrap();
        assert_eq!(request.action, Action::Exceptions);
        assert!(!request.scope_matches(false));
        assert_eq!(request.valid(0, Global, false), Ok(()));
        live.store(false, Ordering::Release);
        assert_eq!(request.valid(0, Global, false), Err("unavailable"));
        request.finish("unavailable");
        assert_eq!(result.recv().unwrap(), "unavailable");
        assert_eq!(reader.mode(), "global");
    }

    #[test]
    fn only_paused_can_prompt_and_equal_targets_are_no_ops() {
        use Mode::*;
        for active in [Global, Listed] {
            assert_eq!(active.action(true), Some(Action::Pause));
            assert_eq!(active.action(false), Some(Action::Check));
        }
        assert_eq!(Paused.action(true), Some(Action::Check));
        assert_eq!(Paused.action(false), Some(Action::Resume));
        for idle in [Manual, Disabled] {
            assert_eq!(idle.action(true), None);
            assert_eq!(idle.action(false), None);
        }
    }

    #[test]
    fn wake_is_one_shot_and_old_pages_and_changed_operations_cannot_commit() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        let (tx, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(9));
        route.attach(generation.clone(), move || tx.send(()).is_ok());
        let live = Arc::new(AtomicBool::new(true));
        assert_eq!(
            reader.request_pause(false, live.clone()).unwrap_err(),
            "unavailable"
        );
        publisher.publish(Some(Mode::Paused), false);
        let reply = reader.request_pause(false, live.clone()).unwrap();
        rx.recv().unwrap();
        generation.store(10, Ordering::Release);
        let mut request = route.take().unwrap();
        assert_eq!(
            request.valid(generation.load(Ordering::Acquire), Mode::Paused, false),
            Err("conflict")
        );
        assert!(route.take().is_none());
        assert_eq!(
            reader.request_pause(false, live.clone()).unwrap_err(),
            "conflict"
        );
        assert_eq!(request.action, Action::Resume);
        assert!(!request.scope_matches(true));
        request.confirmed_scope = Some(false);
        assert!(request.scope_matches(false));
        assert!(!request.scope_matches(true));
        assert_eq!(request.valid(9, Mode::Paused, false), Ok(()));
        assert_eq!(request.valid(9, Mode::Global, false), Err("conflict"));
        assert_eq!(request.valid(9, Mode::Paused, true), Err("conflict"));
        assert_eq!(request.valid(10, Mode::Paused, false), Err("conflict"));
        live.store(false, Ordering::Release);
        assert_eq!(request.valid(9, Mode::Paused, false), Err("unavailable"));
        request.finish("unavailable");
        assert_eq!(reply.recv().unwrap(), "unavailable");
        assert_eq!(reader.mode(), "paused");
    }

    #[test]
    fn failed_wake_or_disconnect_never_leaves_work_to_replay() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        publisher.publish(Some(Mode::Listed), false);
        route.attach(Arc::default(), || false);
        let live = Arc::new(AtomicBool::new(true));
        assert_eq!(
            reader.request_pause(true, live.clone()).unwrap_err(),
            "unavailable"
        );
        assert!(route.take().is_none());
        route.disconnect();
        let (tx, rx) = mpsc::channel();
        route.attach(Arc::default(), move || tx.send(()).is_ok());
        let reply = reader.request_pause(true, live).unwrap();
        rx.recv().unwrap();
        drop(publisher);
        assert!(reply.recv().is_err());
    }
}

#[cfg(test)]
mod sequencing {
    use super::*;
    use crate::tray_session::channel;

    #[test]
    fn only_grant_and_resume_need_shortcuts_and_fresh_scope() {
        for action in [
            Action::Pause,
            Action::Check,
            Action::Revoke,
            Action::Exceptions,
        ] {
            assert!(!action.needs_confirmation());
        }
        assert!(Action::Resume.needs_confirmation());
        assert!(Action::Grant.needs_confirmation());
    }

    #[test]
    fn delivery_cannot_hold_or_clear_the_next_slot() {
        let (reader, publisher) = channel(|| {});
        let live = Arc::new(AtomicBool::new(true));
        publisher.route.attach(Arc::default(), || true);
        publisher.publish(Some(Mode::Paused), false);
        let first = reader.request_pause(true, live.clone()).unwrap();
        let Reply::Outcome(sender) = publisher.route.take().unwrap().release() else {
            panic!("expected control reply")
        };
        // 在第一笔真正发送前抢占，下一笔必须已能进入。
        let second = reader.request_pause(true, live.clone()).unwrap();
        sender.send("settled").unwrap();
        drop(sender);
        assert_eq!(first.recv().unwrap(), "settled");
        assert_eq!(reader.request_pause(true, live).unwrap_err(), "conflict");
        drop(publisher.route.take());
        assert!(second.recv().is_err());
        assert!(!reader.busy.load(Ordering::Acquire));
    }
}
