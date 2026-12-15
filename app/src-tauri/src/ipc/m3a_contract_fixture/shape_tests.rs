//! M3a 形状层测试：命令/事件正例走 parse_* 语义校验与往返；
//! 枚举用 wire() 实际序列化每个变体并往返（与 v1/M2 同法）。

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::json;

use super::shapes::{
    parse_auto_fit, parse_auto_fit_toast, parse_empty_m3a_request,
    parse_get_auto_fit_state_response, parse_get_auto_fit_toast_state_response, parse_undo_request,
    parse_undo_response, AutoFitToastPhase, GetAutoFitStateResponse, GetAutoFitToastStateResponse,
    UndoAutoFitToastRequest, UndoAutoFitToastResponse, UndoAutoFitToastResult, FORBIDDEN_FIELDS,
};
use super::{fixture, fixture_strings, roundtrip};
use crate::ipc::error::{IpcError, CONTRACT_VERSION};
use crate::ipc::types::EmptyRequest;

fn wire<T>(values: &[T], to_wire: fn(&T) -> &'static str) -> Vec<String>
where
    T: Serialize + DeserializeOwned + Clone + PartialEq + std::fmt::Debug,
{
    values
        .iter()
        .map(|v| {
            let expected = to_wire(v);
            let actual = serde_json::to_value(v).expect("枚举应能序列化");
            assert_eq!(actual, json!(expected), "{v:?} 的线缆值应与契约一致");
            let back: T = serde_json::from_value(actual).expect("枚举应能往返");
            assert_eq!(&back, v, "{v:?} 往返后应不变");
            expected.to_owned()
        })
        .collect()
}

#[test]
fn m3a_样例版本与命令事件集合锁定() {
    let doc = fixture();
    assert_eq!(doc["contract_version"], CONTRACT_VERSION);
    assert_eq!(doc["profile"], "m3a-auto-fit-v1");
    assert_eq!(doc["status"], "contract_defined_not_registered");
    let commands: BTreeSet<&str> = doc["commands"]
        .as_object()
        .expect("commands 应为对象")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        commands,
        BTreeSet::from([
            "get_auto_fit_state",
            "get_auto_fit_toast_state",
            "undo_auto_fit_toast"
        ])
    );
    let events: BTreeSet<&str> = doc["events"]
        .as_object()
        .expect("events 应为对象")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        events,
        BTreeSet::from([
            "ipc://auto-fit-state-changed",
            "ipc://auto-fit-toast-changed"
        ])
    );
}

#[test]
fn m3a_命令样例逐字段合形状() {
    let doc = fixture();
    roundtrip::<EmptyRequest>(&doc["commands"]["get_auto_fit_state"]["request"]);
    roundtrip::<EmptyRequest>(&doc["commands"]["get_auto_fit_toast_state"]["request"]);
    let state =
        parse_get_auto_fit_state_response(&doc["commands"]["get_auto_fit_state"]["response"])
            .expect("开关响应应合形状");
    assert_eq!(
        serde_json::to_value(&state).expect("应能序列化"),
        doc["commands"]["get_auto_fit_state"]["response"]
    );
    let toast = parse_get_auto_fit_toast_state_response(
        &doc["commands"]["get_auto_fit_toast_state"]["response"],
    )
    .expect("提示响应应合形状");
    assert_eq!(
        serde_json::to_value(&toast).expect("应能序列化"),
        doc["commands"]["get_auto_fit_toast_state"]["response"]
    );
    let request = parse_undo_request(&doc["commands"]["undo_auto_fit_toast"]["request"])
        .expect("撤销请求应合形状");
    assert_eq!(
        serde_json::to_value(&request).expect("应能序列化"),
        doc["commands"]["undo_auto_fit_toast"]["request"]
    );
    let response = parse_undo_response(&doc["commands"]["undo_auto_fit_toast"]["response"])
        .expect("撤销响应应合形状");
    assert_eq!(
        serde_json::to_value(&response).expect("应能序列化"),
        doc["commands"]["undo_auto_fit_toast"]["response"]
    );
}

