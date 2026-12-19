//! #214 增量样例 m3a-toast-hover-v1.json 的形状层对拍（与前端 m3a-toast-hover-contract.test.ts 对应）：
//! 常量、supersedes 与旧样例互斥、命令与枚举、授权矩阵、正例接受、反例按 kind 拒绝。
//! 同一份样例既过测试内镜像校验器，也过生产类型（ipc::auto_fit），两边判定必须一致。
//! 后端算术（hold/dismiss/lease 用例）在 runtime::tests::auto_fit_toast_hover_fixture，
//! 状态场景在 state_machine；这里不做运行时断言。

use std::collections::BTreeSet;

use serde_json::Value;

use super::shapes::{
    parse_auto_fit_toast, parse_dismiss_request, parse_dismiss_response, parse_hold_response,
    parse_renew_lease_request, parse_renew_lease_response,
    parse_report_toast_surface_empty_response,
};
use super::{fixture, hover_fixture, superseded};
use crate::ipc::auto_fit::{
    reject_forbidden_fields, AutoFitAction, AutoFitToastSnapshot, DismissAutoFitToastRequest,
    DismissAutoFitToastResponse, DismissAutoFitToastResult, RenewToastSurfaceLeaseRequest,
    RenewToastSurfaceLeaseResponse, RenewToastSurfaceLeaseResult, AUTO_FIT_HOLD_PAUSE_CAP_MS,
    TOAST_FALLBACK_FLOOR_MS, TOAST_SURFACE_LEASE_GRACE_MS, TOAST_SURFACE_LEASE_INTERVAL_MAX_MS,
};
use crate::ipc::error::CONTRACT_VERSION;

/// 生产侧解析：递归拒收禁用字段 → 反序列化 → validate，与命令层同一路径。
fn production_toast(value: &Value) -> Result<AutoFitToastSnapshot, String> {
    reject_forbidden_fields(value).map_err(|error| format!("{error:?}"))?;
    let snapshot: AutoFitToastSnapshot =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    snapshot.validate().map_err(|error| format!("{error:?}"))?;
    Ok(snapshot)
}

fn production_dismiss_request(value: &Value) -> Result<(), String> {
    reject_forbidden_fields(value).map_err(|error| format!("{error:?}"))?;
    let request: DismissAutoFitToastRequest =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    request.validate().map_err(|error| format!("{error:?}"))
}

fn production_dismiss_response(value: &Value) -> Result<(), String> {
    reject_forbidden_fields(value).map_err(|error| format!("{error:?}"))?;
    let response: DismissAutoFitToastResponse =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    response.validate().map_err(|error| format!("{error:?}"))
}

fn production_lease_request(value: &Value) -> Result<(), String> {
    reject_forbidden_fields(value).map_err(|error| format!("{error:?}"))?;
    let request: RenewToastSurfaceLeaseRequest =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    request.validate().map_err(|error| format!("{error:?}"))
}

#[test]
fn hover_样例版本常量与supersedes和旧样例互斥() {
    let doc = hover_fixture();
    assert_eq!(doc["contract_version"], CONTRACT_VERSION);
    assert_eq!(doc["profile"], "m3a-toast-hover-v1");
    assert_eq!(doc["extends"], "m3a-auto-fit-v1.json");
    let constants = &doc["constants"];
    assert_eq!(constants["holdPauseCapMs"], AUTO_FIT_HOLD_PAUSE_CAP_MS);
    assert_eq!(constants["leaseGraceMs"], TOAST_SURFACE_LEASE_GRACE_MS);
    assert_eq!(
        constants["leaseIntervalMaxMs"],
        TOAST_SURFACE_LEASE_INTERVAL_MAX_MS
    );
    assert_eq!(constants["legacyFallbackFloorMs"], TOAST_FALLBACK_FLOOR_MS);
    // supersedes 里的每一项都必须真在旧样例里存在，否则就是写错名字、等于没有跳过任何东西。
    let old = fixture();
    for name in superseded("commands") {
        assert!(old["commands"].get(&name).is_some(), "旧样例无命令 {name}");
    }
    for full in superseded("command_variants") {
        let (command, variant) = full.split_once('.').expect("应为 命令.变体");
        assert!(
            old["command_variants"][command].get(variant).is_some(),
            "旧样例无变体 {full}"
        );
    }
    for (section, key) in [("invalid_samples", "name"), ("state_scenarios", "name")] {
        let present: BTreeSet<&str> = old[section]
            .as_array()
            .expect("旧样例应有该段")
            .iter()
            .filter_map(|item| item[key].as_str())
            .collect();
        for name in superseded(section) {
            assert!(present.contains(name.as_str()), "旧样例无 {section}.{name}");
        }
    }
}

