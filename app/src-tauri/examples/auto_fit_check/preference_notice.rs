//! 旁路会收到未入队的通知。这里只判断是否继续等待，绝不据此认定手调完成。
use super::{Check, GeometrySource, Guard, ObservationSkipReason, Ordering};
use wm_win::window_observation::{AcceptanceInput, WinEventKind};

pub(super) fn start_observer<T>(
    prepare: impl FnOnce() -> Check<T>,
    enable: impl FnOnce() -> bool,
) -> Check<T> {
    // 初始化窗必须在观察前销毁，避免把夹具自身的启动通知混入靶窗发现。
    let ready = prepare()?;
    enable().then_some(ready).ok_or("enable")
}

fn skip_code(reason: ObservationSkipReason, target: bool) -> &'static str {
    match reason {
        ObservationSkipReason::PermissionDenied if target => "permission_denied_target",
        ObservationSkipReason::PermissionDenied => "permission_denied_unattributed",
        _ => reason.reason_code(),
    }
}

impl Guard {
    pub(super) fn check_input(
        &self,
        input: &AcceptanceInput<'_>,
        target: Option<bool>,
        bound: bool,
    ) -> bool {
        use WinEventKind::{Created, MoveSizeEnd, MoveSizeStart};
        // 只有核实的隐藏 CREATE 可等待首次显示。目标 SHOW 被拒须在旁路前锁存。
        if !bound && input.skipped == Some(ObservationSkipReason::PermissionDenied) {
            let pending = input.kind == Created && target.is_none() && self.target.get().is_none();
            if pending || target == Some(true) {
                return match (input.kind, input.hidden_create) {
                    (Created, Some(window)) if self.hidden_create.set(window).is_ok() => false,
                    _ if pending => self.reject("permission_denied_hidden_create"),
                    _ => self.reject("permission_denied_target"),
                };
            }
        }
        let Some(target) = target else {
            return self.reject(
                input
                    .skipped
                    .map_or("identity_unverifiable", |r| skip_code(r, false)),
            );
        };
        if matches!(input.kind, MoveSizeStart | MoveSizeEnd) {
            if !target {
                return self.reject("other_manual_activity");
            }
            let after = self.after_ms.load(Ordering::Acquire);
            if !bound || after == 0 || input.started_at_ms.is_none_or(|start| start <= after) {
                return self.reject(input.skipped.map_or("manual_cycle", |r| skip_code(r, true)));
            }
        }
        bound && !target
    }

    pub(super) fn observe_notice<T: Eq>(
        &self,
        target: Option<T>,
        window: Option<T>,
        notice: Notice,
    ) -> bool {
        // 末轮结束后等待方不再取事件，直到观察线程退出仍须同步锁存异常。
        let result = match target {
            Some(known) => check_notice(known, window, notice),
            // 隐藏建窗在首次 SHOW 前可收到有引用的权限跳过，不能据此绑定实例。
            None => match (window, notice) {
                (Some(_), Notice::Skipped(ObservationSkipReason::PermissionDenied)) => Ok(()),
                (_, Notice::Skipped(reason)) => Err(skip_code(reason, false)),
                _ => Err("unexpected_candidate"),
            },
        };
        if let Err(reason) = result {
            self.reject(reason);
        }
        false
    }
}

pub(super) enum Notice {
    Skipped(ObservationSkipReason),
    Geometry(GeometrySource),
    Destroyed,
}

