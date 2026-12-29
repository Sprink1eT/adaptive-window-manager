//! 选择键与可改绑的切换键属于不同消息窗口，迟到的注册 ID 不能相互解释。
use super::super::matches_key;
use super::{Error, Receiver, Session, MSG};
use crate::hotkey::{
    HotkeyBackend, HotkeyEngine, HotkeyLogger, RebindOutcome, RebindValidationError,
};
use std::sync::mpsc;
use windows::Win32::Foundation::HWND;
use wm_core::hotkey::{default_bindings, BindingTable, HotkeyCombo, MOD_NOREPEAT};

pub enum GroupCommand {
    Snapshot(mpsc::Sender<BindingTable>),
    Rebind(
        BindingTable,
        mpsc::Sender<Result<RebindOutcome, RebindValidationError>>,
    ),
}

pub struct GroupControl<'a> {
    pub initial: BindingTable,
    pub changes: mpsc::Receiver<GroupCommand>,
    pub logger: &'a dyn HotkeyLogger,
    /// 暂停、待暂停或退出时无许可。快速暂停再恢复也必须切换代次。
    pub permission: &'a dyn Fn() -> Option<u64>,
    /// 设置已完成落盘或回滚。
    pub idle: &'a dyn Fn() -> bool,
}

// 固定手势与切换键不能共享，即使平台允许同一线程重复登记。
struct CycleBackend<B>(B);

impl<B: HotkeyBackend> HotkeyBackend for CycleBackend<B> {
    fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
        let start = start_key();
        if modifiers == u32::from(start.register_modifiers(false)) && vk == u32::from(start.vk()) {
            return Err(crate::hotkey::ERROR_HOTKEY_ALREADY_REGISTERED);
        }
        self.0.register(id, modifiers, vk)
    }

    fn unregister(&mut self, id: i32) -> Result<(), u32> {
        self.0.unregister(id)
    }
}

pub(super) struct Cycles<'a, B: HotkeyBackend = &'a mut Receiver> {
    engine: HotkeyEngine<CycleBackend<B>>,
    control: GroupControl<'a>,
    changing: bool,
}

impl Cycles<'_> {
    pub(super) fn window(&self) -> Result<HWND, Error> {
        self.engine.backend().0.window.live().ok_or(Error::Receiver)
    }
}

impl<'a, B: HotkeyBackend> Cycles<'a, B> {
    fn start(backend: B, control: GroupControl<'a>) -> (Self, bool) {
        let mut engine = HotkeyEngine::new(CycleBackend(backend));
        let report = engine.register_startup(&control.initial, control.logger);
        (
            Self {
                engine,
                control,
                changing: false,
            },
            !report.skipped.is_empty(),
        )
    }

    // 在泵消息前处理请求。跨越落盘/回滚的第一批切换输入也要丢弃。
    pub(super) fn poll(&mut self) -> bool {
        let pending = self.changing;
        if pending && (self.control.idle)() {
            self.changing = false;
        }
        for request in self.control.changes.try_iter() {
            match request {
                GroupCommand::Snapshot(reply) => {
                    let _ = reply.send(self.engine.active_registered().clone());
                }
                GroupCommand::Rebind(target, reply) => {
                    self.changing = true;
                    let _ = reply.send(self.engine.rebind_atomic(&target, self.control.logger));
                }
            }
        }
        !pending && !self.changing
    }

    pub(super) fn direction(&self, msg: &MSG) -> Option<i32> {
        let id = i32::try_from(msg.wParam.0).ok()?;
        let (action, combo) = self.engine.handle_hotkey_id(id, self.control.logger)?;
        direction(&action, combo, msg.lParam.0)
    }
}

fn direction(action: &str, combo: HotkeyCombo, value: isize) -> Option<i32> {
    if !matches_combo(combo, value) {
        return None;
    }
    match action {
        "cycle_stack" => Some(2),
        "cycle_stack_back" => Some(3),
        _ => None,
    }
}

fn matches_combo(combo: HotkeyCombo, value: isize) -> bool {
    let expected = isize::from(combo.modifiers()) | ((combo.vk() as isize) << 16);
    value & !(MOD_NOREPEAT as isize) == expected
}

pub(super) fn with_cycles(
    control: Option<GroupControl<'_>>,
    run: impl FnOnce(Option<&mut Cycles<'_>>, bool) -> Result<(), Error>,
) -> Result<(), Error> {
    let Some(control) = control else {
        return run(None, false);
    };
    let mut receiver = Receiver::create()?;
    let (mut cycles, conflict) = Cycles::start(&mut receiver, control);
    let result = run(Some(&mut cycles), conflict);
    let failed = cycles.engine.unregister_all(cycles.control.logger);
    drop(cycles);
    if !receiver.close() || !failed.is_empty() {
        return Err(Error::Cleanup);
    }
    result
}

fn start_key() -> HotkeyCombo {
    HotkeyCombo::parse_persistent("Ctrl+Alt+G").unwrap()
}

fn chords(isolated: bool) -> Vec<HotkeyCombo> {
    let mut keys = vec![start_key()];
    if isolated {
        let defaults = default_bindings();
        keys.extend([defaults["cycle_stack"], defaults["cycle_stack_back"]]);
    }
    keys
}

// 注册失败就释放请求接收端，让等待重绑的线程立即获知服务不可用。
pub(super) fn register<'a>(
    keys: &mut impl HotkeyBackend,
    active: &mut Vec<i32>,
    isolated: bool,
    control: Option<GroupControl<'a>>,
) -> Result<Option<GroupControl<'a>>, Error> {
    for (index, chord) in chords(isolated).iter().enumerate() {
        let id = index as i32 + 1;
        keys.register(
            id,
            chord.register_modifiers(false).into(),
            chord.vk().into(),
        )
        .map_err(|code| match code {
            crate::hotkey::ERROR_HOTKEY_ALREADY_REGISTERED => {
                Error::Rejected(super::Notice::PartialKeys)
            }
            _ => Error::Receiver,
        })?;
        active.push(id);
    }
    Ok(control)
}

