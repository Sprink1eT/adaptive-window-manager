//! #214 增量样例的后端算术对拍：hold_cases / dismiss_cases / lease_cases 逐条喂给真实提示服务，
//! 响应与发射的快照必须与样例逐值一致。纯逻辑（时刻注入），不碰 Tauri 与 Win32。

use serde_json::Value;

use super::super::auto_fit_toast::{AutoFitToastService, ToastEffects, ToastRecord};
use crate::ipc::auto_fit::{
    AutoFitHoldAction, AutoFitToastSnapshot, DismissAutoFitToastRequest,
    RenewToastSurfaceLeaseRequest, SetAutoFitToastHoldRequest,
};

const HOVER_FIXTURE: &str = include_str!("../../../../ui/src/ipc/fixtures/m3a-toast-hover-v1.json");

fn doc() -> Value {
    serde_json::from_str(HOVER_FIXTURE).expect("增量样例应为合法 JSON")
}

fn snapshot(value: &Value) -> AutoFitToastSnapshot {
    let snapshot: AutoFitToastSnapshot =
        serde_json::from_value(value.clone()).expect("样例快照应能反序列化");
    snapshot.validate().expect("样例快照应合不变量");
    snapshot
}

/// 服务里只放样例给定的那一张卡（绑定组恒为 1），会话固定 session-1。
fn service_with(before: &Value) -> AutoFitToastService {
    let mut service = AutoFitToastService::new("session-1".to_owned(), 1_760_000_000_000);
    if !before.is_null() {
        let snapshot = snapshot(before);
        service.latest_id = Some(snapshot.toast_id.clone());
        service.records.insert(
            snapshot.toast_id.clone(),
            ToastRecord {
                snapshot,
                bound_group: 1,
            },
        );
    }
    service
}

fn as_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("应能序列化")
}

#[test]
fn hold_用例逐条与样例一致() {
    let doc = doc();
    for case in doc["hold_cases"].as_array().expect("应有 hold_cases") {
        let name = case["name"].as_str().expect("应有 name");
        let before = snapshot(&case["before"]);
        let mut service = service_with(&case["before"]);
        let mut effects = ToastEffects::default();
        let request = SetAutoFitToastHoldRequest {
            session_id: before.session_id.clone(),
            toast_id: before.toast_id.clone(),
            undo_token: before.undo_token.clone(),
            expected_revision: before.revision,
            action: match case["action"].as_str().expect("应有 action") {
                "hold" => AutoFitHoldAction::Hold,
                "release" => AutoFitHoldAction::Release,
                other => panic!("{name}: 未知 action {other}"),
            },
        };
        let now = case["nowMs"].as_u64().expect("应有 nowMs");
        let response = service.set_hold(&request, now, &mut effects);
        assert_eq!(as_value(&response.result), case["result"], "{name}: result");
        assert_eq!(as_value(&response.toast), case["after"], "{name}: after");
        // 修订变化的用例必须恰好发射一条同值快照；幂等用例不发伪变化。
        let changed = response
            .toast
            .as_ref()
            .is_some_and(|t| t.revision != before.revision);
        let emitted: Vec<Value> = effects.emits.iter().map(as_value).collect();
        if changed {
            assert_eq!(emitted, vec![case["after"].clone()], "{name}: emits");
        } else {
            assert!(emitted.is_empty(), "{name}: 幂等不应发射");
        }
    }
}

#[test]
fn dismiss_用例逐条与样例一致() {
    let doc = doc();
    for case in doc["dismiss_cases"].as_array().expect("应有 dismiss_cases") {
        let name = case["name"].as_str().expect("应有 name");
        let mut service = service_with(&case["before"]);
        let request: DismissAutoFitToastRequest =
            serde_json::from_value(case["request"].clone()).expect("请求应合形状");
        request.validate().expect("请求应合形状");
        let now = case["nowMs"].as_u64().expect("应有 nowMs");
        let mut effects = ToastEffects::default();
        let response = service.dismiss_toast(&request, now, &mut effects);
        assert_eq!(as_value(&response), case["response"], "{name}: response");
        response
            .validate()
            .unwrap_or_else(|e| panic!("{name}: 响应应合耦合表 {e:?}"));
        let dismissed_now = case["response"]["result"] == "dismissed";
        let emitted: Vec<Value> = effects.emits.iter().map(as_value).collect();
        if dismissed_now {
            assert_eq!(
                emitted,
                vec![case["response"]["toast"].clone()],
                "{name}: emits"
            );
        } else {
            assert!(emitted.is_empty(), "{name}: 非生效结果不应发射");
        }
    }
}

/// 按样例状态搭服务：latest 水位 [seq, rev]；有兜底截止则最新一轮已落到可隐藏的终态，
/// 否则最新一轮仍是展示中的 shown。
fn lease_service(state: &Value) -> AutoFitToastService {
    let seq = state["latest"][0].as_u64().expect("latest seq");
    let revision = state["latest"][1].as_u64().expect("latest revision");
    let armed = !state["fallbackDeadlineMs"].is_null();
    let before = serde_json::json!({
        "contractVersion": "1.0.0",
        "sessionId": "session-1",
        "toastId": format!("toast-{seq}"),
        "toastSeq": seq,
        "undoToken": format!("undo-token-toast-{seq}"),
        "revision": revision,
        "phase": if armed { "expired" } else { "shown" },
        "held": false,
        "issuedAtMs": 1_760_000_001_000_u64,
        "expiresAtMs": 1_760_000_011_000_u64,
        "affectedCount": 1,
        "changedAtMs": 1_760_000_011_000_u64,
    });
    let mut service = service_with(&before);
    service.toast_surface_created(
        "11111111111111111111111111111111".into(),
        1000,
        &mut ToastEffects::default(),
    );
    if armed {
        service.arm_fallback_for_test(state["fallbackDeadlineMs"].as_u64().expect("deadline"));
    }
    service
}

#[test]
fn lease_用例逐条与样例一致() {
    let doc = doc();
    for case in doc["lease_cases"].as_array().expect("应有 lease_cases") {
        let name = case["name"].as_str().expect("应有 name");
        let mut service = lease_service(&case["state"]);
        let now = case["nowMs"].as_u64().expect("应有 nowMs");
        let mut effects = ToastEffects::default();
        if !case["request"].is_null() {
            let request: RenewToastSurfaceLeaseRequest =
                serde_json::from_value(case["request"].clone()).expect("请求应合形状");
            request.validate().expect("请求应合形状");
            let before = service.fallback_deadline_for_test();
            let response = service.renew_toast_surface_lease(&request, now, &mut effects);
            assert_eq!(as_value(&response.result), case["result"], "{name}: result");
            // 只有截止真被推迟时才另起看护；绝不提前。
            let after = service.fallback_deadline_for_test();
            assert!(after >= before, "{name}: 续租只推迟、不提前");
            assert_eq!(
                effects.fallback.is_some(),
                after != before,
                "{name}: 看护调度"
            );
            assert!(effects.emits.is_empty(), "{name}: 续租不改相位、不发快照");
        }
        assert_eq!(
            service.fallback_deadline_for_test(),
            case["fallbackDeadlineAfterMs"].as_u64(),
            "{name}: 续租后截止"
        );
        if case["fallbackFires"] == true {
            assert!(
                service.fallback_fires_for_test(now),
                "{name}: 失联后兜底应隐藏"
            );
            assert!(
                !service.fallback_fires_for_test(now - 1),
                "{name}: 未到点不得隐藏"
            );
        }
    }
}
