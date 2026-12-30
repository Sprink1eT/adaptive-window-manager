//! 管理窗口只读本会话的引擎报告，不能从旧托盘开关推断授权。
use super::auto_fit::{require_caller, MAIN_WINDOW_LABEL};
use super::error::{IpcError, CONTRACT_VERSION};
use serde_json::{json, Value};
use tauri::{Emitter, EventTarget, Manager};
use wm_win::tray_session::{self, Publisher, Reader};

const INVALIDATED: &str = "ipc://smart-tray-state-invalidated";

fn invalidation() -> Value {
    json!({ "contractVersion": CONTRACT_VERSION })
}

/// 只有同进程托管引擎时才把返回端交给 run_with_session。
/// 读端不持有 AppHandle，停止后仍可安全读取 unavailable。
pub fn prepare_session(app: &tauri::App) -> Publisher {
    let handle = app.handle().clone();
    let (reader, publisher) = tray_session::channel(move || {
        let _ = handle.emit_to(
            EventTarget::webview_window(MAIN_WINDOW_LABEL),
            INVALIDATED,
            invalidation(),
        );
    });
    assert!(app.manage(reader));
    publisher
}

fn check_read(caller: &str, request: &Value) -> Result<(), IpcError> {
    require_caller(caller, MAIN_WINDOW_LABEL)?;
    if !request.as_object().is_some_and(|obj| obj.is_empty()) {
        return Err(IpcError::invalid_argument(
            "request",
            "invalid_request_shape",
        ));
    }
    Ok(())
}

fn read(caller: &str, request: Value, reader: &Reader) -> Result<Value, IpcError> {
    check_read(caller, &request)?;
    Ok(json!({ "mode": reader.mode() }))
}

fn recent(result: tray_session::RecentAutomatic) -> Value {
    use tray_session::{AutomaticOutcome, RecentAutomatic};
    let (outcome, recheck) = match result {
        RecentAutomatic::Unavailable => ("unavailable", false),
        RecentAutomatic::Empty => ("none", false),
        RecentAutomatic::Recorded(row) => match row.outcome {
            AutomaticOutcome::Unchanged(_) => ("unchanged", false),
            AutomaticOutcome::Adjusted => ("adjusted", row.recheck_original),
            AutomaticOutcome::Unconfirmed => ("unconfirmed", false),
            AutomaticOutcome::Restored => ("restored", false),
        },
    };
    json!({"outcome":outcome,"recheckOriginal":recheck})
}

fn recent_detail(result: tray_session::RecentAutomatic) -> Value {
    use tray_session::{AutomaticOutcome, LastAutomatic, RecentAutomatic, UnchangedReason};
    let reason = match result {
        RecentAutomatic::Recorded(LastAutomatic {
            outcome: AutomaticOutcome::Unchanged(Some(reason)),
            ..
        }) => Some(match reason {
            UnchangedReason::SameFrame => "same_frame",
            UnchangedReason::BelowMinimum => "below_minimum",
        }),
        _ => None,
    };
    let mut value = recent(result);
    value["reason"] = json!(reason);
    value
}

#[tauri::command]
pub fn get_smart_tray_recent_detail(
    window: tauri::Window,
    request: Value,
    reader: tauri::State<'_, Reader>,
) -> Result<Value, IpcError> {
    check_read(window.label(), &request)?;
    Ok(recent_detail(reader.recent_automatic()))
}

#[tauri::command]
pub fn get_smart_tray_recent(
    window: tauri::Window,
    request: Value,
    reader: tauri::State<'_, Reader>,
) -> Result<Value, IpcError> {
    check_read(window.label(), &request)?;
    Ok(recent(reader.recent_automatic()))
}

#[tauri::command]
pub fn get_smart_tray_policy(
    window: tauri::Window,
    request: Value,
    reader: tauri::State<'_, Reader>,
) -> Result<Value, IpcError> {
    check_read(window.label(), &request)?;
    let (mode, memory) = reader.policy();
    Ok(json!({"mode":mode,"memory":memory}))
}

