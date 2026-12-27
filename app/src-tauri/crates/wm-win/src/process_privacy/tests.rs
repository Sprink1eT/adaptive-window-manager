use super::*;
use crate::window_snapshot::SnapshotError;
use crate::window_write::test_support::{identity, HANDLE};
use std::cell::RefCell;
use std::collections::VecDeque;

#[test]
fn 剥basename_大小写与分隔符() {
    assert_eq!(
        extract_lowercase_basename(r"C:\Program Files\Tencent\WeChat\WeChat.EXE"),
        Some("wechat.exe".to_string())
    );
    assert_eq!(
        extract_lowercase_basename("D:/Apps/Tool/MyApp.EXE"),
        Some("myapp.exe".to_string())
    );
    assert_eq!(
        extract_lowercase_basename(r"\\?\C:\mixed\ separators/Awesome.EXE"),
        Some("awesome.exe".to_string())
    );
    assert_eq!(
        extract_lowercase_basename("Plain.EXE"),
        Some("plain.exe".to_string())
    );
    assert_eq!(
        extract_lowercase_basename("  spaced\\Name.EXE  "),
        Some("name.exe".to_string())
    );
}

#[test]
fn 剥basename_拒绝空与悬空分隔符() {
    assert_eq!(extract_lowercase_basename(""), None);
    assert_eq!(extract_lowercase_basename("   "), None);
    assert_eq!(extract_lowercase_basename(r"C:\folder\"), None);
    assert_eq!(extract_lowercase_basename("C:/folder/"), None);
    assert_eq!(extract_lowercase_basename("\\"), None);
}

fn resolved(name: &str) -> ProcessNameQuery {
    ProcessNameQuery::Resolved {
        executable_name: name.to_string(),
    }
}

fn apps(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn 内置兜底名单_大小写无关() {
    for name in [
        "wechat.exe",
        "WECHAT.EXE",
        "WeChat.Exe",
        "weixin.exe",
        "WEIXIN.EXE",
    ] {
        assert_eq!(
            evaluate_privacy_check(&resolved(name), &[]),
            PrivacyCheckVerdict::SkippedPrivacyApp,
            "{name} 应被内置兜底拦住"
        );
    }
    // 误传完整路径进来也只认 basename，不给绕过留口。
    assert_eq!(
        evaluate_privacy_check(
            &resolved(r"C:\Users\x\AppData\Tencent\Weixin\Weixin.EXE"),
            &[]
        ),
        PrivacyCheckVerdict::SkippedPrivacyApp
    );
}

#[test]
fn 自定义名单_大小写与写法无关() {
    assert_eq!(
        evaluate_privacy_check(&resolved("myapp.exe"), &apps(&["MyApp.EXE"])),
        PrivacyCheckVerdict::SkippedPrivacyApp
    );
    assert_eq!(
        evaluate_privacy_check(&resolved("OTHER.EXE"), &apps(&[r"D:\tools\other.exe"])),
        PrivacyCheckVerdict::SkippedPrivacyApp
    );
    assert_eq!(
        evaluate_privacy_check(&resolved("notepad.exe"), &apps(&["MyApp.EXE"])),
        PrivacyCheckVerdict::Allowed
    );
    assert_eq!(
        evaluate_privacy_check(&resolved("notepad.exe"), &[]),
        PrivacyCheckVerdict::Allowed
    );
}

#[test]
fn shared_host_cannot_identify_the_application_even_if_listed() {
    for name in [
        "applicationframehost.exe",
        r"C:\Windows\System32\WWAHost.EXE",
    ] {
        for list in [vec![], apps(&[name])] {
            assert!(matches!(
                evaluate_privacy_check(&resolved(name), &list),
                PrivacyCheckVerdict::RefusedUnverifiable { .. }
            ));
        }
    }
    assert_eq!(
        evaluate_privacy_check(&resolved("mywwahost.exe"), &[]),
        PrivacyCheckVerdict::Allowed
    );
}

#[test]
fn 查询失败_一律拒绝() {
    let cases: [(ProcessNameQuery, &str); 4] = [
        (ProcessNameQuery::ProcessGone, "process_gone"),
        (
            ProcessNameQuery::AccessDenied { last_error: 5 },
            "access_denied",
        ),
        (
            ProcessNameQuery::QueryFailed {
                api: "OpenProcess",
                last_error: 87,
            },
            "query_failed",
        ),
        (resolved(""), "invalid_process_name"),
    ];
    for (query, code) in cases {
        let verdict = evaluate_privacy_check(&query, &apps(&["wechat.exe"]));
        assert_eq!(
            verdict,
            PrivacyCheckVerdict::RefusedUnverifiable { reason_code: code }
        );
        assert_eq!(verdict.reason_code(), code);
    }
}

/// 可控 fake：预置复核序列与查询结论，验证前后复核的收口语义。
#[derive(Default)]
struct FakePrivacy {
    verify_results: RefCell<VecDeque<Result<(), SnapshotError>>>,
    query_result: RefCell<Option<ProcessNameQuery>>,
    query_calls: RefCell<usize>,
}

impl PrivacyApi for FakePrivacy {
    fn verify_identity(&self, _: HWND, _: &WindowIdentity) -> Result<(), SnapshotError> {
        self.verify_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(()))
    }

    fn query_basename(&self, _: u32) -> ProcessNameQuery {
        *self.query_calls.borrow_mut() += 1;
        self.query_result.borrow().clone().expect("预置查询结论")
    }
}

#[test]
fn 查询前身份失败_不查进程直接拒绝() {
    let fake = FakePrivacy::default();
    fake.verify_results
        .borrow_mut()
        .push_back(Err(SnapshotError::WindowGone));
    fake.query_result.replace(Some(resolved("notepad.exe")));
    let query = query_with_api(&fake, HANDLE, &identity());
    assert_eq!(query, ProcessNameQuery::ProcessGone);
    assert_eq!(*fake.query_calls.borrow(), 0, "身份漂移时绝不按 PID 查进程");
    assert_eq!(
        evaluate_privacy_check(&query, &[]).reason_code(),
        "process_gone"
    );
}

#[test]
fn 查询后身份漂移_已resolved也降级() {
    // 名字查到后窗口被替身占用：按已复用 PID 得到的名不可信，必须收口。
    let fake = FakePrivacy::default();
    fake.verify_results
        .borrow_mut()
        .extend([Ok(()), Err(SnapshotError::IdentityMismatch)]);
    fake.query_result.replace(Some(resolved("notepad.exe")));
    let query = query_with_api(&fake, HANDLE, &identity());
    assert_eq!(
        query,
        ProcessNameQuery::QueryFailed {
            api: "VerifyWindowIdentity",
            last_error: 0,
        }
    );
    assert_ne!(
        evaluate_privacy_check(&query, &[]),
        PrivacyCheckVerdict::Allowed
    );
}

#[test]
fn 前后复核通过_透传basename结论() {
    let fake = FakePrivacy::default();
    fake.query_result.replace(Some(resolved("wechat.exe")));
    let query = query_with_api(&fake, HANDLE, &identity());
    assert_eq!(query, resolved("wechat.exe"));
    assert_eq!(
        evaluate_privacy_check(&query, &[]),
        PrivacyCheckVerdict::SkippedPrivacyApp
    );
}