pub(super) fn key_id(s: &Session, msg: &MSG) -> Option<i32> {
    let id = i32::try_from(msg.wParam.0).ok()?;
    if (1..=3).contains(&id) {
        let combo = *chords(s.host.targets.is_some()).get((id - 1) as usize)?;
        return matches_combo(combo, msg.lParam.0).then_some(id);
    }
    s.held
        .iter()
        .any(|&(held, vk)| held == id && matches_key(msg.lParam.0, vk.0))
        .then_some(id)
}

pub(super) fn unregister(receiver: &mut impl HotkeyBackend, keys: Vec<i32>) -> bool {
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
        error: Option<u32>,
        active: Vec<i32>,
        released: Vec<i32>,
    }
    impl HotkeyBackend for Fake {
        fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
            assert_eq!(modifiers, 0x4003);
            assert_eq!(vk, [0x47, 0xbe, 0xbc][id as usize - 1]);
            if id == self.fail {
                return Err(self.error.unwrap_or(1409));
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
    fn normal_receiver_only_reserves_the_start_gesture() {
        let mut keys = vec![];
        assert!(register(&mut Fake::default(), &mut keys, false, None).is_ok());
        assert_eq!(keys, [1]);
        let mut other = Fake {
            fail: 1,
            error: Some(1400),
            ..Fake::default()
        };
        assert!(matches!(
            register(&mut other, &mut vec![], false, None),
            Err(Error::Receiver)
        ));
    }

    struct Log;
    impl HotkeyLogger for Log {
        fn record_hotkey_event(&self, _: &crate::hotkey::HotkeyLogEntry) {}
    }
    struct Platform;
    impl HotkeyBackend for Platform {
        fn register(&mut self, _: i32, _: u32, _: u32) -> Result<(), u32> {
            Ok(())
        }
        fn unregister(&mut self, _: i32) -> Result<(), u32> {
            Ok(())
        }
    }

    #[test]
    fn custom_direction_conflict_and_rebind_discard_old_messages() {
        use std::cell::Cell;
        let (send, changes) = mpsc::channel();
        let idle = Cell::new(true);
        let chord = HotkeyCombo::parse_persistent("Ctrl+Alt+N").unwrap();
        let control = GroupControl {
            initial: BindingTable::from([
                ("cycle_stack".into(), chord),
                ("cycle_stack_back".into(), start_key()),
            ]),
            changes,
            logger: &Log,
            permission: &|| Some(0),
            idle: &|| idle.get(),
        };
        let (mut keys, conflict) = Cycles::start(Platform, control);
        assert!(conflict);
        assert_eq!(keys.engine.active_registered().len(), 1);
        let mut msg = MSG::default();
        msg.wParam.0 = 1;
        msg.lParam.0 = 0x4e0003;
        assert_eq!(keys.direction(&msg), Some(2));
        msg.lParam.0 = 0xbe0003;
        assert_eq!(keys.direction(&msg), None);
        msg.lParam.0 = 0x4e0003;
        idle.set(false);
        let (reply, outcome) = mpsc::channel();
        let reverse = BindingTable::from([("cycle_stack_back".into(), chord)]);
        send.send(GroupCommand::Rebind(reverse.clone(), reply))
            .unwrap();
        assert!(!keys.poll());
        assert_eq!(
            outcome.recv().unwrap(),
            Ok(RebindOutcome::Applied { active: reverse })
        );
        assert_eq!(keys.direction(&msg), None);
        idle.set(true);
        assert!(!keys.poll());
        assert!(keys.poll());
        // 旧 ID 不随相同的键组合转向，新注册取得新的 ID。
        msg.wParam.0 = 3;
        assert_eq!(keys.direction(&msg), Some(3));
        let (reply, outcome) = mpsc::channel();
        let reserved = BindingTable::from([("cycle_stack".into(), start_key())]);
        send.send(GroupCommand::Rebind(reserved, reply)).unwrap();
        assert!(!keys.poll());
        assert!(
            matches!(outcome.recv().unwrap(), Ok(RebindOutcome::RolledBack{active,..})
            if active.get("cycle_stack_back") == Some(&chord))
        );
    }

    #[test]
    fn registration_conflict_releases_only_successes_and_continues_after_failure() {
        for fail in 1..=4 {
            let mut fake = Fake {
                fail,
                ..Fake::default()
            };
            let mut keys = vec![];
            let (tx, changes) = mpsc::channel();
            let control = GroupControl {
                initial: BindingTable::default(),
                changes,
                logger: &Log,
                permission: &|| Some(0),
                idle: &|| true,
            };
            let registered = register(&mut fake, &mut keys, true, Some(control));
            assert_eq!(registered.is_ok(), fail == 4);
            if fail != 4 {
                assert!(matches!(
                    registered,
                    Err(Error::Rejected(super::super::Notice::PartialKeys))
                ));
            }
            let request = GroupCommand::Snapshot(mpsc::channel().0);
            assert_eq!(tx.send(request).is_ok(), fail == 4);
            assert_eq!(fake.active, (1..fail).collect::<Vec<_>>());
            assert_eq!(unregister(&mut fake, keys), fail == 1);
            assert_eq!(fake.released, fake.active);
        }
    }
}