fn check_notice<T: Eq>(target: T, window: Option<T>, notice: Notice) -> Check<()> {
    // 生产使用完整 ObservedWindow（含观察令牌及代次）。只忽略明确归属其他实例
    // 的旁路通知；新窗候选与手调结束不经过此分支。
    let window = window.ok_or_else(|| match notice {
        Notice::Skipped(reason) => skip_code(reason, false),
        _ => "notice_unattributed",
    })?;
    if let Notice::Skipped(
        reason @ (ObservationSkipReason::IdentityUnverifiable
        | ObservationSkipReason::InvalidWindow
        | ObservationSkipReason::IdentityChanged
        | ObservationSkipReason::UnverifiedProcessPath),
    ) = notice
    {
        return Err(reason.reason_code());
    }
    if window != target {
        // 拖回原点时可能没有完成事件，不能等 END 才中止。
        return match notice {
            Notice::Geometry(
                GeometrySource::ManualInProgress | GeometrySource::ManualCompleted,
            )
            | Notice::Skipped(ObservationSkipReason::UserInteractingDrag) => {
                Err("other_manual_activity")
            }
            Notice::Geometry(GeometrySource::Programmatic) => Err("geometry_programmatic"),
            Notice::Geometry(GeometrySource::AutoFit) => Err("geometry_fit"),
            Notice::Geometry(GeometrySource::UndoRestore) => Err("geometry_undo"),
            _ => Ok(()),
        };
    }
    match notice {
        Notice::Skipped(ObservationSkipReason::DuplicateEvent)
        | Notice::Geometry(GeometrySource::ManualInProgress) => Ok(()),
        Notice::Skipped(reason) => Err(skip_code(reason, true)),
        Notice::Geometry(GeometrySource::Unknown) => Err("geometry_unknown"),
        Notice::Geometry(GeometrySource::Programmatic) => Err("geometry_programmatic"),
        Notice::Geometry(GeometrySource::AutoFit) => Err("geometry_fit"),
        Notice::Geometry(GeometrySource::UndoRestore) => Err("geometry_undo"),
        Notice::Geometry(GeometrySource::ManualCompleted) => Err("geometry_instead_of_end"),
        Notice::Destroyed => Err("target_destroyed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_check_requires_a_bound_and_armed_target_even_without_a_waiter() {
        use WinEventKind::{MoveSizeEnd, MoveSizeStart};
        let raw = |kind, started_at_ms| AcceptanceInput {
            kind,
            started_at_ms,
            skipped: None,
            hidden_create: None,
            is_target: &|_, _| unreachable!(),
        };
        for kind in [MoveSizeStart, MoveSizeEnd] {
            for (relation, bound, stamp, reason) in [
                (None, true, Some(101), "identity_unverifiable"),
                (Some(false), true, Some(101), "other_manual_activity"),
                (Some(true), false, Some(101), "manual_cycle"),
                (Some(true), true, None, "manual_cycle"),
                (Some(true), true, Some(100), "manual_cycle"),
            ] {
                let guard = Guard::default();
                guard.arm(0, 100);
                assert!(!guard.check_input(&raw(kind, stamp), relation, bound));
                assert_eq!(guard.status(), Err(reason));
            }
        }
        let guard = Guard::default();
        guard.arm(0, 100);
        for kind in [MoveSizeStart, MoveSizeEnd] {
            assert!(!guard.check_input(&raw(kind, Some(101)), Some(true), true));
            assert!(guard.status().is_ok());
        }
        assert!(guard.take_cycle(101));
        assert!(!guard.check_input(&raw(MoveSizeStart, Some(102)), Some(true), true));
        assert_eq!(guard.status(), Err("manual_cycle"));
    }

    #[test]
    fn same_skip_on_other_end_is_activity_and_other_writes_are_never_ordinary() {
        let guard = Guard::default();
        let mut input = AcceptanceInput {
            kind: WinEventKind::Created,
            started_at_ms: None,
            skipped: Some(ObservationSkipReason::PermissionDenied),
            hidden_create: None,
            is_target: &|_, _| unreachable!(),
        };
        assert!(guard.check_input(&input, Some(false), true));
        assert!(guard.status().is_ok());
        input.kind = WinEventKind::MoveSizeEnd;
        assert!(!guard.check_input(&input, Some(false), true));
        assert_eq!(guard.status(), Err("other_manual_activity"));
        for source in [
            GeometrySource::Programmatic,
            GeometrySource::AutoFit,
            GeometrySource::UndoRestore,
        ] {
            assert!(check_notice(1, Some(2), Notice::Geometry(source)).is_err());
        }
    }

    #[test]
    fn helper_skip_must_not_end_target_drag() {
        assert!(check_notice(
            1,
            Some(2),
            Notice::Skipped(ObservationSkipReason::PermissionDenied)
        )
        .is_ok());
    }

    #[test]
    fn helper_geometry_must_not_end_target_drag() {
        assert!(check_notice(1, Some(2), Notice::Geometry(GeometrySource::Unknown)).is_ok());
    }

    #[test]
    fn helper_destruction_must_not_end_target_drag() {
        assert!(check_notice(1, Some(2), Notice::Destroyed).is_ok());
    }

    #[test]
    fn other_manual_activity_must_stop_without_an_end_event() {
        for notice in [
            Notice::Geometry(GeometrySource::ManualInProgress),
            Notice::Geometry(GeometrySource::ManualCompleted),
            Notice::Skipped(ObservationSkipReason::UserInteractingDrag),
        ] {
            assert!(check_notice(1, Some(2), notice).is_err());
        }
    }

    #[test]
    fn guard_stops_even_when_no_waiter_remains() {
        let guard = Guard::default();
        assert!(!guard.observe_notice(Some(1), Some(2), Notice::Destroyed));
        assert!(guard.status().is_ok());
        for (window, notice) in [
            (Some(2), Notice::Geometry(GeometrySource::ManualInProgress)),
            (Some(2), Notice::Geometry(GeometrySource::ManualCompleted)),
            (
                Some(2),
                Notice::Skipped(ObservationSkipReason::UserInteractingDrag),
            ),
            (None, Notice::Skipped(ObservationSkipReason::DuplicateEvent)),
            (Some(1), Notice::Geometry(GeometrySource::Unknown)),
            (Some(1), Notice::Destroyed),
        ] {
            let guard = Guard::default();
            assert!(!guard.observe_notice(Some(1), window, notice));
            assert!(guard.status().is_err());
        }
    }

    #[test]
    fn diagnosis_uses_fixed_codes() {
        assert_eq!(
            check_notice(
                1,
                None,
                Notice::Skipped(ObservationSkipReason::DuplicateEvent)
            ),
            Err("duplicate_event")
        );
        assert_eq!(
            check_notice(1, Some(1), Notice::Destroyed),
            Err("target_destroyed")
        );
        assert_eq!(
            check_notice(1, Some(1), Notice::Geometry(GeometrySource::Unknown)),
            Err("geometry_unknown")
        );
        assert_eq!(
            check_notice(
                1,
                Some(1),
                Notice::Skipped(ObservationSkipReason::UnknownOrigin)
            ),
            Err("unknown_origin")
        );
    }

    #[test]
    fn target_and_unattributed_notices_still_fail_closed() {
        for window in [None, Some(1)] {
            assert!(check_notice(1, window, Notice::Destroyed).is_err());
            assert!(check_notice(
                1,
                window,
                Notice::Skipped(ObservationSkipReason::PermissionDenied)
            )
            .is_err());
            for source in [
                GeometrySource::Unknown,
                GeometrySource::Programmatic,
                GeometrySource::AutoFit,
                GeometrySource::UndoRestore,
            ] {
                assert!(check_notice(1, window, Notice::Geometry(source)).is_err());
            }
        }
        for reason in [
            ObservationSkipReason::InvalidWindow,
            ObservationSkipReason::IdentityUnverifiable,
            ObservationSkipReason::IdentityChanged,
            ObservationSkipReason::UnverifiedProcessPath,
        ] {
            assert!(check_notice(1, Some(2), Notice::Skipped(reason)).is_err());
        }
        assert!(check_notice(
            1,
            None,
            Notice::Skipped(ObservationSkipReason::DuplicateEvent)
        )
        .is_err());
        assert!(check_notice(
            1,
            Some(1),
            Notice::Skipped(ObservationSkipReason::DuplicateEvent)
        )
        .is_ok());
        assert!(check_notice(
            1,
            Some(1),
            Notice::Geometry(GeometrySource::ManualInProgress)
        )
        .is_ok());
    }

    #[test]
    fn first_rejection_survives_late_notifications_and_write_attempts() {
        let guard = Guard::default();
        assert!(!guard.observe_notice(
            None,
            Some(1),
            Notice::Skipped(ObservationSkipReason::PermissionDenied)
        ));
        assert_eq!(guard.status(), Ok(()));
        assert!(!guard.observe_notice(
            Some(1),
            None,
            Notice::Skipped(ObservationSkipReason::InvalidWindow)
        ));
        assert!(!guard.observe_notice(Some(1), Some(1), Notice::Destroyed));
        assert!(!guard.reject("write_attempt"));
        assert_eq!(guard.status(), Err("invalid_window"));
    }

    #[test]
    fn guard_rejects_unknown_or_manual_notices_before_binding() {
        for (window, notice) in [
            (None, Notice::Skipped(ObservationSkipReason::InvalidWindow)),
            (
                Some(1),
                Notice::Skipped(ObservationSkipReason::IdentityChanged),
            ),
            (Some(1), Notice::Geometry(GeometrySource::ManualInProgress)),
            (
                Some(1),
                Notice::Skipped(ObservationSkipReason::UserInteractingDrag),
            ),
        ] {
            let guard = Guard::default();
            assert!(!guard.observe_notice(None, window, notice));
            assert!(guard.status().is_err());
        }
    }

    #[test]
    fn helper_creation_precedes_observation_and_unknown_input_still_stops() {
        for (reason, code) in [
            (
                ObservationSkipReason::PermissionDenied,
                "permission_denied_hidden_create",
            ),
            (
                ObservationSkipReason::IdentityUnverifiable,
                "identity_unverifiable",
            ),
        ] {
            let guard = Guard::default();
            let watching = std::cell::Cell::new(false);
            let input = AcceptanceInput {
                kind: WinEventKind::Created,
                skipped: Some(reason),
                started_at_ms: None,
                hidden_create: None,
                is_target: &|_, _| unreachable!(),
            };
            let create_helper = || {
                if watching.get() {
                    guard.check_input(&input, None, false);
                }
                Ok(())
            };
            start_observer(create_helper, || {
                watching.set(true);
                true
            })
            .unwrap();
            assert_eq!(guard.status(), Ok(()));
            create_helper().unwrap();
            assert_eq!(guard.status(), Err(code));
        }
    }

    #[test]
    fn known_target_denial_before_binding_survives_the_tap() {
        for kind in [WinEventKind::Shown, WinEventKind::Created] {
            let input = AcceptanceInput {
                kind,
                skipped: Some(ObservationSkipReason::PermissionDenied),
                started_at_ms: None,
                hidden_create: None,
                is_target: &|_, _| unreachable!(),
            };
            for (target, expected) in [(true, Err("permission_denied_target")), (false, Ok(()))] {
                let guard = Guard::default();
                assert!(!guard.check_input(&input, Some(target), false));
                assert!(!guard.observe_notice(
                    None,
                    Some(1),
                    Notice::Skipped(ObservationSkipReason::PermissionDenied)
                ));
                assert_eq!(guard.status(), expected);
            }
        }
    }

    #[test]
    fn failed_hidden_window_cleanup_does_not_start_observation() {
        let enabled = std::cell::Cell::new(false);
        let result = start_observer(
            || Err::<(), _>("warmup_cleanup"),
            || {
                enabled.set(true);
                true
            },
        );
        assert!(!enabled.get());
        assert!(matches!(result, Err("warmup_cleanup")));
    }

    #[test]
    fn permission_denials_distinguish_unknown_and_target() {
        let input = AcceptanceInput {
            kind: WinEventKind::Shown,
            skipped: Some(ObservationSkipReason::PermissionDenied),
            started_at_ms: None,
            hidden_create: None,
            is_target: &|_, _| unreachable!(),
        };
        let guard = Guard::default();
        assert!(!guard.check_input(&input, None, true));
        assert_eq!(guard.status(), Err("permission_denied_unattributed"));
        let denied = || Notice::Skipped(ObservationSkipReason::PermissionDenied);
        assert_eq!(
            check_notice(1, None, denied()),
            Err("permission_denied_unattributed")
        );
        assert_eq!(
            check_notice(1, Some(1), denied()),
            Err("permission_denied_target")
        );
        assert!(check_notice(1, Some(2), denied()).is_ok());
    }
}
