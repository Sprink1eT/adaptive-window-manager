use super::*;

#[test]
fn exception_summary_requires_the_current_main_caller_and_empty_request() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../ui/src/ipc/fixtures/smart-tray-exception-actions-v1.json"
    ))
    .unwrap();
    assert_eq!(fixture["command"], READ_EXCEPTIONS);
    assert!(handles(READ_EXCEPTIONS));
    let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
    let req = body(&fixture["request"]);
    assert!(parse("auto-fit-toast", READ_EXCEPTIONS, &req).is_err());
    let read = parse("main", READ_EXCEPTIONS, &req).unwrap();
    assert_eq!(read, Request::ExceptionActions);
    assert_eq!(
        read.response("skipped"),
        json!({"temporary":"unavailable","persistent":"unavailable"})
    );
    for invalid in fixture["invalid_requests"].as_array().unwrap() {
        assert!(parse("main", READ_EXCEPTIONS, &body(invalid)).is_err());
    }
    assert!(parse(
        "main",
        READ_EXCEPTIONS,
        &InvokeBody::Json(json!({"request":{},"index":1}))
    )
    .is_err());
}

#[test]
fn only_current_main_can_ask_for_a_menu_without_targets_or_confirmations() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../ui/src/ipc/fixtures/smart-tray-rules-v1.json"
    ))
    .unwrap();
    assert_eq!(fixture["command"], RULES);
    assert!(handles(RULES));
    let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
    let req = body(&fixture["request"]);
    assert!(parse("auto-fit-toast", RULES, &req).is_err());
    let parsed = parse("main", RULES, &req).unwrap();
    assert_eq!(parsed, Request::Rules);
    for bad in fixture["invalid_requests"].as_array().unwrap() {
        assert!(parse("main", RULES, &body(bad)).is_err());
    }
    assert!(parse(
        "main",
        RULES,
        &InvokeBody::Json(json!({"request":{},"action":"remove"}))
    )
    .is_err());
    for case in fixture["cases"].as_array().unwrap() {
        assert_eq!(
            parsed.response(case["response"]["outcome"].as_str().unwrap()),
            case["response"]
        );
    }
    for invalid in fixture["invalid_responses"].as_array().unwrap() {
        assert_ne!(
            parsed.response(invalid["outcome"].as_str().unwrap_or_default()),
            *invalid
        );
    }
    assert_eq!(
        parsed.response("private.exe"),
        json!({"outcome":"unavailable"})
    );
}