#[tauri::command]
pub fn get_smart_tray_state(
    window: tauri::Window,
    request: Value,
    reader: tauri::State<'_, Reader>,
) -> Result<Value, IpcError> {
    read(window.label(), request, &reader)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_is_anonymous_and_only_verified_adjustments_can_suggest_a_recheck() {
        use tray_session::{AutomaticOutcome::*, LastAutomatic, RecentAutomatic::*};
        let sample: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-recent-v1.json"
        ))
        .unwrap();
        let row = |outcome, recheck_original| {
            Recorded(LastAutomatic {
                outcome,
                recheck_original,
            })
        };
        let cases = [
            Empty,
            row(Unchanged(None), false),
            row(Adjusted, true),
            row(Adjusted, false),
            row(Unconfirmed, false),
            row(Restored, false),
            Unavailable,
        ];
        for (i, value) in cases.into_iter().enumerate() {
            assert_eq!(recent(value), sample["cases"][i]["response"]);
        }
        for bad in sample["invalid_requests"].as_array().unwrap() {
            assert!(check_read("main", bad).is_err());
        }
        assert!(check_read("auto-fit-toast", &sample["request"]).is_err());

        use tray_session::UnchangedReason::*;
        let detail: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-recent-detail-v1.json"
        ))
        .unwrap();
        assert!(check_read("main", &detail["request"]).is_ok());
        assert!(check_read("auto-fit-toast", &detail["request"]).is_err());
        for bad in detail["invalid_requests"].as_array().unwrap() {
            assert!(check_read("main", bad).is_err());
        }
        let with_reason =
            [SameFrame, BelowMinimum].map(|reason| row(Unchanged(Some(reason)), false));
        for record in with_reason {
            assert_eq!(recent(record), sample["cases"][1]["response"]);
        }
        let detailed = [&cases[..1], &with_reason, &cases[1..]].concat();
        assert_eq!(detailed.len(), detail["cases"].as_array().unwrap().len());
        for (i, record) in detailed.into_iter().enumerate() {
            let value = recent_detail(record);
            assert_eq!(value, detail["cases"][i]["response"]);
            assert!(!detail["invalid_responses"]
                .as_array()
                .unwrap()
                .contains(&value));
        }
    }

    #[test]
    fn policy_reads_do_not_accept_scope_or_identity() {
        let samples: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-memory-v1.json"
        ))
        .unwrap();
        let spec = &samples["read"];
        for input in spec["invalid_requests"].as_array().unwrap() {
            assert!(check_read("main", input).is_err());
            let err = check_read("auto-fit-toast", input).unwrap_err();
            assert_eq!(
                serde_json::to_value(err).unwrap()["reason"],
                "unauthorized_caller"
            );
        }
        assert!(check_read("main", &json!({})).is_ok());
        assert!(check_read("auto-fit-toast", &json!({})).is_err());
    }

    #[test]
    fn only_main_can_read_and_only_with_empty_object() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-state-v1.json"
        ))
        .unwrap();
        let (reader, publisher) = tray_session::channel(|| panic!("no engine"));
        drop(publisher);
        assert_eq!(fixture["event"]["name"], INVALIDATED);
        assert_eq!(fixture["event"]["payload"], invalidation());
        assert_eq!(fixture["caller"], MAIN_WINDOW_LABEL);
        assert_eq!(
            read(MAIN_WINDOW_LABEL, fixture["request"].clone(), &reader).unwrap(),
            fixture["cases"][0]["response"]
        );
        for bad in [Value::Null, json!([]), json!({"mode":"global"})] {
            assert!(read(MAIN_WINDOW_LABEL, bad.clone(), &reader).is_err());
            let err = read("auto-fit-toast", bad, &reader).unwrap_err();
            assert_eq!(
                serde_json::to_value(err).unwrap()["reason"],
                "unauthorized_caller"
            );
        }
        assert!(read("auto-fit-toast", json!({}), &reader).is_err());
    }
}
