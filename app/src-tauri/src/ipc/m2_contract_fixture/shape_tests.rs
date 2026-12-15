//! M2 形状层测试：命令/事件正例不只 roundtrip，还须逐字段走 parse_* 语义校验；
//! 枚举用 wire() 实际序列化每个变体并往返（与 v1 contract_fixture 同法）。

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

use super::shapes::{
    canonical_session_id, parse_activate, parse_group, parse_group_request, parse_remove,
    parse_selection, ActivateResponse, ActivateResult, GetGroupStateResponse,
    GetSelectionStateResponse, GroupRequest, GroupSnapshot, RemoveResponse, RemoveResult,
    SelectionPhase, SelectionSnapshot,
};
use super::{fixture, fixture_strings, roundtrip};
use crate::ipc::error::{IpcError, CONTRACT_VERSION};
use crate::ipc::types::{EmptyRequest, HotkeyAction};

/// 与 v1 同源：每个变体先实际 serde 序列化断言线缆值，再反序列化往返回来。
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
fn m2_样例版本与命令事件集合锁定() {
    let doc = fixture();
    assert_eq!(doc["contract_version"], CONTRACT_VERSION);
    assert_eq!(doc["profile"], "m2-group-v1");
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
            "activate_group_member",
            "get_group_state",
            "get_selection_state",
            "remove_group_member"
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
        BTreeSet::from(["ipc://group-state-changed", "ipc://selection-state-changed"])
    );
}

fn assert_group_sample(value: &Value) {
    let parsed = parse_group(value).expect("组样例应合形状");
    assert_eq!(serde_json::to_value(&parsed).expect("应能序列化"), *value);
}

fn assert_selection_sample(value: &Value) {
    let parsed = parse_selection(value).expect("选态样例应合形状");
    assert_eq!(serde_json::to_value(&parsed).expect("应能序列化"), *value);
}

#[test]
fn m2_命令样例逐字段合形状() {
    let doc = fixture();
    roundtrip::<EmptyRequest>(&doc["commands"]["get_group_state"]["request"]);
    roundtrip::<EmptyRequest>(&doc["commands"]["get_selection_state"]["request"]);
    roundtrip::<GetGroupStateResponse>(&doc["commands"]["get_group_state"]["response"]);
    assert_group_sample(&doc["commands"]["get_group_state"]["response"]["group"]);
    roundtrip::<GetSelectionStateResponse>(&doc["commands"]["get_selection_state"]["response"]);
    assert_selection_sample(&doc["commands"]["get_selection_state"]["response"]["selection"]);
    for name in ["activate_group_member", "remove_group_member"] {
        let parsed =
            parse_group_request(&doc["commands"][name]["request"]).expect("组命令请求应合形状");
        assert_eq!(
            serde_json::to_value(&parsed).expect("应能序列化"),
            doc["commands"][name]["request"]
        );
        roundtrip::<GroupRequest>(&doc["commands"][name]["request"]);
    }
    let activate = parse_activate(&doc["commands"]["activate_group_member"]["response"])
        .expect("激活响应应合形状");
    assert_eq!(
        serde_json::to_value(&activate).expect("应能序列化"),
        doc["commands"]["activate_group_member"]["response"]
    );
    let remove = parse_remove(&doc["commands"]["remove_group_member"]["response"])
        .expect("移出响应应合形状");
    assert_eq!(
        serde_json::to_value(&remove).expect("应能序列化"),
        doc["commands"]["remove_group_member"]["response"]
    );
}

#[test]
fn m2_事件与命令变体样例合形状() {
    let doc = fixture();
    assert_group_sample(&doc["events"]["ipc://group-state-changed"]);
    roundtrip::<GroupSnapshot>(&doc["events"]["ipc://group-state-changed"]);
    assert_selection_sample(&doc["events"]["ipc://selection-state-changed"]);
    roundtrip::<SelectionSnapshot>(&doc["events"]["ipc://selection-state-changed"]);
    roundtrip::<GetGroupStateResponse>(&doc["command_variants"]["get_group_state"]["no_group"]);
    roundtrip::<GetSelectionStateResponse>(
        &doc["command_variants"]["get_selection_state"]["no_selection"],
    );
    for key in [
        "foreground_mismatch",
        "stale_state",
        "identity_unverifiable",
        "member_not_found",
        "dissolved",
        "no_group_stale_state",
    ] {
        let value = &doc["command_variants"]["activate_group_member"][key];
        parse_activate(value).unwrap_or_else(|e| panic!("activate 变体 {key} 应合形状: {e}"));
        roundtrip::<ActivateResponse>(value);
    }
    for key in [
        "dissolved",
        "stale_state",
        "member_not_found",
        "no_group_stale_state",
    ] {
        let value = &doc["command_variants"]["remove_group_member"][key];
        parse_remove(value).unwrap_or_else(|e| panic!("remove 变体 {key} 应合形状: {e}"));
        roundtrip::<RemoveResponse>(value);
    }
}