#[test]
fn hover_命令集合枚举与授权矩阵锁定() {
    let doc = hover_fixture();
    let commands: BTreeSet<&str> = doc["commands"]
        .as_object()
        .expect("commands 应为对象")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        commands,
        BTreeSet::from([
            "dismiss_auto_fit_toast",
            "renew_toast_surface_lease",
            "set_auto_fit_toast_hold"
        ])
    );
    let wire = |value: &Value| value.as_array().expect("应为数组").clone();
    let dismiss_results = [
        DismissAutoFitToastResult::Dismissed,
        DismissAutoFitToastResult::AlreadyDismissed,
        DismissAutoFitToastResult::AlreadyEnded,
        DismissAutoFitToastResult::StaleState,
    ];
    // 穷尽 match 从变体生成线缆值：加变体时编译即红。
    let from_variants: Vec<Value> = dismiss_results
        .iter()
        .map(|result| {
            let name = match result {
                DismissAutoFitToastResult::Dismissed => "dismissed",
                DismissAutoFitToastResult::AlreadyDismissed => "already_dismissed",
                DismissAutoFitToastResult::AlreadyEnded => "already_ended",
                DismissAutoFitToastResult::StaleState => "stale_state",
            };
            assert_eq!(serde_json::to_value(result).unwrap(), name);
            Value::from(name)
        })
        .collect();
    assert_eq!(
        wire(&doc["enums"]["dismissAutoFitToastResult"]),
        from_variants
    );
    let lease_results = [
        RenewToastSurfaceLeaseResult::Renewed,
        RenewToastSurfaceLeaseResult::NotNeeded,
        RenewToastSurfaceLeaseResult::StaleState,
    ];
    let from_variants: Vec<Value> = lease_results
        .iter()
        .map(|result| {
            let name = match result {
                RenewToastSurfaceLeaseResult::Renewed => "renewed",
                RenewToastSurfaceLeaseResult::NotNeeded => "not_needed",
                RenewToastSurfaceLeaseResult::StaleState => "stale_state",
            };
            assert_eq!(serde_json::to_value(result).unwrap(), name);
            Value::from(name)
        })
        .collect();
    assert_eq!(
        wire(&doc["enums"]["renewToastSurfaceLeaseResult"]),
        from_variants
    );
    // 授权：2 动作 × 4 标签，逐格与生产判定一致。
    let cases = doc["authorization"]["cases"].as_array().expect("应有用例");
    assert_eq!(cases.len(), 8);
    for case in cases {
        let action = match case["action"].as_str().expect("应有 action") {
            "command:dismiss_auto_fit_toast" => AutoFitAction::DismissAutoFitToast,
            "command:renew_toast_surface_lease" => AutoFitAction::RenewToastSurfaceLease,
            other => panic!("未知动作 {other}"),
        };
        let label = case["callerLabel"].as_str().expect("应有 callerLabel");
        assert_eq!(
            action.allows(label),
            case["allowed"].as_bool().expect("应有 allowed"),
            "{action:?} @ {label}"
        );
    }
}

