//! 进入异步任务前捕获发起操作的文档，不能拿可复用的 main 标签当作页面身份。
use adaptive_wm::ipc::{
    auto_fit::{require_caller, MAIN_WINDOW_LABEL},
    error::IpcError,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tauri::{
    ipc::{Invoke, InvokeBody},
    webview::PageLoadEvent,
    Manager, Resource, ResourceTable, WebviewWindowBuilder, WindowEvent,
};
use wm_win::tray_session::Reader;

const READ_KEYS: &str = "get_smart_tray_hotkeys";
const SAVE_KEYS: &str = "set_smart_tray_hotkeys";
const UNDO: &str = "open_smart_tray_undo";
const PAUSE: &str = "set_smart_tray_paused";
const MEMORY: &str = "set_smart_tray_memory";
const GLOBAL: &str = "set_smart_tray_global";
const EXCLUSIONS: &str = "open_smart_tray_exclusions";
const READ_EXCEPTIONS: &str = "get_smart_tray_exception_actions";
const EXCEPTIONS: &str = "open_smart_tray_exceptions";
const READ_GROUPS: &str = "get_smart_tray_groups";
const GROUPS: &str = "set_smart_tray_groups";

pub(super) fn handles(command: &str) -> bool {
    matches!(
        command,
        READ_KEYS
            | SAVE_KEYS
            | UNDO
            | PAUSE
            | MEMORY
            | GLOBAL
            | READ_EXCEPTIONS
            | EXCEPTIONS
            | EXCLUSIONS
            | READ_GROUPS
            | GROUPS
    )
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    ReadKeys,
    SaveKeys {
        bindings: [String; 3],
        revision: u32,
    },
    Undo,
    Pause(bool),
    Global(bool),
    Memory(bool),
    ExceptionActions,
    Exceptions,
    Exclusions,
    ReadGroups,
    Groups {
        enabled: bool,
        revision: u32,
    },
}

impl Request {
    // 即便后台误用其他通道的回执，也不把内部字符串、应用名称或名单带到网页。
    fn response(&self, outcome: &str) -> Value {
        let safe = match (self, outcome) {
            (Self::ExceptionActions, _) => {
                return json!({"temporary":"unavailable","persistent":"unavailable"})
            }
            (Self::ReadKeys, _) => return json!({"active":null,"revision":null}),
            (
                Self::SaveKeys { .. },
                "settled" | "invalid" | "rejected" | "failed" | "restart_required" | "conflict",
            ) => outcome,
            (Self::SaveKeys { .. }, _) => "unavailable",
            (Self::ReadGroups, _) => return json!({"state":"unavailable","revision":null}),
            (Self::Groups { .. }, "accepted" | "conflict") => outcome,
            (Self::Groups { .. }, _) => "unavailable",
            (Self::Undo, "accepted" | "empty") => outcome,
            (_, "cancelled" | "conflict" | "unavailable")
            | (Self::Pause(_) | Self::Global(_) | Self::Memory(_), "settled")
            | (Self::Exclusions, "excluded" | "restored" | "empty")
            | (Self::Exceptions, "skipped" | "restored" | "empty") => outcome,
            _ => "unavailable",
        };
        json!({ "outcome": safe })
    }
}

struct Document(Arc<AtomicBool>);
impl Resource for Document {}

impl Drop for Document {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn current(resources: &ResourceTable) -> Option<Arc<AtomicBool>> {
    resources
        .names()
        .find_map(|(id, _)| resources.get::<Document>(id).ok().map(|d| d.0.clone()))
}

// 每个原生窗口持有自己的撤销标记。关窗时即使异步回复仍持有 WebView，也必须失效。
#[derive(Default)]
struct Page {
    live: Option<Arc<AtomicBool>>,
    closed: bool,
}

impl Page {
    fn revoke(&mut self) {
        if let Some(old) = self.live.take() {
            old.store(false, Ordering::Release);
        }
    }

    // 调用方在释放两张资源表的锁后，根据返回值唤醒原生确认框。
    fn loading(&mut self, resources: &mut ResourceTable, loaded: bool) -> bool {
        let replaced = self.live.is_some();
        self.revoke();
        let previous = resources
            .names()
            .find_map(|(id, _)| resources.get::<Document>(id).ok().map(|_| id));
        if let Some(id) = previous {
            let _ = resources.close(id);
        }
        if loaded && !self.closed {
            let live = Arc::new(AtomicBool::new(true));
            resources.add(Document(live.clone()));
            self.live = Some(live);
        }
        replaced
    }
}

// 关闭处理在创建任何管理窗口之前注册。使用原生窗口自己的资源表，
// 以便关闭先于首次加载时也能封住本窗口，且不误伤重用 main 标签的新窗口。
#[derive(Default)]
struct Binding(Mutex<Page>);
impl Resource for Binding {}

impl Binding {
    fn close_page(&self) {
        let mut page = self.0.lock().unwrap_or_else(|err| err.into_inner());
        page.closed = true;
        page.revoke();
    }
}

fn window_binding(resources: &mut ResourceTable) -> Arc<Binding> {
    let existing = resources
        .names()
        .find_map(|(id, _)| resources.get::<Binding>(id).ok());
    existing.unwrap_or_else(|| {
        let binding = Arc::new(Binding::default());
        resources.add_arc(binding.clone());
        binding
    })
}

pub(super) fn closed(window: &tauri::WebviewWindow) -> bool {
    let binding = window_binding(&mut window.as_ref().window().resources_table());
    binding.0.lock().is_ok_and(|page| page.closed)
}

pub(super) fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() == MAIN_WINDOW_LABEL
        && matches!(
            event,
            WindowEvent::Destroyed | WindowEvent::CloseRequested { .. }
        )
    {
        let binding = window_binding(&mut window.resources_table());
        binding.close_page();
        window.state::<Reader>().page_closed();
    }
}

pub(super) fn build(
    builder: WebviewWindowBuilder<'_, tauri::Wry, tauri::AppHandle>,
) -> tauri::Result<tauri::WebviewWindow> {
    builder
        .on_page_load(|window, event| {
            let native = window.as_ref().window();
            let binding = window_binding(&mut native.resources_table());
            let wake = binding
                .0
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .loading(
                    &mut window.resources_table(),
                    matches!(event.event(), PageLoadEvent::Finished),
                );
            if wake {
                window.state::<Reader>().page_closed();
            }
        })
        .build()
}

fn parse(caller: &str, command: &str, body: &InvokeBody) -> Result<Request, IpcError> {
    require_caller(caller, MAIN_WINDOW_LABEL)?;
    let invalid = || IpcError::invalid_argument("request", "invalid_request_shape");
    let InvokeBody::Json(value) = body else {
        return Err(invalid());
    };
    let object = value
        .as_object()
        .filter(|m| m.len() == 1)
        .ok_or_else(invalid)?;
    let request = object
        .get("request")
        .and_then(Value::as_object)
        .ok_or_else(invalid)?;
    let flag = |key: &str| {
        request
            .get(key)
            .and_then(Value::as_bool)
            .ok_or_else(invalid)
    };
    let revision = || {
        request
            .get("revision")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v > 0)
            .ok_or_else(invalid)
    };
    match (command, request.len()) {
        (READ_KEYS, 0) => Ok(Request::ReadKeys),
        (SAVE_KEYS, 2) => {
            let strings = request
                .get("bindings")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 3)
                .ok_or_else(invalid)?;
            let key = |v: &Value| {
                v.as_str()
                    .filter(|s| s.encode_utf16().take(79).count() <= 78)
                    .map(str::to_owned)
                    .ok_or_else(invalid)
            };
            Ok(Request::SaveKeys {
                bindings: [key(&strings[0])?, key(&strings[1])?, key(&strings[2])?],
                revision: revision()?,
            })
        }
        (UNDO, 0) => Ok(Request::Undo),
        (PAUSE, 1) => flag("paused").map(Request::Pause),
        (MEMORY, 1) => flag("enabled").map(Request::Memory),
        (GLOBAL, 1) => flag("enabled").map(Request::Global),
        (READ_GROUPS, 0) => Ok(Request::ReadGroups),
        (GROUPS, 2) => Ok(Request::Groups {
            enabled: flag("enabled")?,
            revision: revision()?,
        }),
        (READ_EXCEPTIONS, 0) => Ok(Request::ExceptionActions),
        (EXCLUSIONS, 0) => Ok(Request::Exclusions),
        (EXCEPTIONS, 0) => Ok(Request::Exceptions),
        _ => Err(invalid()),
    }
}