#[test]
fn m3a_事件与命令变体样例合形状() {
    let doc = fixture();
    let snapshot =
        parse_auto_fit(&doc["events"]["ipc://auto-fit-state-changed"]).expect("应合形状");
    assert_eq!(
        serde_json::to_value(&snapshot).expect("应能序列化"),
        doc["events"]["ipc://auto-fit-state-changed"]
    );
    roundtrip::<super::shapes::AutoFitSnapshot>(&doc["events"]["ipc://auto-fit-state-changed"]);
    let toast =
        parse_auto_fit_toast(&doc["events"]["ipc://auto-fit-toast-changed"]).expect("应合形状");
    assert_eq!(
        serde_json::to_value(&toast).expect("应能序列化"),
        doc["events"]["ipc://auto-fit-toast-changed"]
    );
    roundtrip::<super::shapes::AutoFitToastSnapshot>(
        &doc["events"]["ipc://auto-fit-toast-changed"],
    );
    for value in doc["command_variants"]["get_auto_fit_state"]
        .as_object()
        .expect("应有变体")
        .values()
    {
        parse_get_auto_fit_state_response(value).unwrap_or_else(|e| panic!("变体应合形状: {e}"));
        roundtrip::<GetAutoFitStateResponse>(value);
    }
    for value in doc["command_variants"]["get_auto_fit_toast_state"]
        .as_object()
        .expect("应有变体")
        .values()
    {
        parse_get_auto_fit_toast_state_response(value)
            .unwrap_or_else(|e| panic!("变体应合形状: {e}"));
        roundtrip::<GetAutoFitToastStateResponse>(value);
    }
    for value in doc["command_variants"]["undo_auto_fit_toast"]
        .as_object()
        .expect("应有变体")
        .values()
    {
        parse_undo_response(value).unwrap_or_else(|e| panic!("变体应合形状: {e}"));
        roundtrip::<UndoAutoFitToastResponse>(value);
    }
    roundtrip::<UndoAutoFitToastRequest>(&doc["commands"]["undo_auto_fit_toast"]["request"]);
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
    ];
    assert_eq!(
        wire(&phases, |v| match v {
            AutoFitToastPhase::Shown => "shown",
            AutoFitToastPhase::Consumed => "consumed",
            AutoFitToastPhase::Expired => "expired",
            AutoFitToastPhase::Superseded => "superseded",
            AutoFitToastPhase::UndoFailed => "undo_failed",
        }),
        fixture_strings(&doc, "enums", "autoFitToastPhase")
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
    let forbidden: Vec<String> = FORBIDDEN_FIELDS.iter().map(|s| (*s).to_owned()).collect();
    let fixture_forbidden: Vec<String> = doc["forbidden_fields"]
        .as_array()
        .expect("forbidden_fields 应为数组")
        .iter()
        .map(|value| value.as_str().expect("应全为字符串").to_owned())
        .collect();
    assert_eq!(forbidden, fixture_forbidden);
}

#[test]
fn m3a_错误集合锁定() {
    let doc = fixture();
    let errors = doc["errors"].as_array().expect("errors 应为数组");
    assert_eq!(errors.len(), 2);
    for error in errors {
        roundtrip::<IpcError>(error);
    }
    assert_eq!(errors[0]["code"], "invalid_argument");
    assert_eq!(errors[0]["reason"], "unauthorized_caller");
    assert_eq!(errors[1]["code"], "not_implemented");
    assert_eq!(errors[1]["command"], "get_auto_fit_state");
}

#[test]
fn m3a_授权矩阵按动作收窄全覆盖() {
    let doc = fixture();
    let labels = ["auto-fit-toast", "main", "other-view"];
    let actions = [
        "command:get_auto_fit_state",
        "command:get_auto_fit_toast_state",
        "command:undo_auto_fit_toast",
        "event:ipc://auto-fit-state-changed",
        "event:ipc://auto-fit-toast-changed",
    ];
    let mut expected = BTreeSet::new();
    for label in labels {
        for action in actions {
            expected.insert(format!("{label}|{action}"));
        }
    }
    let cases = doc["authorization"]["cases"]
        .as_array()
        .expect("授权用例应为数组");
    assert_eq!(cases.len(), 15);
    let actual: BTreeSet<String> = cases
        .iter()
        .map(|case| {
            format!(
                "{}|{}",
                case["callerLabel"].as_str().expect("应有 callerLabel"),
                case["action"].as_str().expect("应有 action")
            )
        })
        .collect();
    assert_eq!(actual.len(), cases.len(), "授权用例不得重复");
    assert_eq!(actual, expected, "5 动作 × 3 标签须全覆盖");
    let by_action = doc["authorization"]["authorizedCallerLabelsByAction"]
        .as_object()
        .expect("应有按动作授权");
    assert_eq!(by_action["command:get_auto_fit_state"], json!(["main"]));
    assert_eq!(
        by_action["command:undo_auto_fit_toast"],
        json!(["auto-fit-toast"])
    );
    for case in cases {
        let action = case["action"].as_str().expect("应有 action");
        let caller = case["callerLabel"].as_str().expect("应有 callerLabel");
        let authorized = by_action[action]
            .as_array()
            .expect("应有授权标签数组")
            .iter()
            .any(|label| label.as_str() == Some(caller));
        assert_eq!(case["allowed"].as_bool().expect("应有 allowed"), authorized);
    }
}

#[test]
fn m3a_不合形状样例被拒绝() {
    let doc = fixture();
    for sample in doc["invalid_samples"].as_array().expect("应有反例数组") {
        let name = sample["name"].as_str().expect("应有 name");
        let kind = sample["kind"].as_str().expect("应有 kind");
        let rejected = match kind {
            "autoFitSnapshot" => parse_auto_fit(&sample["value"]).map(|_| ()),
            "autoFitToastSnapshot" => parse_auto_fit_toast(&sample["value"]).map(|_| ()),
            "undoAutoFitToastRequest" => parse_undo_request(&sample["value"]).map(|_| ()),
            "undoAutoFitToastResponse" => parse_undo_response(&sample["value"]).map(|_| ()),
            "getAutoFitToastStateResponse" => {
                parse_get_auto_fit_toast_state_response(&sample["value"]).map(|_| ())
            }
            "getAutoFitStateResponse" => {
                parse_get_auto_fit_state_response(&sample["value"]).map(|_| ())
            }
            "m3aEmptyRequest" => parse_empty_m3a_request(&sample["value"]).map(|_| ()),
            other => panic!("未知 invalid kind: {other}"),
        };
        assert!(rejected.is_err(), "{name} 应被拒绝");
    }
}