#[test]
fn hover_命令样例正例两边都接受并往返() {
    let doc = hover_fixture();
    let dismiss = &doc["commands"]["dismiss_auto_fit_toast"];
    parse_dismiss_request(&dismiss["request"]).expect("镜像应接受关闭请求");
    production_dismiss_request(&dismiss["request"]).expect("生产应接受关闭请求");
    parse_dismiss_response(&dismiss["response"]).expect("镜像应接受关闭响应");
    production_dismiss_response(&dismiss["response"]).expect("生产应接受关闭响应");
    let response: DismissAutoFitToastResponse =
        serde_json::from_value(dismiss["response"].clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&response).unwrap(),
        dismiss["response"]
    );
    let lease = &doc["commands"]["renew_toast_surface_lease"];
    parse_renew_lease_request(&lease["request"]).expect("镜像应接受续租请求");
    production_lease_request(&lease["request"]).expect("生产应接受续租请求");
    parse_renew_lease_response(&lease["response"]).expect("镜像应接受续租响应");
    let response: RenewToastSurfaceLeaseResponse =
        serde_json::from_value(lease["response"].clone()).expect("生产应接受续租响应");
    assert_eq!(serde_json::to_value(response).unwrap(), lease["response"]);
    let hold = &doc["commands"]["set_auto_fit_toast_hold"];
    parse_hold_response(&hold["response"]).expect("新悬停响应应带 hold");
}

#[test]
fn hover_正例快照与响应两边都接受且生产往返无损() {
    let doc = hover_fixture();
    for (name, snapshot) in doc["valid_snapshots"].as_object().expect("应有正例快照") {
        parse_auto_fit_toast(snapshot).unwrap_or_else(|e| panic!("镜像应接受 {name}: {e}"));
        let typed = production_toast(snapshot).unwrap_or_else(|e| panic!("生产应接受 {name}: {e}"));
        assert_eq!(
            &serde_json::to_value(&typed).unwrap(),
            snapshot,
            "{name} 往返后应与样例逐值一致"
        );
    }
    for sample in doc["valid_responses"].as_array().expect("应有正例响应") {
        let name = sample["name"].as_str().expect("应有 name");
        let value = &sample["value"];
        match sample["kind"].as_str().expect("应有 kind") {
            "reportToastSurfaceEmptyResponse" => parse_report_toast_surface_empty_response(value)
                .map(|_| ())
                .unwrap_or_else(|e| panic!("镜像应接受 {name}: {e}")),
            "dismissAutoFitToastResponse" => {
                parse_dismiss_response(value).unwrap_or_else(|e| panic!("镜像应接受 {name}: {e}"));
                production_dismiss_response(value)
                    .unwrap_or_else(|e| panic!("生产应接受 {name}: {e}"));
                let typed: DismissAutoFitToastResponse =
                    serde_json::from_value(value.clone()).unwrap();
                assert_eq!(&serde_json::to_value(typed).unwrap(), value, "{name}");
            }
            other => panic!("未知 valid kind: {other}"),
        }
    }
}

