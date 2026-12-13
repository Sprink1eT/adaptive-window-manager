//! 共享样例往返测试：同一份 contract-v1.json 与前端 TS 测试共用。
//! 任一端改字段名时，本测试（或前端测试）必红——这正是契约防漂移的目的。

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde::de::DeserializeOwned;
    use serde::Serialize;
    use serde_json::Value;

    use crate::ipc::commands::*;
    use crate::ipc::error::{contracts_compatible, IpcError, CONTRACT_VERSION};
    use crate::ipc::types::*;

    /// 样例文件相对本文件的路径：src/ipc → app/ui/src/ipc/fixtures。
    const FIXTURE: &str = include_str!("../../../ui/src/ipc/fixtures/contract-v1.json");

    fn fixture() -> Value {
        serde_json::from_str(FIXTURE).expect("共享样例应为合法 JSON")
    }

    fn roundtrip<T>(value: &Value)
    where
        T: Serialize + DeserializeOwned + std::fmt::Debug,
    {
        let typed: T = serde_json::from_value(value.clone()).expect("样例应能反序列化为契约类型");
        let back = serde_json::to_value(&typed).expect("契约类型应能序列化");
        assert_eq!(&back, value, "往返后应与样例逐值一致");
    }

    #[test]
    fn 样例契约版本与后端常量一致() {
        let doc = fixture();
        assert_eq!(doc["contract_version"], CONTRACT_VERSION);
    }

    #[test]
    fn 每个命令的请求与响应都与契约类型往返一致() {
        let doc = fixture();
        let commands = doc["commands"].as_object().expect("commands 应为对象");
        let expected: BTreeSet<&str> = [
            "ipc_handshake",
            "list_windows",
            "get_undo_state",
            "undo_last",
            "list_hotkey_bindings",
            "set_hotkey_bindings",
            "get_settings",
            "set_settings",
        ]
        .into_iter()
        .collect();
        let actual: BTreeSet<&str> = commands.keys().map(String::as_str).collect();
        assert_eq!(actual, expected, "样例命令集应与契约命令集完全一致");

        roundtrip::<HandshakeRequest>(&commands["ipc_handshake"]["request"]);
        roundtrip::<HandshakeResponse>(&commands["ipc_handshake"]["response"]);
        roundtrip::<EmptyRequest>(&commands["list_windows"]["request"]);
        roundtrip::<ListWindowsResponse>(&commands["list_windows"]["response"]);
        roundtrip::<EmptyRequest>(&commands["get_undo_state"]["request"]);
        roundtrip::<UndoState>(&commands["get_undo_state"]["response"]);
        roundtrip::<EmptyRequest>(&commands["undo_last"]["request"]);
        roundtrip::<UndoLastResponse>(&commands["undo_last"]["response"]);
        roundtrip::<EmptyRequest>(&commands["list_hotkey_bindings"]["request"]);
        roundtrip::<ListHotkeyBindingsResponse>(&commands["list_hotkey_bindings"]["response"]);
        roundtrip::<SetHotkeyBindingsRequest>(&commands["set_hotkey_bindings"]["request"]);
        roundtrip::<SetHotkeyBindingsResponse>(&commands["set_hotkey_bindings"]["response"]);
        // 回滚是同一命令的另一种成功终态，单独样例锁住其响应形状。
        roundtrip::<SetHotkeyBindingsResponse>(
            &doc["command_variants"]["set_hotkey_bindings"]["rolled_back"],
        );
        roundtrip::<EmptyRequest>(&commands["get_settings"]["request"]);
        roundtrip::<GetSettingsResponse>(&commands["get_settings"]["response"]);
        roundtrip::<SetSettingsRequest>(&commands["set_settings"]["request"]);
        roundtrip::<SetSettingsResponse>(&commands["set_settings"]["response"]);
    }

    #[test]
    fn 每个事件负载都与契约类型往返一致() {
        let doc = fixture();
        let events = doc["events"].as_object().expect("events 应为对象");
        let expected: BTreeSet<&str> = [
            crate::ipc::EVENT_WINDOWS_CHANGED,
            crate::ipc::EVENT_UNDO_STATE_CHANGED,
            crate::ipc::EVENT_OPERATION_PROGRESS,
            crate::ipc::EVENT_OPERATION_FINISHED,
        ]
        .into_iter()
        .collect();
        let actual: BTreeSet<&str> = events.keys().map(String::as_str).collect();
        assert_eq!(actual, expected, "样例事件集应与契约事件集完全一致");

        roundtrip::<WindowsChangedEvent>(&events[crate::ipc::EVENT_WINDOWS_CHANGED]);
        roundtrip::<UndoStateChangedEvent>(&events[crate::ipc::EVENT_UNDO_STATE_CHANGED]);
        roundtrip::<OperationProgressEvent>(&events[crate::ipc::EVENT_OPERATION_PROGRESS]);
        roundtrip::<OperationFinishedEvent>(&events[crate::ipc::EVENT_OPERATION_FINISHED]);
    }

    #[test]
    fn 每种错误都与契约枚举往返一致且集合完整() {
        let doc = fixture();
        let errors = doc["errors"].as_array().expect("errors 应为数组");
        let mut codes = BTreeSet::new();
        for error in errors {
            roundtrip::<IpcError>(error);
            codes.insert(error["code"].as_str().expect("错误应有 code"));
        }
        let expected: BTreeSet<&str> = [
            "not_implemented",
            "incompatible_contract",
            "invalid_argument",
            "window_not_found",
            "busy",
            "undo_empty",
            "hotkey_invalid_chord",
            "hotkey_target_duplicates",
            "hotkey_target_reserved",
            "internal",
        ]
        .into_iter()
        .collect();
        assert_eq!(codes, expected);
    }

    #[test]
    fn 热键错误码清单与契约枚举一致() {
        // 与 78 的 HotkeyError 变体同序；任一端增删码，样例必须同步改。
        let expected = [
            HotkeyErrorCode::Empty,
            HotkeyErrorCode::EmptyToken,
            HotkeyErrorCode::DuplicateModifier,
            HotkeyErrorCode::UnsupportedKey,
            HotkeyErrorCode::MultiplePrimaryKeys,
            HotkeyErrorCode::MissingPrimaryKey,
            HotkeyErrorCode::MissingModifier,
            HotkeyErrorCode::NotPersistent,
            HotkeyErrorCode::UnknownModifierBits,
            HotkeyErrorCode::UnsupportedVirtualKey,
        ];
        let doc = fixture();
        let codes: Vec<HotkeyErrorCode> = serde_json::from_value(doc["hotkey_error_codes"].clone())
            .expect("码清单应能反序列化为枚举");
        assert_eq!(codes, expected);
    }

    #[test]
    fn 不合契约的窗口样例被校验拒绝() {
        let doc = fixture();
        for sample in doc["invalid_samples"].as_array().expect("应有反例数组") {
            let window: WindowInfo =
                serde_json::from_value(sample["window"].clone()).expect("反例窗口形状应可解析");
            assert!(
                window.validate().is_err(),
                "{} 应被 validate 拒绝",
                sample["name"]
            );
        }
    }

    #[test]
    fn 版本兼容判定与样例用例集一致() {
        let doc = fixture();
        for case in doc["version_compatibility"]
            .as_array()
            .expect("应有版本用例数组")
        {
            let requested = case["requested"].as_str().expect("应有 requested");
            let available = case["available"].as_str().expect("应有 available");
            let expected = case["compatible"].as_bool().expect("应有 compatible");
            assert_eq!(
                contracts_compatible(requested, available),
                expected,
                "{requested} vs {available}"
            );
        }
    }

    #[test]
    fn 未实现命令返回类型化的未实现错误() {
        let error = list_windows(EmptyRequest {}).expect_err("应失败");
        assert_eq!(error, IpcError::not_implemented("list_windows"));
    }
}
