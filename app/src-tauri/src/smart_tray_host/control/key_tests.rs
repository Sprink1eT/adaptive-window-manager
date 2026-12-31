use super::*;

#[test]
fn only_main_may_read_or_save_an_exact_hotkey_triple() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../ui/src/ipc/fixtures/smart-tray-hotkeys-v1.json"
    ))
    .unwrap();
    for (spec, command) in [
        (&fixture["read"], READ_KEYS),
        (&fixture["write"], SAVE_KEYS),
    ] {
        assert_eq!(spec["command"], command);
        assert!(handles(command));
        let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
        for case in spec["cases"].as_array().unwrap() {
            let input = body(&case["request"]);
            assert!(parse("auto-fit-toast", command, &input).is_err());
            let parsed = parse("main", command, &input).unwrap();
            if let Request::SaveKeys {
                ref bindings,
                revision,
            } = parsed
            {
                assert_eq!(
                    case["request"],
                    json!({"bindings":bindings,"revision":revision})
                );
                assert_eq!(
                    parsed.response(case["response"]["outcome"].as_str().unwrap()),
                    case["response"]
                );
                assert_eq!(parsed.response("other"), json!({"outcome":"unavailable"}));
            } else {
                assert_eq!(parsed, Request::ReadKeys);
            }
        }
        for bad in spec["invalid_requests"].as_array().unwrap() {
            assert!(parse("main", command, &body(bad)).is_err());
        }
    }
}

#[test]
fn optional_trial_is_explicit_and_main_only() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../ui/src/ipc/fixtures/smart-tray-hotkeys-v2.json"
    ))
    .unwrap();
    for (section, command) in [("read", READ_KEYS_V2), ("write", SAVE_KEYS_V2)] {
        let spec = &fixture[section];
        assert_eq!(spec["command"], command);
        assert!(handles(command));
        let body = |value: &Value| InvokeBody::Json(json!({"request":value}));
        for bad in spec["invalid_requests"].as_array().unwrap() {
            assert!(parse("main", command, &body(bad)).is_err());
        }
        for case in spec["cases"].as_array().unwrap() {
            let request = body(case.get("request").unwrap_or(&spec["request"]));
            assert!(parse("auto-fit-toast", command, &request).is_err());
            let parsed = parse("main", command, &request).unwrap();
            if let Request::SaveKeysV2 { ref trial, .. } = parsed {
                assert_eq!(trial.is_none(), case["request"]["bindings"][0].is_object());
                assert_eq!(
                    parsed.response(case["response"]["outcome"].as_str().unwrap()),
                    case["response"]
                );
                if trial.is_none() {
                    assert!(parse("main", SAVE_KEYS, &request).is_err())
                }
            } else {
                assert_eq!(parsed, Request::ReadKeysV2);
            }
        }
    }
}