// 在 invoke 入口同步鉴权和占位，不在消息线程等待原生确认或引擎回包。
pub(super) fn dispatch(invoke: Invoke<tauri::Wry>) -> bool {
    let view = invoke.message.webview_ref();
    let request = match parse(
        view.label(),
        invoke.message.command(),
        invoke.message.payload(),
    ) {
        Ok(value) => value,
        Err(error) => {
            invoke.resolver.reject(error);
            return true;
        }
    };
    let Some(live) = current(&view.resources_table()).filter(|v| v.load(Ordering::Acquire)) else {
        invoke.resolver.resolve(request.response("unavailable"));
        return true;
    };
    let reader = view.state::<Reader>();
    let submitted = match request {
        Request::ExceptionActions => {
            let Ok(reply) = reader.request_exception_actions(live.clone()) else {
                invoke.resolver.resolve(request.response("unavailable"));
                return true;
            };
            invoke.resolver.respond_async(async move {
                let actions =
                    tauri::async_runtime::spawn_blocking(move || reply.recv().unwrap_or_default())
                        .await
                        .unwrap_or_default();
                Ok(if live.load(Ordering::Acquire) {
                    json!(actions)
                } else {
                    request.response("unavailable")
                })
            });
            return true;
        }
        Request::ReadKeys => {
            let data = match reader.hotkeys() {
                Some((active, revision)) => json!({"active":active,"revision":revision}),
                None => request.response("unavailable"),
            };
            invoke.resolver.resolve(data);
            return true;
        }
        Request::SaveKeys {
            ref bindings,
            revision,
        } => reader.request_hotkeys(bindings.each_ref().map(String::as_str), revision, live),
        Request::ReadGroups => {
            let data = match reader.groups() {
                Some((state, revision)) => json!({"state":state,"revision":revision}),
                None => request.response("unavailable"),
            };
            invoke.resolver.resolve(data);
            return true;
        }
        Request::Groups { enabled, revision } => reader.request_groups(enabled, revision, live),
        Request::Undo => view
            .window()
            .hwnd()
            .map_err(|_| "unavailable")
            .and_then(|page| reader.request_undo(live, page.0 as usize)),
        Request::Pause(paused) => reader.request_pause(paused, live),
        Request::Memory(enabled) => reader.request_memory(enabled, live),
        Request::Global(enabled) => reader.request_global(enabled, live),
        Request::Exceptions => reader.request_exceptions(live),
        Request::Exclusions => reader.request_exclusions(live),
    };
    let reply = match submitted {
        Ok(reply) => reply,
        Err(outcome) => {
            invoke.resolver.resolve(request.response(outcome));
            return true;
        }
    };
    invoke.resolver.respond_async(async move {
        let outcome =
            tauri::async_runtime::spawn_blocking(move || reply.recv().unwrap_or("unavailable"))
                .await
                .unwrap_or("unavailable");
        Ok(request.response(outcome))
    });
    true
}

