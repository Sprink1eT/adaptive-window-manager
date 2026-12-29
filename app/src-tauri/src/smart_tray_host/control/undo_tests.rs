use super::*;

#[test]
fn undo_accepts_no_target_and_cannot_claim_restore() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../ui/src/ipc/fixtures/smart-tray-undo-v1.json"
    ))
    .unwrap();
    assert_eq!(fixture["command"], UNDO);
    assert!(handles(UNDO));
    let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
    let request = body(&fixture["request"]);
    assert!(parse("auto-fit-toast", UNDO, &request).is_err());
    let parsed = parse("main", UNDO, &request).unwrap();
    assert_eq!(parsed, Request::Undo);
    for invalid in fixture["invalid_requests"].as_array().unwrap() {
        assert!(parse("main", UNDO, &body(invalid)).is_err());
    }
    for case in fixture["cases"].as_array().unwrap() {
        let expected = &case["response"];
        assert_eq!(
            &parsed.response(expected["outcome"].as_str().unwrap()),
            expected
        );
    }
    assert_eq!(
        parsed.response("restored"),
        json!({"outcome":"unavailable"})
    );
}
