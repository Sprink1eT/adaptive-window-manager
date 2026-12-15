//! M3a 枚举与失败映射形状测试（子模块）：全部变体经真实序列化往返对拍。

use serde_json::json;

use super::super::shapes::{
    failure_category_for_reason_code, AutoFitHoldAction, AutoFitHoldResult, AutoFitToastPhase,
    FailureCategory, OpenMainForUndoResult, ReportToastSurfaceEmptyResult, UndoAutoFitToastResult,
    FORBIDDEN_FIELDS,
};
use super::{fixture, fixture_strings, wire};

#[test]
fn m3a_失败分类映射与样例表一致() {
    let doc = fixture();
    for pair in doc["failure_category_mapping"]
        .as_array()
        .expect("应有映射表")
    {
        let reason = pair["reasonCode"].as_str().expect("应有 reasonCode");
        let category = pair["failureCategory"]
            .as_str()
            .expect("应有 failureCategory");
        let actual = serde_json::to_value(failure_category_for_reason_code(Some(reason)))
            .expect("应能序列化");
        assert_eq!(actual, json!(category), "映射 {reason}");
    }
    for bad in [
        None,
        Some(""),
        Some("restore_failed"),
        Some("query_failed"),
        Some("Bad Code!"),
        // 真实产生码但不证明用户移动：身份/状态不符一律降级 unknown（#174 补充）。
        Some("state_mismatch"),
        Some("identity_mismatch"),
        Some("state_changed_during_write"),
    ] {
        assert_eq!(
            failure_category_for_reason_code(bad),
            FailureCategory::Unknown,
            "未识别码应降级 unknown: {bad:?}"
        );
    }
}

#[test]
fn m3a_枚举线缆值实际序列化且往返一致() {
    let doc = fixture();
    let phases = [
        AutoFitToastPhase::Shown,
        AutoFitToastPhase::Consumed,
        AutoFitToastPhase::Expired,
        AutoFitToastPhase::Superseded,
        AutoFitToastPhase::UndoFailed,
        AutoFitToastPhase::Closed,
    ];
    assert_eq!(
        wire(&phases, |v| match v {
            AutoFitToastPhase::Shown => "shown",
            AutoFitToastPhase::Consumed => "consumed",
            AutoFitToastPhase::Expired => "expired",
            AutoFitToastPhase::Superseded => "superseded",
            AutoFitToastPhase::UndoFailed => "undo_failed",
            AutoFitToastPhase::Closed => "closed",
        }),
        fixture_strings(&doc, "enums", "autoFitToastPhase")
    );
    let categories = [
        FailureCategory::WindowClosed,
        FailureCategory::BlockedBySystem,
        FailureCategory::MovedByUser,
        FailureCategory::Unknown,
    ];
    assert_eq!(
        wire(&categories, |v| match v {
            FailureCategory::WindowClosed => "window_closed",
            FailureCategory::BlockedBySystem => "blocked_by_system",
            FailureCategory::MovedByUser => "moved_by_user",
            FailureCategory::Unknown => "unknown",
        }),
        fixture_strings(&doc, "enums", "autoFitFailureCategory")
    );
    let actions = [AutoFitHoldAction::Hold, AutoFitHoldAction::Release];
    assert_eq!(
        wire(&actions, |v| match v {
            AutoFitHoldAction::Hold => "hold",
            AutoFitHoldAction::Release => "release",
        }),
        fixture_strings(&doc, "enums", "autoFitHoldAction")
    );
    let hold_results = [
        AutoFitHoldResult::Held,
        AutoFitHoldResult::AlreadyHeld,
        AutoFitHoldResult::Released,
        AutoFitHoldResult::AlreadyReleased,
        AutoFitHoldResult::Expired,
        AutoFitHoldResult::Superseded,
        AutoFitHoldResult::AlreadyConsumed,
        AutoFitHoldResult::StaleState,
    ];
    assert_eq!(
        wire(&hold_results, |v| match v {
            AutoFitHoldResult::Held => "held",
            AutoFitHoldResult::AlreadyHeld => "already_held",
            AutoFitHoldResult::Released => "released",
            AutoFitHoldResult::AlreadyReleased => "already_released",
            AutoFitHoldResult::Expired => "expired",
            AutoFitHoldResult::Superseded => "superseded",
            AutoFitHoldResult::AlreadyConsumed => "already_consumed",
            AutoFitHoldResult::StaleState => "stale_state",
        }),
        fixture_strings(&doc, "enums", "autoFitHoldResult")
    );
    let open_results = [
        OpenMainForUndoResult::Opened,
        OpenMainForUndoResult::NotFailed,
        OpenMainForUndoResult::Expired,
        OpenMainForUndoResult::Superseded,
        OpenMainForUndoResult::StaleState,
    ];
    assert_eq!(
        wire(&open_results, |v| match v {
            OpenMainForUndoResult::Opened => "opened",
            OpenMainForUndoResult::NotFailed => "not_failed",
            OpenMainForUndoResult::Expired => "expired",
            OpenMainForUndoResult::Superseded => "superseded",
            OpenMainForUndoResult::StaleState => "stale_state",
        }),
        fixture_strings(&doc, "enums", "openMainForUndoResult")
    );
    let results = [
        UndoAutoFitToastResult::Undone,
        UndoAutoFitToastResult::UndoFailedRetryRequired,
        UndoAutoFitToastResult::AlreadyConsumed,
        UndoAutoFitToastResult::Expired,
        UndoAutoFitToastResult::Superseded,
        UndoAutoFitToastResult::StaleState,
        UndoAutoFitToastResult::Busy,
    ];
    assert_eq!(
        wire(&results, |v| match v {
            UndoAutoFitToastResult::Undone => "undone",
            UndoAutoFitToastResult::UndoFailedRetryRequired => "undo_failed_retry_required",
            UndoAutoFitToastResult::AlreadyConsumed => "already_consumed",
            UndoAutoFitToastResult::Expired => "expired",
            UndoAutoFitToastResult::Superseded => "superseded",
            UndoAutoFitToastResult::StaleState => "stale_state",
            UndoAutoFitToastResult::Busy => "busy",
        }),
        fixture_strings(&doc, "enums", "undoAutoFitToastResult")
    );
    let report_results = [
        ReportToastSurfaceEmptyResult::Hidden,
        ReportToastSurfaceEmptyResult::StillActive,
        ReportToastSurfaceEmptyResult::StaleState,
    ];
    assert_eq!(
        wire(&report_results, |v| match v {
            ReportToastSurfaceEmptyResult::Hidden => "hidden",
            ReportToastSurfaceEmptyResult::StillActive => "still_active",
            ReportToastSurfaceEmptyResult::StaleState => "stale_state",
        }),
        fixture_strings(&doc, "enums", "reportToastSurfaceEmptyResult")
    );
    let forbidden: Vec<String> = FORBIDDEN_FIELDS.iter().map(|s| (*s).to_owned()).collect();
    let fixture_forbidden: Vec<String> = doc["forbidden_fields"]
        .as_array()
        .expect("forbidden_fields 应为数组")
        .iter()
        .map(|value| value.as_str().expect("应全为字符串").to_owned())
        .collect();
    assert_eq!(forbidden, fixture_forbidden);
}