#[cfg(test)]
mod undo_tests;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exception_summary_requires_the_current_main_caller_and_empty_request() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-exception-actions-v1.json"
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
    fn only_main_may_read_or_save_an_exact_hotkey_triple() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-hotkeys-v1.json"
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
    fn group_commands_require_the_main_page_and_an_exact_target() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-groups-v1.json"
        ))
        .unwrap();
        for (spec, name) in [(&fixture["read"], READ_GROUPS), (&fixture["write"], GROUPS)] {
            assert_eq!(spec["command"], name);
            assert!(handles(name));
            let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
            for case in spec["cases"].as_array().unwrap() {
                let req = body(&case["request"]);
                assert!(parse("auto-fit-toast", name, &req).is_err());
                let parsed = parse("main", name, &req).unwrap();
                if let Request::Groups { enabled, revision } = parsed {
                    assert_eq!(
                        case["request"],
                        json!({"enabled":enabled,"revision":revision})
                    );
                    assert_eq!(
                        parsed.response(case["response"]["outcome"].as_str().unwrap()),
                        case["response"]
                    );
                    assert_eq!(parsed.response("settled"), json!({"outcome":"unavailable"}));
                } else {
                    assert_eq!(parsed, Request::ReadGroups);
                }
            }
            for bad in spec["invalid_requests"].as_array().unwrap() {
                assert!(parse("main", name, &body(bad)).is_err());
            }
        }
    }

    #[test]
    fn pause_rejects_wrong_caller_before_payload_and_accepts_only_a_boolean() {
        let fixtures: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-pause-v1.json"
        ))
        .unwrap();
        assert_eq!(fixtures["command"], PAUSE);
        let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
        for case in fixtures["cases"].as_array().unwrap() {
            let req = &case["request"];
            assert_eq!(
                parse("main", PAUSE, &body(req)).unwrap(),
                Request::Pause(req["paused"].as_bool().unwrap())
            );
        }
        for req in fixtures["invalid_requests"].as_array().unwrap() {
            assert!(parse("main", PAUSE, &body(req)).is_err());
            let error = parse("auto-fit-toast", PAUSE, &body(req)).unwrap_err();
            assert_eq!(
                serde_json::to_value(error).unwrap()["reason"],
                "unauthorized_caller"
            );
        }
        assert!(parse("main", PAUSE, &InvokeBody::Raw(vec![])).is_err());
    }

    #[test]
    fn scope_commands_share_the_caller_boundary_but_not_payloads_or_receipts() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-scope-v1.json"
        ))
        .unwrap();
        assert_eq!(fixture["caller"], MAIN_WINDOW_LABEL);
        assert!(handles(PAUSE));
        assert!(!handles("get_smart_tray_state"));
        let persistent: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-memory-v1.json"
        ))
        .unwrap();
        for (spec, command) in [
            (&fixture["global"], GLOBAL),
            (&fixture["exceptions"], EXCEPTIONS),
            (&persistent["memory"], MEMORY),
            (&persistent["exclusions"], EXCLUSIONS),
        ] {
            assert!(handles(command));
            assert_eq!(spec["command"], command);
            let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
            for case in spec["cases"].as_array().unwrap() {
                let req = &case["request"];
                let parsed = parse("main", command, &body(req)).unwrap();
                let expected = match command {
                    GLOBAL => Request::Global(req["enabled"].as_bool().unwrap()),
                    MEMORY => Request::Memory(req["enabled"].as_bool().unwrap()),
                    EXCEPTIONS => Request::Exceptions,
                    EXCLUSIONS => Request::Exclusions,
                    _ => unreachable!(),
                };
                assert_eq!(parsed, expected);
                let response = &case["response"];
                assert_eq!(
                    parsed.response(response["outcome"].as_str().unwrap()),
                    *response
                );
                for bad in spec["invalid_responses"].as_array().unwrap() {
                    assert_ne!(parsed.response(bad["outcome"].as_str().unwrap()), *bad);
                }
                assert_eq!(
                    parsed.response("internal"),
                    json!({"outcome":"unavailable"})
                );
                assert!(parse("auto-fit-toast", command, &body(req)).is_err());
            }
            for req in spec["invalid_requests"].as_array().unwrap() {
                assert!(parse("main", command, &body(req)).is_err());
                let err = parse("auto-fit-toast", command, &body(req)).unwrap_err();
                assert_eq!(
                    serde_json::to_value(err).unwrap()["reason"],
                    "unauthorized_caller"
                );
            }
            assert!(parse("main", command, &InvokeBody::Raw(vec![])).is_err());
            assert!(parse("main", command, &body(&json!({"paused":true}))).is_err());
            let extra = json!({"request":spec["cases"][0]["request"],"key":"unexpected"});
            assert!(parse("main", command, &InvokeBody::Json(extra)).is_err());
        }
    }

    #[test]
    fn replacing_or_destroying_a_document_cancels_its_own_request() {
        let mut page = Page::default();
        let mut resources = ResourceTable::default();
        page.loading(&mut resources, true);
        let old = current(&resources).unwrap();
        page.loading(&mut resources, false);
        assert!(!old.load(Ordering::Acquire));
        assert!(current(&resources).is_none());
        page.loading(&mut resources, true);
        let new = current(&resources).unwrap();
        assert!(!old.load(Ordering::Acquire) && new.load(Ordering::Acquire));
        page.revoke();
        assert!(!new.load(Ordering::Acquire));
    }
    #[test]
    fn finished_without_started_and_early_close_revoke_only_this_window() {
        let mut native = ResourceTable::default();
        let mut web = ResourceTable::default();
        let binding = window_binding(&mut native);
        let mut page = binding.0.lock().unwrap();
        assert!(!page.loading(&mut web, true));
        let first = current(&web).unwrap();
        assert!(
            page.loading(&mut web, true),
            "replacement must wake the native UI"
        );
        assert!(!first.load(Ordering::Acquire));
        let second = current(&web).unwrap();
        assert!(second.load(Ordering::Acquire));
        drop(page);
        window_binding(&mut native).close_page();
        assert!(!second.load(Ordering::Acquire));
        let mut other = ResourceTable::default();
        let early = window_binding(&mut other);
        early.close_page();
        let mut doc = ResourceTable::default();
        window_binding(&mut other)
            .0
            .lock()
            .unwrap()
            .loading(&mut doc, true);
        assert!(current(&doc).is_none());
        assert!(!Arc::ptr_eq(&binding, &early));
    }
}
