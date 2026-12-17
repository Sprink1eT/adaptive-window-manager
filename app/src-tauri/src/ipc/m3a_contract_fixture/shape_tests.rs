//! M3a 形状层测试：命令/事件正例走 parse_* 语义校验与往返；
//! 枚举用 wire() 实际序列化每个变体并往返（与 v1/M2 同法）。

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::json;

use super::shapes::{
    parse_auto_fit, parse_auto_fit_toast, parse_empty_m3a_request,
    parse_get_auto_fit_state_response, parse_get_auto_fit_toast_state_response, parse_hold_request,
    parse_hold_response, parse_open_main_request, parse_open_main_response,
    parse_report_toast_surface_empty_request, parse_report_toast_surface_empty_response,
    parse_undo_request, parse_undo_response, GetAutoFitStateResponse, GetAutoFitToastStateResponse,
    OpenMainForUndoRequest, OpenMainForUndoResponse, ReportToastSurfaceEmptyRequest,
    ReportToastSurfaceEmptyResponse, SetAutoFitToastHoldRequest, SetAutoFitToastHoldResponse,
    UndoAutoFitToastRequest, UndoAutoFitToastResponse,
};
use super::{fixture, fixture_strings, roundtrip, superseded};
use crate::ipc::error::{IpcError, CONTRACT_VERSION};
use crate::ipc::types::EmptyRequest;

mod enums;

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
            "open_main_for_undo",
            "report_toast_surface_empty",
            "set_auto_fit_toast_hold",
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
    let hold_request = parse_hold_request(&doc["commands"]["set_auto_fit_toast_hold"]["request"])
        .expect("悬停请求应合形状");
    assert_eq!(
        serde_json::to_value(&hold_request).expect("应能序列化"),
        doc["commands"]["set_auto_fit_toast_hold"]["request"]
    );
    // 旧悬停响应按 60 秒硬上限写成，已被 #214 作废（见增量样例 supersedes），新规则由 hover 测试对拍。
    assert!(superseded("commands").contains(&"set_auto_fit_toast_hold".to_owned()));
    assert!(
        parse_hold_response(&doc["commands"]["set_auto_fit_toast_hold"]["response"]).is_err(),
        "旧悬停响应带 held 却没有 hold，新校验器必须拒收"
    );
    let open_request = parse_open_main_request(&doc["commands"]["open_main_for_undo"]["request"])
        .expect("开主窗请求应合形状");
    assert_eq!(
        serde_json::to_value(&open_request).expect("应能序列化"),
        doc["commands"]["open_main_for_undo"]["request"]
    );
    let open_response =
        parse_open_main_response(&doc["commands"]["open_main_for_undo"]["response"])
            .expect("开主窗响应应合形状");
    assert_eq!(
        serde_json::to_value(&open_response).expect("应能序列化"),
        doc["commands"]["open_main_for_undo"]["response"]
    );
    let report_request = parse_report_toast_surface_empty_request(
        &doc["commands"]["report_toast_surface_empty"]["request"],
    )
    .expect("空面请求应合形状");
    assert_eq!(
        serde_json::to_value(&report_request).expect("应能序列化"),
        doc["commands"]["report_toast_surface_empty"]["request"]
    );
    // 全 0 水位表示本会话仅见过 toast: null 初始空态，合法。
    parse_report_toast_surface_empty_request(&json!({
        "sessionId": "session-1",
        "lastToastSeq": 0,
        "lastRevision": 0
    }))
    .expect("全 0 水位应合形状");
    let report_response = parse_report_toast_surface_empty_response(
        &doc["commands"]["report_toast_surface_empty"]["response"],
    )
    .expect("空面响应应合形状");
    assert_eq!(
        serde_json::to_value(&report_response).expect("应能序列化"),
        doc["commands"]["report_toast_surface_empty"]["response"]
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
    let dead_variants = superseded("command_variants");
    for (name, value) in doc["command_variants"]["set_auto_fit_toast_hold"]
        .as_object()
        .expect("应有变体")
    {
        if dead_variants.contains(&format!("set_auto_fit_toast_hold.{name}")) {
            continue;
        }
        parse_hold_response(value).unwrap_or_else(|e| panic!("变体 {name} 应合形状: {e}"));
        roundtrip::<SetAutoFitToastHoldResponse>(value);
    }
    for value in doc["command_variants"]["open_main_for_undo"]
        .as_object()
        .expect("应有变体")
        .values()
    {
        parse_open_main_response(value).unwrap_or_else(|e| panic!("变体应合形状: {e}"));
        roundtrip::<OpenMainForUndoResponse>(value);
    }
    for value in doc["command_variants"]["report_toast_surface_empty"]
        .as_object()
        .expect("应有变体")
        .values()
    {
        parse_report_toast_surface_empty_response(value)
            .unwrap_or_else(|e| panic!("变体应合形状: {e}"));
        roundtrip::<ReportToastSurfaceEmptyResponse>(value);
    }
    roundtrip::<ReportToastSurfaceEmptyRequest>(
        &doc["commands"]["report_toast_surface_empty"]["request"],
    );
    roundtrip::<SetAutoFitToastHoldRequest>(&doc["commands"]["set_auto_fit_toast_hold"]["request"]);
    roundtrip::<OpenMainForUndoRequest>(&doc["commands"]["open_main_for_undo"]["request"]);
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
    let labels = ["auto-fit-toast", "main", "group-tab", "other-view"];
    let actions = [
        "command:get_auto_fit_state",
        "command:get_auto_fit_toast_state",
        "command:undo_auto_fit_toast",
        "command:set_auto_fit_toast_hold",
        "command:open_main_for_undo",
        "command:report_toast_surface_empty",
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
    assert_eq!(cases.len(), 32);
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
    assert_eq!(actual, expected, "8 动作 × 4 标签须全覆盖");
    let by_action = doc["authorization"]["authorizedCallerLabelsByAction"]
        .as_object()
        .expect("应有按动作授权");
    assert_eq!(by_action["command:get_auto_fit_state"], json!(["main"]));
    assert_eq!(
        by_action["command:undo_auto_fit_toast"],
        json!(["auto-fit-toast"])
    );
    assert_eq!(
        by_action["command:report_toast_surface_empty"],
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
    let dead = superseded("invalid_samples");
    for sample in doc["invalid_samples"].as_array().expect("应有反例数组") {
        let name = sample["name"].as_str().expect("应有 name");
        if dead.contains(&name.to_owned()) {
            continue;
        }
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
            "setAutoFitToastHoldRequest" => parse_hold_request(&sample["value"]).map(|_| ()),
            "setAutoFitToastHoldResponse" => parse_hold_response(&sample["value"]).map(|_| ()),
            "openMainForUndoResponse" => parse_open_main_response(&sample["value"]).map(|_| ()),
            "reportToastSurfaceEmptyRequest" => {
                parse_report_toast_surface_empty_request(&sample["value"]).map(|_| ())
            }
            "reportToastSurfaceEmptyResponse" => {
                parse_report_toast_surface_empty_response(&sample["value"]).map(|_| ())
            }
            other => panic!("未知 invalid kind: {other}"),
        };
        assert!(rejected.is_err(), "{name} 应被拒绝");
    }
}
