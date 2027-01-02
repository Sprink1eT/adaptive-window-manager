use super::*;

#[test]
fn login_requires_exact_requests_from_main_and_limits_replies() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../ui/src/ipc/fixtures/smart-tray-login-v1.json"
    ))
    .unwrap();
    assert_eq!(fixture["status"], "registered_in_smart_tray_host");
    for (spec, command) in [(&fixture["read"], READ_LOGIN), (&fixture["write"], LOGIN)] {
        assert_eq!(spec["command"], command);
        assert!(handles(command));
        let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
        for case in spec["cases"].as_array().unwrap() {
            let input = body(&case["request"]);
            assert!(parse("auto-fit-toast", command, &input).is_err());
            let parsed = parse("main", command, &input).unwrap();
            if let Request::Login(enabled, revision) = parsed {
                assert_eq!(
                    case["request"],
                    json!({"enabled":enabled,"revision":revision})
                );
                assert_eq!(
                    parsed.response(case["response"]["outcome"].as_str().unwrap()),
                    case["response"]
                );
                assert_eq!(
                    parsed.response("accepted"),
                    json!({"outcome":"unavailable"})
                );
            } else {
                assert_eq!(parsed, Request::ReadLogin);
                assert_eq!(
                    parsed.response("failed"),
                    json!({"state":"unavailable","revision":null})
                );
            }
        }
        for invalid in spec["invalid_requests"].as_array().unwrap() {
            assert!(parse("main", command, &body(invalid)).is_err());
        }
    }
}
