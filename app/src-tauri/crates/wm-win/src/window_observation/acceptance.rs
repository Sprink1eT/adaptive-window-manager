//! 只在专用验收方请求比对时核实来源。原始槽、线程及身份不进入事件与日志。
use windows::Win32::Foundation::HWND;

use super::core::raw_hwnd;
use super::{
    ObservationApi, ObservationCore, ObservationEvent, ObservationSink, ObservationSkipReason,
    ObservedWindow, PendingManualSample, WinEventKind,
};
use crate::window_snapshot::WindowIdentity;

/// 当前 WinEvent 的同步凭据。只可询问是否命中已登记实例，未知不能当作其他窗。
pub struct AcceptanceInput<'a> {
    pub kind: WinEventKind,
    pub hidden_create: Option<ObservedWindow>,
    pub skipped: Option<ObservationSkipReason>,
    // START 与 END 均复用原状态机的起点。缺失时不能作为已授权手调。
    pub started_at_ms: Option<u64>,
    pub is_target: &'a dyn Fn(&WindowIdentity, Option<ObservedWindow>) -> Option<bool>,
}

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn dispatch_to_sink(
        &mut self,
        sink: &dyn ObservationSink,
        event: u32,
        hwnd: HWND,
        object: (i32, i32),
        thread: u32,
        stamp: u32,
    ) -> (Vec<ObservationEvent>, Option<PendingManualSample>) {
        let kind = WinEventKind::from_event_id(event);
        let slot = raw_hwnd(hwnd);
        // DESTROY 分发会移出登记，先保留原凭据；其余通知沿用本次分发的登记结果。
        let retired = (kind == WinEventKind::Destroyed)
            .then(|| self.active.get(&slot).map(|w| (w.identity, w.observed())))
            .flatten();
        let mut location_error = (kind == WinEventKind::LocationChanged)
            .then_some(ObservationSkipReason::IdentityUnverifiable);
        let (mut events, sample) =
            self.dispatch_checked(event, hwnd, object.0, object.1, stamp, &mut location_error);
        if object != (0, 0)
            || (events.is_empty()
                && !matches!(
                    kind,
                    WinEventKind::MoveSizeStart
                        | WinEventKind::MoveSizeEnd
                        | WinEventKind::LocationChanged
                        | WinEventKind::Destroyed
                ))
        {
            return (events, sample);
        }

        let tracked = self.active.get(&slot);
        let started_at_ms = match (kind, events.as_slice()) {
            (WinEventKind::MoveSizeStart, _) => tracked
                .filter(|w| w.in_move_size && !w.move_tainted_programmatic)
                .map(|w| w.move_started_at_ms),
            (
                WinEventKind::MoveSizeEnd,
                [ObservationEvent::ManualMoveSizeEnded { started_at_ms, .. }],
            ) => Some(*started_at_ms),
            _ => None,
        };
        let baseline = matches!(
            events.as_slice(),
            [ObservationEvent::Skipped {
                window: None,
                reason: ObservationSkipReason::ExistingAtStartup,
            }]
        );
        let other = sink.confirm_other(&AcceptanceInput {
            kind,
            hidden_create: tracked
                .filter(|w| {
                    kind == WinEventKind::Created
                        && w.hidden_create_at.is_some()
                        && w.identity.is_some_and(|id| {
                            id.hwnd() == hwnd
                                && id.matches_thread(thread)
                                && id.pid() != 0
                                && id.pid() == self.config.watched_process_id
                        })
                })
                .map(|w| w.observed()),
            skipped: match events.as_slice() {
                [ObservationEvent::Skipped { reason, .. }] => Some(*reason),
                _ => location_error,
            },
            started_at_ms,
            is_target: &|target, known| {
                if location_error.is_some() || hwnd.0.is_null() {
                    return None;
                }
                let current = retired.or_else(|| tracked.map(|w| (w.identity, w.observed())));
                let identity = match current {
                    Some((identity, _)) => identity?,
                    // 基线失败后 CREATE/SHOW 原本不读快照。只在本次验收取一次；
                    // 当前快照失败的通知绝不靠重读覆盖。
                    None if baseline => self.api.snapshot(hwnd).ok()?.identity,
                    None => return None,
                };
                if identity.hwnd() != hwnd
                    || !identity.matches_thread(thread)
                    || !identity.same_process(target)
                    || self.config.watched_process_id != target.pid()
                {
                    return None;
                }
                if hwnd != target.hwnd() {
                    if let Some(known) = known {
                        let owner = self.active.get(&raw_hwnd(target.hwnd()))?;
                        if owner.identity != Some(*target) || owner.observed() != known {
                            return None;
                        }
                    }
                    return Some(false);
                }
                (identity == *target
                    && known.is_none_or(|w| current.is_some_and(|(_, actual)| w == actual)))
                .then_some(true)
            },
        });
        // 仅这一个无引用分支允许凭本次确证排除。候选、手调及写入仍走原门禁。
        if other && baseline {
            events.clear();
        }
        (events, sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_observation::tests::{first_new, Fake, H1, H2, R1, R2};
    use crate::window_observation::ObservationConfig;
    use std::sync::Mutex;
    use windows::Win32::UI::WindowsAndMessaging::{
        EVENT_OBJECT_CREATE as CREATE, EVENT_OBJECT_DESTROY as DESTROY, EVENT_OBJECT_SHOW as SHOW,
        EVENT_SYSTEM_MOVESIZEEND as END, EVENT_SYSTEM_MOVESIZESTART as START,
    };

    type Record = (WinEventKind, Option<bool>, Option<u64>);
    struct Audit(WindowIdentity, ObservedWindow, Mutex<Vec<Record>>);
    impl ObservationSink for Audit {
        fn on_observation(&self, _: &ObservationEvent) {
            unreachable!()
        }
        fn confirm_other(&self, input: &AcceptanceInput<'_>) -> bool {
            let target = (input.is_target)(&self.0, Some(self.1));
            self.2
                .lock()
                .unwrap()
                .push((input.kind, target, input.started_at_ms));
            target == Some(false)
        }
    }

    fn setup(baseline: bool) -> (ObservationCore<Fake>, Audit) {
        let fake = Fake::new();
        fake.defaults_for(H1, 10, 100, R1);
        fake.set_pid(H2, 10);
        if baseline {
            fake.top.borrow_mut().push(H2);
        }
        let mut core = ObservationCore::new(ObservationConfig::for_process(10), fake);
        core.seed_baseline();
        let window = first_new(&core.dispatch_timed(CREATE, H1, 0, 0, 99_990).0);
        let identity = core.tracked_cloned(H1).unwrap().identity.unwrap();
        (core, Audit(identity, window, Mutex::default()))
    }

    #[test]
    fn only_verified_hidden_create_can_be_bound_at_first_show() {
        struct Hidden(Mutex<Option<ObservedWindow>>);
        impl ObservationSink for Hidden {
            fn on_observation(&self, _: &ObservationEvent) {
                unreachable!()
            }
            fn confirm_other(&self, input: &AcceptanceInput<'_>) -> bool {
                if input.kind == WinEventKind::Created {
                    *self.0.lock().unwrap() = input.hidden_create;
                }
                false
            }
        }
        for thread in [0, 78, 77] {
            let fake = Fake::new();
            fake.defaults_for(H1, 10, 100, R1);
            fake.set_visible(H1, false);
            let mut core = ObservationCore::new(ObservationConfig::for_process(10), fake);
            core.seed_baseline();
            let sink = Hidden(Mutex::default());
            let events = core
                .dispatch_to_sink(&sink, CREATE, H1, (0, 0), thread, 99_990)
                .0;
            let [ObservationEvent::Skipped {
                window: Some(hidden),
                reason: ObservationSkipReason::PermissionDenied,
            }] = events.as_slice()
            else {
                panic!("隐藏创建未按预期跳过")
            };
            assert_eq!(*sink.0.lock().unwrap(), (thread == 77).then_some(*hidden));
            core.api.set_visible(H1, true);
            let shown = first_new(&core.dispatch_to_sink(&sink, SHOW, H1, (0, 0), 77, 99_995).0);
            assert_eq!(shown, *hidden);
        }
    }

    #[test]
    fn only_freshly_verified_other_baseline_may_drop_a_missing_reference() {
        struct Ordinary;
        impl ObservationSink for Ordinary {
            fn on_observation(&self, _: &ObservationEvent) {
                unreachable!()
            }
        }
        for event in [CREATE, SHOW] {
            let (mut core, audit) = setup(true);
            let send = |core: &mut ObservationCore<Fake>, sink: &dyn ObservationSink, thread| {
                core.dispatch_to_sink(sink, event, H2, (0, 0), thread, 99_990)
                    .0
            };
            let unknown = send(&mut core, &audit, 77);
            assert!(matches!(
                unknown.as_slice(),
                [ObservationEvent::Skipped { window: None, .. }]
            ));
            core.api.defaults_for(H2, 10, 100, R1);
            assert_eq!(send(&mut core, &Ordinary, 77), unknown);
            assert_eq!(send(&mut core, &audit, 0), unknown);
            assert_eq!(send(&mut core, &audit, 78), unknown);
            let (_, stale) = setup(true);
            assert_eq!(send(&mut core, &stale, 77), unknown);
            core.api.defaults_for(H2, 10, 101, R1);
            assert_eq!(send(&mut core, &audit, 77), unknown);
            core.api.defaults_for(H2, 10, 100, R1);
            assert!(send(&mut core, &audit, 77).is_empty());
            let (mut fresh, audit) = setup(false);
            fresh
                .api
                .queue(H2, Err(crate::window_snapshot::SnapshotError::WindowGone));
            fresh.api.defaults_for(H2, 10, 100, R1);
            assert!(matches!(
                send(&mut fresh, &audit, 77).as_slice(),
                [ObservationEvent::Skipped {
                    window: None,
                    reason: ObservationSkipReason::InvalidWindow
                }]
            ));
        }
    }

    #[test]
    fn same_skip_no_longer_hides_other_start_or_end() {
        let (mut core, audit) = setup(false);
        core.api.defaults_for(H2, 10, 100, R1);
        core.api.set_visible(H2, false);
        let send = |core: &mut ObservationCore<Fake>, kind| {
            core.dispatch_to_sink(&audit, kind, H2, (0, 0), 77, 99_990)
                .0
        };
        let ordinary = send(&mut core, CREATE);
        core.api.set_visible(H2, true);
        assert!(send(&mut core, START).is_empty());
        core.api.defaults_for(H2, 10, 100, R2);
        core.api.set_visible(H2, false);
        assert_eq!(send(&mut core, END), ordinary);
        send(&mut core, DESTROY);
        use WinEventKind::*;
        assert_eq!(
            *audit.2.lock().unwrap(),
            [
                (Created, Some(false), None),
                (MoveSizeStart, Some(false), Some(99_990)),
                (MoveSizeEnd, Some(false), None),
                (Destroyed, Some(false), None),
            ]
        );
    }

    #[test]
    fn cross_observer_and_reused_slot_cannot_be_treated_as_other() {
        let (mut core, audit) = setup(false);
        let (_, stale) = setup(false);
        let mut send =
            |sink: &Audit, event| core.dispatch_to_sink(sink, event, H1, (0, 0), 77, 99_990).0;
        assert_eq!(stale.1.instance_key(), audit.1.instance_key());
        send(&stale, SHOW);
        assert_eq!(stale.2.lock().unwrap()[0].1, None);
        send(&audit, SHOW);
        send(&audit, DESTROY);
        let new = first_new(&send(&audit, CREATE));
        assert_eq!(new.generation, audit.1.generation + 1);
        use WinEventKind::*;
        assert_eq!(
            *audit.2.lock().unwrap(),
            [
                (Shown, Some(true), None),
                (Destroyed, Some(true), None),
                (Created, None, None),
            ]
        );
    }
    #[test]
    fn empty_location_or_destroy_requires_current_evidence() {
        use windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_LOCATIONCHANGE as LOCATION;
        use WinEventKind::{Destroyed, LocationChanged};

        let (mut core, audit) = setup(false);
        core.api.defaults_for(H2, 10, 100, R1);
        let silent = |core: &mut ObservationCore<Fake>, hwnd, event| {
            let (events, sample) = core.dispatch_to_sink(&audit, event, hwnd, (0, 0), 77, 99_990);
            assert!(events.is_empty() && sample.is_none());
        };
        silent(&mut core, H2, LOCATION);
        silent(&mut core, H2, DESTROY);
        first_new(&core.dispatch_timed(CREATE, H2, 0, 0, 99_990).0);
        for hwnd in [H1, H2] {
            core.api
                .queue(hwnd, Err(crate::window_snapshot::SnapshotError::WindowGone));
            // 下一次读取可成功，不能用它覆盖本次失败。
            silent(&mut core, hwnd, LOCATION);
            silent(&mut core, hwnd, LOCATION);
        }
        assert_eq!(
            *audit.2.lock().unwrap(),
            [
                (LocationChanged, None, None),
                (Destroyed, None, None),
                (LocationChanged, None, None),
                (LocationChanged, Some(true), None),
                (LocationChanged, None, None),
                (LocationChanged, Some(false), None),
            ]
        );
    }

    #[test]
    fn other_is_visible_on_unpaired_and_noop_manual_events() {
        use WinEventKind::{MoveSizeEnd, MoveSizeStart};
        let (mut core, audit) = setup(false);
        core.api.defaults_for(H2, 10, 100, R1);
        first_new(&core.dispatch_timed(CREATE, H2, 0, 0, 99_990).0);
        for event in [END, START, END, START] {
            core.dispatch_to_sink(&audit, event, H2, (0, 0), 77, 99_990);
        }
        assert_eq!(
            *audit.2.lock().unwrap(),
            [
                (MoveSizeEnd, Some(false), None),
                (MoveSizeStart, Some(false), Some(99_990)),
                (MoveSizeEnd, Some(false), None),
                (MoveSizeStart, Some(false), Some(99_990)),
            ]
        );
    }
}
