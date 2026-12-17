use super::*;

#[test]
fn wrong_process_or_thread_never_reaches_target_queries() {
    for wrong in [(0, 0), (2, 4), (1, 3)] {
        assert_eq!(
            require_scope::<()>(wrong, (1, 4), || panic!("错靶不查询")),
            Err(CaptureError::ScopeUnverified)
        );
    }
}

#[test]
fn privacy_refusal_denies_same_owner() {
    for verdict in [
        PrivacyCheckVerdict::SkippedPrivacyApp,
        PrivacyCheckVerdict::RefusedUnverifiable {
            reason_code: "fixture",
        },
    ] {
        assert_eq!(
            require_scope((1, 4), (1, 4), || ordinary_privacy(verdict).then_some(())),
            Err(CaptureError::ScopeUnverified)
        );
    }
    assert_eq!(
        require_scope((1, 4), (1, 4), || ordinary_privacy(
            PrivacyCheckVerdict::Allowed
        )
        .then_some(())),
        Ok(())
    );
}

#[test]
fn takeover_stops_on_input_change_or_missing_read() {
    assert!(!input_changed(99, Some(99)));
    assert!(input_changed(99, Some(100)));
    assert!(input_changed(99, None));
}

#[test]
fn queued_visibility_or_reuse_cannot_supply_generation_evidence() {
    let event = |action| Event {
        hwnd: super::super::fixture::SLOT,
        action,
        tid: 4,
        tick: 100,
    };
    let mut batch = VecDeque::from([event(Action::Create), event(Action::Show)]);
    assert_eq!(batch_lifecycle(&batch, None), (false, true));
    batch.push_back(event(Action::Destroy));
    batch.push_back(event(Action::Create));
    assert_eq!(batch_lifecycle(&batch, None), (true, true));
}
