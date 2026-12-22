//! 旁路会收到未入队的通知。这里只判断是否继续等待，绝不据此认定手调完成。
use super::{Check, GeometrySource, ObservationSkipReason};

pub(super) enum Notice {
    Skipped(ObservationSkipReason),
    Geometry(GeometrySource),
    Destroyed,
}

pub(super) fn check_notice<T: Eq>(target: T, window: Option<T>, notice: Notice) -> Check<()> {
    // 生产使用完整 ObservedWindow（含观察令牌及代次）。只忽略明确归属其他实例
    // 的旁路通知；新窗候选与手调结束不经过此分支。
    let window = window.ok_or("notice_unattributed")?;
    if let Notice::Skipped(
        reason @ (ObservationSkipReason::IdentityUnverifiable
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
            _ => Ok(()),
        };
    }
    match notice {
        Notice::Skipped(ObservationSkipReason::DuplicateEvent)
        | Notice::Geometry(GeometrySource::ManualInProgress) => Ok(()),
        Notice::Skipped(reason) => Err(reason.reason_code()),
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
        let guard = super::super::Guard::default();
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
            let guard = super::super::Guard::default();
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
            Err("notice_unattributed")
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
        let guard = super::super::Guard::default();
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
        assert_eq!(guard.status(), Err("notice_unattributed"));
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
            let guard = super::super::Guard::default();
            assert!(!guard.observe_notice(None, window, notice));
            assert!(guard.status().is_err());
        }
    }
}