#[test]
fn m2_枚举线缆值实际序列化且往返一致() {
    let doc = fixture();
    let phases = [
        SelectionPhase::Collecting,
        SelectionPhase::Confirmed,
        SelectionPhase::Cancelled,
    ];
    assert_eq!(
        wire(&phases, |v| match v {
            SelectionPhase::Collecting => "collecting",
            SelectionPhase::Confirmed => "confirmed",
            SelectionPhase::Cancelled => "cancelled",
        }),
        fixture_strings(&doc, "enums", "selectionPhase")
    );
    let activates = [
        ActivateResult::Activated,
        ActivateResult::StaleState,
        ActivateResult::MemberNotFound,
        ActivateResult::Dissolved,
        ActivateResult::IdentityUnverifiable,
        ActivateResult::ForegroundMismatch,
    ];
    assert_eq!(
        wire(&activates, |v| match v {
            ActivateResult::Activated => "activated",
            ActivateResult::StaleState => "stale_state",
            ActivateResult::MemberNotFound => "member_not_found",
            ActivateResult::Dissolved => "dissolved",
            ActivateResult::IdentityUnverifiable => "identity_unverifiable",
            ActivateResult::ForegroundMismatch => "foreground_mismatch",
        }),
        fixture_strings(&doc, "enums", "activateResult")
    );
    let removes = [
        RemoveResult::Removed,
        RemoveResult::Dissolved,
        RemoveResult::StaleState,
        RemoveResult::MemberNotFound,
    ];
    assert_eq!(
        wire(&removes, |v| match v {
            RemoveResult::Removed => "removed",
            RemoveResult::Dissolved => "dissolved",
            RemoveResult::StaleState => "stale_state",
            RemoveResult::MemberNotFound => "member_not_found",
        }),
        fixture_strings(&doc, "enums", "removeResult")
    );
}

#[test]
fn m2_错误仅保留鉴权码() {
    let doc = fixture();
    let errors = doc["errors"].as_array().expect("errors 应为数组");
    assert_eq!(errors.len(), 1);
    for error in errors {
        roundtrip::<IpcError>(error);
        assert_eq!(error["code"], "invalid_argument");
        assert_eq!(error["reason"], "unauthorized_caller");
    }
}

#[test]
fn m2_授权矩阵笛卡尔全覆盖() {
    let doc = fixture();
    let labels = ["group-tab", "main", "other-view"];
    let actions = [
        "event:ipc://group-state-changed",
        "event:ipc://selection-state-changed",
        "command:get_group_state",
        "command:get_selection_state",
        "command:activate_group_member",
        "command:remove_group_member",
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
    assert_eq!(cases.len(), 18);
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
    assert_eq!(actual, expected, "6 动作 × 3 标签须全覆盖");
    assert_eq!(
        doc["authorization"]["authorizedCallerLabels"],
        json!(["group-tab"])
    );
    for case in cases {
        let caller = case["callerLabel"].as_str().expect("应有 callerLabel");
        assert_eq!(
            case["allowed"].as_bool().expect("应有 allowed"),
            caller == "group-tab",
            "授权矩阵: {caller}"
        );
    }
}

#[test]
fn m2_热键兼容锁定() {
    let doc = fixture();
    let production_wires: Vec<String> = [
        HotkeyAction::Fit,
        HotkeyAction::Reprobe,
        HotkeyAction::Save,
        HotkeyAction::Undo,
        HotkeyAction::CycleStack,
        HotkeyAction::CycleStackBack,
        HotkeyAction::Arrange,
        HotkeyAction::VideoFit,
        HotkeyAction::ToggleCapsule,
        HotkeyAction::OpenSettings,
    ]
    .iter()
    .map(|action| match action {
        HotkeyAction::Fit => "fit",
        HotkeyAction::Reprobe => "reprobe",
        HotkeyAction::Save => "save",
        HotkeyAction::Undo => "undo",
        HotkeyAction::CycleStack => "cycle_stack",
        HotkeyAction::CycleStackBack => "cycle_stack_back",
        HotkeyAction::Arrange => "arrange",
        HotkeyAction::VideoFit => "video_fit",
        HotkeyAction::ToggleCapsule => "toggle_capsule",
        HotkeyAction::OpenSettings => "open_settings",
    })
    .map(str::to_owned)
    .collect();
    assert_eq!(
        doc["hotkey_compatibility"]["existingActionsUnchanged"],
        json!(production_wires)
    );
    assert_eq!(doc["hotkey_compatibility"]["newActions"], json!([]));
}

#[test]
fn m2_不合形状样例被拒绝() {
    let doc = fixture();
    let canonical = canonical_session_id(&doc);
    for sample in doc["invalid_samples"].as_array().expect("应有反例数组") {
        let name = sample["name"].as_str().expect("应有 name");
        let kind = sample["kind"].as_str().expect("应有 kind");
        let rejected = match kind {
            "groupSnapshot" => parse_group(&sample["value"]).map(|_| ()),
            "selectionSnapshot" => parse_selection(&sample["value"]).map(|_| ()),
            "activateGroupMemberResponse" => parse_activate(&sample["value"]).map(|_| ()),
            "removeGroupMemberResponse" => parse_remove(&sample["value"]).map(|_| ()),
            "groupRequest" => parse_group_request(&sample["value"]).map(|_| ()),
            "groupRequestWrongSession" => parse_group_request(&sample["value"]).and_then(|req| {
                if req.session_id == canonical {
                    Ok(())
                } else {
                    Err("request.sessionId".to_owned())
                }
            }),
            other => panic!("未知 invalid kind: {other}"),
        };
        assert!(rejected.is_err(), "{name} 应被拒绝");
    }
}
