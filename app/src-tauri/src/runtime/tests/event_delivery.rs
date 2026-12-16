//! 使用生产路由和脚本，模拟两个各有独立 listener 表的 WebView。
use super::super::logging::PrivateEvent;
use crate::ipc::auto_fit::{AUTO_FIT_TOAST_LABEL, MAIN_WINDOW_LABEL};
use crate::ipc::types::{UndoFailure, UndoPhase, UndoState, UndoStateChangedEvent};
use crate::ipc::{
    EVENT_AUTO_FIT_STATE_CHANGED, EVENT_AUTO_FIT_TOAST_CHANGED, EVENT_UNDO_STATE_CHANGED,
};
use serde_json::{json, Value};
use std::process::Command;

#[test]
fn 双窗撤销失败事件只到实际主窗() {
    assert_eq!(tauri::VERSION, "2.13.0", "升级时复核事件脚本及监听表");
    let event = UndoStateChangedEvent {
        contract_version: crate::ipc::error::CONTRACT_VERSION.into(),
        changed_at_ms: 1000,
        undo_state: UndoState {
            phase: UndoPhase::RetryRequired,
            can_undo: false,
            active_item_count: 0,
            history_depth: 0,
            failed_count: 1,
            last_failure: Some(UndoFailure {
                window_id: "window-1".into(),
                reason_code: "access_denied".into(),
            }),
        },
    };
    let mut service =
        super::super::auto_fit_toast::AutoFitToastService::new("session".into(), 1000);
    let toast = service.issue(1, 1, None, 1000, &mut Default::default());
    let switch = service.snapshot();
    let mut scripts = Vec::new();
    for message in [
        PrivateEvent::Undo(&event),
        PrivateEvent::Switch(&switch),
        PrivateEvent::Toast(&toast),
    ] {
        assert!(message.deliver(
            |label| Some(label.to_owned()),
            |label, script| {
                scripts.push((label, script));
                true
            }
        ));
    }
    let expected = [
        (MAIN_WINDOW_LABEL, EVENT_UNDO_STATE_CHANGED, json!(event)),
        (
            MAIN_WINDOW_LABEL,
            EVENT_AUTO_FIT_STATE_CHANGED,
            json!(switch),
        ),
        (
            AUTO_FIT_TOAST_LABEL,
            EVENT_AUTO_FIT_TOAST_CHANGED,
            json!(toast),
        ),
    ];
    // 连脚本也不能发到错误页面，不能靠页面自行忽略回调。
    assert_eq!(scripts.len(), expected.len());
    for ((label, script), (actual, name, _)) in scripts.iter().zip(&expected) {
        assert_eq!(label, actual);
        assert!(script.contains(name));
    }
    let output = Command::new("node")
        .args([
            "-e",
            include_str!("event_delivery.js"),
            &json!(scripts).to_string(),
        ])
        .output()
        .expect("工程测试需要 Node");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let received: Vec<(String, String, Value, u32)> =
        serde_json::from_slice(&output.stdout).unwrap();
    let mut wanted = Vec::new();
    for (label, name, payload) in expected {
        for id in if label == MAIN_WINDOW_LABEL {
            [1, 2]
        } else {
            [1, 3]
        } {
            wanted.push((label.to_owned(), name.to_owned(), payload.clone(), id));
        }
    }
    assert_eq!(received, wanted);
    assert!(
        PrivateEvent::Undo(&event).deliver(|_| None::<()>, |_, _| panic!("主窗不存在时不得改投"))
    );
}