#[test]
fn hover_反例按kind两边都拒绝() {
    let doc = hover_fixture();
    let mut mirror_accepted = Vec::new();
    let mut production_accepted = Vec::new();
    for sample in doc["invalid_samples"].as_array().expect("应有反例") {
        let name = sample["name"].as_str().expect("应有 name");
        let value = &sample["value"];
        // (镜像是否拒绝, 生产是否拒绝：None 表示生产侧没有对应类型，只测镜像)
        let (mirror, production): (Result<(), String>, Option<Result<(), String>>) =
            match sample["kind"].as_str().expect("应有 kind") {
                "autoFitToastSnapshot" => (
                    parse_auto_fit_toast(value).map(|_| ()),
                    Some(production_toast(value).map(|_| ())),
                ),
                "setAutoFitToastHoldResponse" => (parse_hold_response(value).map(|_| ()), None),
                "dismissAutoFitToastRequest" => (
                    parse_dismiss_request(value).map(|_| ()),
                    Some(production_dismiss_request(value)),
                ),
                "dismissAutoFitToastResponse" => (
                    parse_dismiss_response(value).map(|_| ()),
                    Some(production_dismiss_response(value)),
                ),
                "renewToastSurfaceLeaseRequest" => (
                    parse_renew_lease_request(value).map(|_| ()),
                    Some(production_lease_request(value)),
                ),
                "renewToastSurfaceLeaseResponse" => {
                    (parse_renew_lease_response(value).map(|_| ()), None)
                }
                "reportToastSurfaceEmptyResponse" => (
                    parse_report_toast_surface_empty_response(value).map(|_| ()),
                    None,
                ),
                other => panic!("未知 invalid kind: {other}"),
            };
        if mirror.is_ok() {
            mirror_accepted.push(name);
        }
        if production.is_some_and(|result| result.is_ok()) {
            production_accepted.push(name);
        }
    }
    assert!(
        mirror_accepted.is_empty() && production_accepted.is_empty(),
        "镜像应拒绝：{mirror_accepted:?}；生产类型应拒绝：{production_accepted:?}"
    );
}

#[test]
fn 重连及续租代次增量样例生产形状对拍() {
    use crate::ipc::auto_fit::{GetAutoFitToastStateRequest, GetAutoFitToastStateResponse};
    let doc = hover_fixture();
    for case in doc["reconnect_cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case.get("response").is_some())
    {
        let request: GetAutoFitToastStateRequest =
            serde_json::from_value(case["request"].clone()).unwrap();
        request.validate().unwrap();
        assert_eq!(
            request.surface_epoch.as_deref(),
            case["request"]["surfaceEpoch"].as_str()
        );
        let value = &case["response"];
        reject_forbidden_fields(value).unwrap();
        let response: GetAutoFitToastStateResponse = serde_json::from_value(value.clone()).unwrap();
        if let Some(toast) = &response.toast {
            toast.validate().unwrap();
        }
        if let Some(failures) = &response.retained_failures {
            for toast in failures {
                toast.validate().unwrap();
            }
        }
        assert_eq!(serde_json::to_value(&response).unwrap(), *value);
    }
    for case in doc["surface_epoch_lease_cases"].as_array().unwrap() {
        let expected = case["result"] != "invalid_argument";
        assert_eq!(
            production_lease_request(&case["request"]).is_ok(),
            expected,
            "{}",
            case["name"]
        );
        assert_eq!(
            parse_renew_lease_request(&case["request"]).is_ok(),
            expected,
            "{}",
            case["name"]
        );
    }
    for case in doc["surface_epoch_query_cases"].as_array().unwrap() {
        let parsed = serde_json::from_value::<GetAutoFitToastStateRequest>(case["request"].clone())
            .ok()
            .and_then(|v| v.validate().ok());
        assert_eq!(
            parsed.is_some(),
            case["result"] != "invalid_argument",
            "{}",
            case["name"]
        );
    }
}

#[test]
fn 空面代次样例生产请求形状对拍() {
    use crate::ipc::auto_fit::ReportToastSurfaceEmptyRequest;
    for case in hover_fixture()["surface_epoch_empty_cases"]
        .as_array()
        .unwrap()
    {
        let mut request =
            serde_json::json!({"sessionId":"session-1","lastToastSeq":1,"lastRevision":2});
        if let Some(epoch) = case.get("surfaceEpoch") {
            request["surfaceEpoch"] = epoch.clone();
        }
        let parsed = serde_json::from_value::<ReportToastSurfaceEmptyRequest>(request)
            .ok()
            .and_then(|request| request.validate().ok());
        assert_eq!(
            parsed.is_some(),
            case["result"] != "invalid_argument",
            "{}",
            case["name"]
        );
    }
}
