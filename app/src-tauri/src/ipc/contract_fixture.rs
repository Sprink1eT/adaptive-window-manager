//! 共享样例往返测试：同一份 contract-v1.json 与前端 TS 测试共用。
//! 任一端改字段名或增删枚举值时，本测试（或前端测试）必红——这是契约防漂移的目的。

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde::de::DeserializeOwned;
    use serde::Serialize;
    use serde_json::{json, Value};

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

    fn fixture_strings(doc: &Value, key: &str) -> Vec<String> {
        doc["enums"][key]
            .as_array()
            .unwrap_or_else(|| panic!("enums.{key} 应为数组"))
            .iter()
            .map(|v| {
                v.as_str()
                    .unwrap_or_else(|| panic!("enums.{key} 应全为字符串"))
                    .to_owned()
            })
            .collect()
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
            "retry_undo",
            "abandon_undo",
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
        roundtrip::<EmptyRequest>(&commands["retry_undo"]["request"]);
        roundtrip::<RetryUndoResponse>(&commands["retry_undo"]["response"]);
        roundtrip::<EmptyRequest>(&commands["abandon_undo"]["request"]);
        roundtrip::<AbandonUndoResponse>(&commands["abandon_undo"]["response"]);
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
    fn 样例中的撤销与热键响应满足自身不变量() {
        let doc = fixture();
        let undo: UndoState =
            serde_json::from_value(doc["commands"]["get_undo_state"]["response"].clone())
                .expect("应能解析");
        undo.validate().expect("样例状态应自洽");
        let retry: RetryUndoResponse =
            serde_json::from_value(doc["commands"]["retry_undo"]["response"].clone())
                .expect("应能解析");
        retry.undo_state.validate().expect("重试响应应自洽");
        let abandon: AbandonUndoResponse =
            serde_json::from_value(doc["commands"]["abandon_undo"]["response"].clone())
                .expect("应能解析");
        abandon.undo_state.validate().expect("放弃响应应自洽");
        let applied: SetHotkeyBindingsResponse =
            serde_json::from_value(doc["commands"]["set_hotkey_bindings"]["response"].clone())
                .expect("应能解析");
        applied.validate().expect("applied 样例应自洽");
        let rolled: SetHotkeyBindingsResponse = serde_json::from_value(
            doc["command_variants"]["set_hotkey_bindings"]["rolled_back"].clone(),
        )
        .expect("应能解析");
        rolled.validate().expect("rolled_back 样例应自洽");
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

        let progress: OperationProgressEvent =
            serde_json::from_value(events[crate::ipc::EVENT_OPERATION_PROGRESS].clone())
                .expect("应能解析");
        progress.validate().expect("进度样例应自洽");
        let finished: OperationFinishedEvent =
            serde_json::from_value(events[crate::ipc::EVENT_OPERATION_FINISHED].clone())
                .expect("应能解析");
        finished.validate().expect("终态样例应自洽");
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
        let expected_strings = fixture_strings(&doc, "errorCode");
        let expected: BTreeSet<&str> = expected_strings.iter().map(String::as_str).collect();
        let actual: BTreeSet<&str> = codes;
        assert_eq!(actual, expected, "错误码集合应与 enums.errorCode 一致");
    }

    /// 每个枚举用穷尽 match 生成期望线缆值与样例 enums 段比对：
    /// 给枚举加一个变体时 match 立刻不穷尽、编译变红；改 serde rename 时
    /// 序列化值与期望不符、断言变红（期望与实际都过一遍才算数）。
    #[test]
    fn 每个枚举的全部取值都与样例清单一致() {
        fn wire<T>(values: &[T], to_wire: fn(&T) -> &'static str) -> Vec<String>
        where
            T: Serialize + std::fmt::Debug,
        {
            values
                .iter()
                .map(|v| {
                    let expected = to_wire(v);
                    let actual = serde_json::to_value(v).expect("枚举应能序列化");
                    assert_eq!(actual, json!(expected), "{v:?} 的线缆值应与契约一致");
                    expected.to_owned()
                })
                .collect()
        }
        let doc = fixture();

        const WINDOW_STATES: [WindowState; 3] = [
            WindowState::Normal,
            WindowState::Minimized,
            WindowState::Maximized,
        ];
        assert_eq!(
            wire(&WINDOW_STATES, |v| match v {
                WindowState::Normal => "normal",
                WindowState::Minimized => "minimized",
                WindowState::Maximized => "maximized",
            }),
            fixture_strings(&doc, "windowState")
        );

        const UNDO_PHASES: [UndoPhase; 4] = [
            UndoPhase::Idle,
            UndoPhase::Pending,
            UndoPhase::Restoring,
            UndoPhase::RetryRequired,
        ];
        assert_eq!(
            wire(&UNDO_PHASES, |v| match v {
                UndoPhase::Idle => "idle",
                UndoPhase::Pending => "pending",
                UndoPhase::Restoring => "restoring",
                UndoPhase::RetryRequired => "retry_required",
            }),
            fixture_strings(&doc, "undoPhase")
        );

        const HOTKEY_ACTIONS: [HotkeyAction; 10] = [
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
        ];
        assert_eq!(
            wire(&HOTKEY_ACTIONS, |v| match v {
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
            }),
            fixture_strings(&doc, "hotkeyAction")
        );

        const HOTKEY_ERROR_CODES: [HotkeyErrorCode; 10] = [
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
        assert_eq!(
            wire(&HOTKEY_ERROR_CODES, |v| match v {
                HotkeyErrorCode::Empty => "empty",
                HotkeyErrorCode::EmptyToken => "empty_token",
                HotkeyErrorCode::DuplicateModifier => "duplicate_modifier",
                HotkeyErrorCode::UnsupportedKey => "unsupported_key",
                HotkeyErrorCode::MultiplePrimaryKeys => "multiple_primary_keys",
                HotkeyErrorCode::MissingPrimaryKey => "missing_primary_key",
                HotkeyErrorCode::MissingModifier => "missing_modifier",
                HotkeyErrorCode::NotPersistent => "not_persistent",
                HotkeyErrorCode::UnknownModifierBits => "unknown_modifier_bits",
                HotkeyErrorCode::UnsupportedVirtualKey => "unsupported_virtual_key",
            }),
            fixture_strings(&doc, "hotkeyErrorCode")
        );

        const BACKGROUNDS: [WindowBackground; 4] = [
            WindowBackground::Mica,
            WindowBackground::MicaAlt,
            WindowBackground::Acrylic,
            WindowBackground::Solid,
        ];
        assert_eq!(
            wire(&BACKGROUNDS, |v| match v {
                WindowBackground::Mica => "mica",
                WindowBackground::MicaAlt => "mica_alt",
                WindowBackground::Acrylic => "acrylic",
                WindowBackground::Solid => "solid",
            }),
            fixture_strings(&doc, "windowBackground")
        );

        const MOTION_LEVELS: [MotionLevel; 3] =
            [MotionLevel::Off, MotionLevel::Reduced, MotionLevel::Full];
        assert_eq!(
            wire(&MOTION_LEVELS, |v| match v {
                MotionLevel::Off => "off",
                MotionLevel::Reduced => "reduced",
                MotionLevel::Full => "full",
            }),
            fixture_strings(&doc, "motionLevel")
        );

        const PHASES: [OperationPhase; 3] = [
            OperationPhase::Started,
            OperationPhase::Running,
            OperationPhase::Finishing,
        ];
        assert_eq!(
            wire(&PHASES, |v| match v {
                OperationPhase::Started => "started",
                OperationPhase::Running => "running",
                OperationPhase::Finishing => "finishing",
            }),
            fixture_strings(&doc, "operationPhase")
        );

        const OUTCOMES: [OperationOutcome; 3] = [
            OperationOutcome::Succeeded,
            OperationOutcome::Failed,
            OperationOutcome::Cancelled,
        ];
        assert_eq!(
            wire(&OUTCOMES, |v| match v {
                OperationOutcome::Succeeded => "succeeded",
                OperationOutcome::Failed => "failed",
                OperationOutcome::Cancelled => "cancelled",
            }),
            fixture_strings(&doc, "operationOutcome")
        );

        const APPLY_OUTCOMES: [HotkeyApplyOutcome; 3] = [
            HotkeyApplyOutcome::Applied,
            HotkeyApplyOutcome::RolledBack,
            HotkeyApplyOutcome::RollbackFailed,
        ];
        assert_eq!(
            wire(&APPLY_OUTCOMES, |v| match v {
                HotkeyApplyOutcome::Applied => "applied",
                HotkeyApplyOutcome::RolledBack => "rolled_back",
                HotkeyApplyOutcome::RollbackFailed => "rollback_failed",
            }),
            fixture_strings(&doc, "hotkeyApplyOutcome")
        );

        // 错误码：对每个变体做穷尽 match 取 code（加变体时此处编译即红）。
        let all_errors = [
            IpcError::not_implemented("x"),
            IpcError::incompatible_contract("1.0.0", "2.0.0"),
            IpcError::invalid_argument("f", "r"),
            IpcError::window_not_found("win-0"),
            IpcError::busy("undo_in_progress"),
            IpcError::undo_empty(),
            IpcError::hotkey_invalid_chord(HotkeyAction::Fit, "x", HotkeyErrorCode::Empty),
            IpcError::hotkey_target_duplicates(vec![]),
            IpcError::hotkey_target_reserved(vec![]),
            IpcError::internal(),
        ];
        let codes: Vec<String> = all_errors
            .iter()
            .map(|e| {
                let expected = match e {
                    IpcError::NotImplemented { .. } => "not_implemented",
                    IpcError::IncompatibleContract { .. } => "incompatible_contract",
                    IpcError::InvalidArgument { .. } => "invalid_argument",
                    IpcError::WindowNotFound { .. } => "window_not_found",
                    IpcError::Busy { .. } => "busy",
                    IpcError::UndoEmpty { .. } => "undo_empty",
                    IpcError::HotkeyInvalidChord { .. } => "hotkey_invalid_chord",
                    IpcError::HotkeyTargetDuplicates { .. } => "hotkey_target_duplicates",
                    IpcError::HotkeyTargetReserved { .. } => "hotkey_target_reserved",
                    IpcError::Internal { .. } => "internal",
                };
                let wire = serde_json::to_value(e).expect("错误应能序列化");
                assert_eq!(wire["code"], json!(expected), "错误码线缆值应与契约一致");
                expected.to_owned()
            })
            .collect();
        assert_eq!(codes, fixture_strings(&doc, "errorCode"));
    }

    #[test]
    fn 不合契约的样例被两端同源的校验拒绝() {
        let doc = fixture();
        for sample in doc["invalid_samples"].as_array().expect("应有反例数组") {
            let name = sample["name"].as_str().expect("应有 name");
            // 隐私窗带标题在两端处置不同但都保隐私：Rust 入站反序列化直接抹掉标题
            // （此后 validate 通过、title() 为 None），TS 校验器整批拒收。
            if name == "private-window-with-title" {
                let window: WindowInfo =
                    serde_json::from_value(sample["value"].clone()).expect("隐私窗应能入站解析");
                assert_eq!(window.title(), None, "入站必须抹掉隐私标题");
                continue;
            }
            let kind = sample["kind"].as_str().expect("应有 kind");
            let value = &sample["value"];
            let rejected = match kind {
                "window" => serde_json::from_value::<WindowInfo>(value.clone())
                    .map(|w| w.validate())
                    .unwrap_or_else(|_| Err(IpcError::internal())),
                "undoState" => serde_json::from_value::<UndoState>(value.clone())
                    .map(|s| s.validate())
                    .unwrap_or_else(|_| Err(IpcError::internal())),
                "operationProgress" => {
                    serde_json::from_value::<OperationProgressEvent>(value.clone())
                        .map(|e| e.validate())
                        .unwrap_or_else(|_| Err(IpcError::internal()))
                }
                "operationFinished" => {
                    serde_json::from_value::<OperationFinishedEvent>(value.clone())
                        .map(|e| e.validate())
                        .unwrap_or_else(|_| Err(IpcError::internal()))
                }
                "setHotkeyBindingsResponse" => {
                    serde_json::from_value::<SetHotkeyBindingsResponse>(value.clone())
                        .map(|r| r.validate())
                        .unwrap_or_else(|_| Err(IpcError::internal()))
                }
                other => panic!("未知 invalid kind: {other}"),
            };
            assert!(rejected.is_err(), "{name} 应被拒绝");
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
        let error = list_windows_for("main", json!({})).expect_err("应失败");
        assert_eq!(error, IpcError::not_implemented("list_windows"));
    }

    #[test]
    fn 窗口与快捷键只认框架的主窗标签且先于解析() {
        let denied = IpcError::invalid_argument("caller", "unauthorized_caller");
        for label in ["auto-fit-toast", "other", ""] {
            for value in [json!({}), json!({"caller": "main"}), Value::Null] {
                assert_eq!(list_windows_for(label, value.clone()).unwrap_err(), denied);
                assert_eq!(parse_main_empty(label, value).unwrap_err(), denied);
            }
            for value in [json!({"bindings": []}), Value::Null] {
                assert_eq!(
                    parse_set_hotkey_bindings_request(label, value).unwrap_err(),
                    denied
                );
            }
        }
        parse_main_empty("main", json!({})).unwrap();
        parse_set_hotkey_bindings_request("main", json!({"bindings": []})).unwrap();
    }

    #[test]
    fn 请求形状不合时命令体内转成统一错误() {
        // 表外动作枚举值：框架若直接反序列化会回字符串，命令体必须收敛为统一错误。
        let bad = json!({ "bindings": [{ "action": "foo", "chord": "Ctrl+Alt+F" }] });
        let error = parse_set_hotkey_bindings_request("main", bad).expect_err("应失败");
        assert_eq!(
            error,
            IpcError::invalid_argument("request", "invalid_request_shape")
        );
        // 同一动作重复出现是形状层错误，字段指向 bindings。
        let dup = json!({
            "bindings": [
                { "action": "fit", "chord": "Ctrl+Alt+F" },
                { "action": "fit", "chord": "Ctrl+Alt+G" }
            ]
        });
        let error = parse_set_hotkey_bindings_request("main", dup).expect_err("应失败");
        assert_eq!(
            error,
            IpcError::invalid_argument("bindings", "duplicate_action")
        );
    }

    #[test]
    fn 事件版本违规以统一形状报告() {
        use crate::ipc::error::{validate_event_version, ContractViolationReason};
        assert!(validate_event_version("ipc://windows-changed", "1.2.0").is_ok());
        let violation =
            validate_event_version("ipc://windows-changed", "2.0.0").expect_err("主版本不合应违规");
        assert_eq!(violation.field, "contractVersion");
        assert_eq!(
            violation.reason_code,
            ContractViolationReason::IncompatibleVersion
        );
    }

    #[test]
    fn 隐私窗构造与序列化双层强制() {
        let base = WindowInfoInput {
            window_id: "win-1".into(),
            app_id: "wechat.exe".into(),
            app_name: "微信".into(),
            icon_ref: None,
            visible_bounds: None,
            monitor_id: None,
            dpi: 96,
            window_state: WindowState::Normal,
            is_private: true,
            title: Some("不应外泄".into()),
        };
        assert!(WindowInfo::try_new(base.clone()).is_err(), "构造应拒绝");
        // 就算绕开构造（反序列化路径），序列化也必须把标题抹成 null。
        let sneaky: WindowInfo = serde_json::from_value(json!({
            "windowId": "win-1", "appId": "wechat.exe", "appName": "微信",
            "iconRef": null, "visibleBounds": null, "monitorId": null,
            "dpi": 96, "windowState": "normal", "isPrivate": true,
            "title": "不应外泄"
        }))
        .expect("应能解析");
        let wire = serde_json::to_value(&sneaky).expect("应能序列化");
        assert_eq!(wire["title"], Value::Null, "序列化兜底必须抹掉隐私标题");
        // 复审 N-1：反序列化得到的隐私窗，title() 与 Clone 后都必须读不到标题。
        assert_eq!(sneaky.title(), None, "反序列化隐私窗的 title() 必须为 None");
        assert_eq!(sneaky.clone().title(), None, "Clone 后仍必须为 None");
        let debug = format!("{sneaky:?}");
        assert!(!debug.contains("不应外泄"), "Debug 不得含标题原文: {debug}");
        // 非隐私窗的标题同样不进 Debug 日志（占位符输出），但 title() 正常返回。
        let plain = WindowInfo::try_new(WindowInfoInput {
            window_id: "win-2".into(),
            app_id: "notepad.exe".into(),
            app_name: "记事本".into(),
            icon_ref: None,
            visible_bounds: None,
            monitor_id: None,
            dpi: 96,
            window_state: WindowState::Normal,
            is_private: false,
            title: Some("虚构标题不应进日志".into()),
        })
        .expect("非隐私窗应能构造");
        assert_eq!(plain.title(), Some("虚构标题不应进日志"));
        let debug = format!("{plain:?}");
        assert!(debug.contains("<redacted>"), "Debug 应输出占位符: {debug}");
        assert!(
            !debug.contains("虚构标题不应进日志"),
            "Debug 不得含标题原文: {debug}"
        );
        // 输入包被打印时同样不得带出标题。
        let input_debug = format!("{:?}", base);
        assert!(
            !input_debug.contains("不应外泄"),
            "输入包 Debug 不得含标题: {input_debug}"
        );
    }
}
