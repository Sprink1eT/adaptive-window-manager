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

pub(super) const COMMAND: &str = "set_smart_tray_paused";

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

    fn loading(&mut self, resources: &mut ResourceTable, loaded: bool) {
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
    }
}

pub(super) fn build(
    builder: WebviewWindowBuilder<'_, tauri::Wry, tauri::AppHandle>,
) -> tauri::Result<()> {
    let page = Arc::new(Mutex::new(Page::default()));
    let loading = page.clone();
    let window = builder
        .on_page_load(move |window, event| {
            if let Ok(mut page) = loading.lock() {
                page.loading(
                    &mut window.resources_table(),
                    matches!(event.event(), PageLoadEvent::Finished),
                );
            }
            if matches!(event.event(), PageLoadEvent::Started) {
                window.state::<Reader>().page_closed();
            }
        })
        .build()?;
    let reader = window.state::<Reader>().inner().clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            WindowEvent::Destroyed | WindowEvent::CloseRequested { .. }
        ) {
            if let Ok(mut page) = page.lock() {
                page.closed = true;
                page.revoke();
            }
            reader.page_closed();
        }
    });
    Ok(())
}

fn parse(caller: &str, body: &InvokeBody) -> Result<bool, IpcError> {
    require_caller(caller, MAIN_WINDOW_LABEL)?;
    let invalid = || IpcError::invalid_argument("request", "invalid_request_shape");
    let InvokeBody::Json(value) = body else {
        return Err(invalid());
    };
    let object = value
        .as_object()
        .filter(|m| m.len() == 1)
        .ok_or_else(invalid)?;
    object
        .get("request")
        .and_then(Value::as_object)
        .filter(|m| m.len() == 1)
        .and_then(|m| m.get("paused"))
        .and_then(Value::as_bool)
        .ok_or_else(invalid)
}

// 在 invoke 入口同步鉴权和占位，不在消息线程等待原生确认或引擎回包。
pub(super) fn dispatch(invoke: Invoke<tauri::Wry>) -> bool {
    let view = invoke.message.webview_ref();
    let paused = match parse(view.label(), invoke.message.payload()) {
        Ok(value) => value,
        Err(error) => {
            invoke.resolver.reject(error);
            return true;
        }
    };
    let Some(live) = current(&view.resources_table()).filter(|v| v.load(Ordering::Acquire)) else {
        invoke.resolver.resolve(json!({"outcome":"unavailable"}));
        return true;
    };
    let reply = match view.state::<Reader>().request_pause(paused, live) {
        Ok(reply) => reply,
        Err(outcome) => {
            invoke.resolver.resolve(json!({"outcome":outcome}));
            return true;
        }
    };
    invoke.resolver.respond_async(async move {
        let outcome =
            tauri::async_runtime::spawn_blocking(move || reply.recv().unwrap_or("unavailable"))
                .await
                .unwrap_or("unavailable");
        Ok(json!({"outcome":outcome}))
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_rejects_wrong_caller_before_payload_and_accepts_only_a_boolean() {
        let fixtures: Value = serde_json::from_str(include_str!(
            "../../../ui/src/ipc/fixtures/smart-tray-pause-v1.json"
        ))
        .unwrap();
        assert_eq!(fixtures["command"], COMMAND);
        let body = |v: &Value| InvokeBody::Json(json!({"request":v}));
        for case in fixtures["cases"].as_array().unwrap() {
            let req = &case["request"];
            assert_eq!(
                parse("main", &body(req)).unwrap(),
                req["paused"].as_bool().unwrap()
            );
        }
        for req in fixtures["invalid_requests"].as_array().unwrap() {
            assert!(parse("main", &body(req)).is_err());
            let error = parse("auto-fit-toast", &body(req)).unwrap_err();
            assert_eq!(
                serde_json::to_value(error).unwrap()["reason"],
                "unauthorized_caller"
            );
        }
        assert!(parse("main", &InvokeBody::Raw(vec![])).is_err());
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
}
