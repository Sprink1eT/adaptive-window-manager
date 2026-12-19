//! Tauri 提示宿主实例与顶层文档生命周期。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::webview::PageLoadEvent;
use tauri::{Manager, Resource, Url, Webview, WebviewWindow, WebviewWindowBuilder, WindowEvent};

use crate::ipc::auto_fit::{AutoFitAction, GetAutoFitToastStateResponse, AUTO_FIT_TOAST_LABEL};
use crate::ipc::error::IpcError;
use crate::ipc::toast_height::SurfaceEpoch;

use super::demo_actions::WindowBackend;
use super::toast_height_state::HostResources;
use super::{AppRuntime, StorePort};

static NEXT_TOAST_IDENTITY: AtomicU64 = AtomicU64::new(1);

fn next_identity() -> u64 {
    NEXT_TOAST_IDENTITY.fetch_add(1, Ordering::Relaxed)
}

fn next_epoch() -> SurfaceEpoch {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    SurfaceEpoch::try_from(format!(
        "{:016x}{:016x}",
        time.as_nanos() as u64,
        next_identity()
    ))
    .expect("两个固定宽度 u64 十六进制值组成有效代次")
}

struct ToastHostResource;
impl Resource for ToastHostResource {}

pub(crate) fn require_toast_caller(
    action: AutoFitAction,
    webview: &str,
    host: &str,
    current_instance: bool,
) -> Result<(), IpcError> {
    if action.allows(webview) && action.allows(host) && current_instance {
        Ok(())
    } else {
        Err(IpcError::invalid_argument("caller", "unauthorized_caller"))
    }
}

/// Tauri 的窗口与 WebView 相等性只比较标签。资源表由实际实例拥有，克隆共享表，
/// 届时重建的同名实例则无法通过两张表的指针比对。
pub(super) fn current_caller(
    caller: &Webview,
    current: &Webview,
    resources: HostResources,
) -> bool {
    let Some(actual_view) = caller
        .resources_table()
        .get::<ToastHostResource>(resources.webview)
        .ok()
    else {
        return false;
    };
    let Some(registered_view) = current
        .resources_table()
        .get::<ToastHostResource>(resources.webview)
        .ok()
    else {
        return false;
    };
    let caller_window = caller.window();
    let actual_host = caller_window
        .resources_table()
        .get::<ToastHostResource>(resources.window);
    let current_window = current.window();
    let registered_host = current_window
        .resources_table()
        .get::<ToastHostResource>(resources.window);
    Arc::ptr_eq(&actual_view, &registered_view)
        && actual_host.is_ok_and(|host| Arc::ptr_eq(&actual_view, &host))
        && registered_host.is_ok_and(|host| Arc::ptr_eq(&actual_view, &host))
}

fn trusted_document(dev_url: Option<&Url>, url: &Url) -> bool {
    let common = url.query().is_none() && url.username().is_empty() && url.password().is_none();
    if !common {
        return false;
    }
    if tauri::is_dev() {
        if let Some(dev) = dev_url {
            return url.origin() == dev.origin()
                && (url.path() == dev.path() || url.path() == "/index.html");
        }
    }
    let scheme = if cfg!(windows) { "http" } else { "tauri" };
    let host = if cfg!(windows) {
        "tauri.localhost"
    } else {
        "localhost"
    };
    url.scheme() == scheme
        && url.host_str() == Some(host)
        && url.port().is_none()
        && matches!(url.path(), "/" | "/index.html")
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    pub(crate) fn require_toast_host(
        &self,
        caller: &Webview,
        action: AutoFitAction,
    ) -> Result<u64, IpcError> {
        let host = caller.window();
        require_toast_caller(action, caller.label(), host.label(), true)?;
        let marker = self.lock_toast_service().surface.height.host;
        let current = caller.app_handle().get_webview_window(AUTO_FIT_TOAST_LABEL);
        let verified = marker.and_then(|(instance, resources)| {
            current_caller(caller, current.as_ref()?.as_ref(), resources?).then_some(instance)
        });
        require_toast_caller(
            action,
            caller.label(),
            host.label(),
            verified.is_some() && !self.shutting_down(),
        )?;
        Ok(verified.expect("调用实例已经核验"))
    }

    pub(crate) fn toast_state_for_document(
        &self,
        host: u64,
    ) -> Result<GetAutoFitToastStateResponse, IpcError> {
        let unauthorized = || IpcError::invalid_argument("caller", "unauthorized_caller");
        let epoch = {
            let service = self.lock_toast_service();
            if service.surface.height.host.map(|(id, _)| id) != Some(host) || self.shutting_down() {
                return Err(unauthorized());
            }
            service.surface.height.epoch().ok_or_else(unauthorized)?
        };
        self.expire_auto_fit_toast_if_due();
        let service = self.lock_toast_service();
        if service.surface.height.host.map(|(id, _)| id) != Some(host)
            || service.surface.height.epoch().as_ref() != Some(&epoch)
            || self.shutting_down()
        {
            return Err(IpcError::invalid_argument("caller", "unauthorized_caller"));
        }
        Ok(GetAutoFitToastStateResponse {
            toast: service.latest(),
            surface_epoch: Some(epoch),
        })
    }

    pub(super) fn build_toast_height_host(
        &self,
        app: &tauri::AppHandle,
        config: &tauri::utils::config::WindowConfig,
    ) -> Option<WebviewWindow> {
        let builder = WebviewWindowBuilder::from_config(app, config).ok()?;
        let instance = next_identity();
        self.lock_toast_service().surface.height.host = Some((instance, None));
        let runtime = Arc::downgrade(&self.inner);
        let navigation_config = app.config().build.dev_url.clone();
        let document_runtime = Arc::downgrade(&self.inner);
        let built = builder
            .on_navigation(move |url| {
                let Some(inner) = runtime.upgrade() else {
                    return false;
                };
                let allowed = trusted_document(navigation_config.as_ref(), url);
                if allowed {
                    AppRuntime { inner }.invalidate_toast_document(instance);
                }
                allowed
            })
            .on_page_load(move |window, event| {
                if event.event() == PageLoadEvent::Started
                    && trusted_document(
                        window.app_handle().config().build.dev_url.as_ref(),
                        event.url(),
                    )
                {
                    if let Some(inner) = document_runtime.upgrade() {
                        AppRuntime { inner }.register_toast_host(instance, &window, true);
                    }
                }
            })
            .build();
        let Ok(window) = built else {
            self.destroy_toast_height_host(instance);
            return None;
        };
        self.register_toast_host(instance, &window, false);
        let runtime = Arc::downgrade(&self.inner);
        window.on_window_event(move |event| {
            let Some(inner) = runtime.upgrade() else {
                return;
            };
            let runtime = AppRuntime { inner };
            match event {
                WindowEvent::Destroyed => runtime.destroy_toast_height_host(instance),
                #[cfg(windows)]
                WindowEvent::ScaleFactorChanged { .. } => {
                    runtime.queue_toast_geometry_refresh(instance)
                }
                _ => {}
            }
        });
        Some(window)
    }

    fn register_toast_host(&self, instance: u64, window: &WebviewWindow, document_started: bool) {
        let mut service = self.lock_toast_service();
        let state = &mut service.surface.height;
        let Some((current, resources)) = state.host else {
            return;
        };
        if current != instance || self.shutting_down() {
            return;
        }
        if resources.is_none() {
            let marker = Arc::new(ToastHostResource);
            let view = window.as_ref();
            let webview = view.resources_table().add_arc(marker.clone());
            let window_resource = view.window().resources_table().add_arc(marker);
            state.host = Some((
                instance,
                Some(HostResources {
                    webview,
                    window: window_resource,
                }),
            ));
        }
        if document_started {
            state.start_document(next_epoch());
        }
    }

    fn invalidate_toast_document(&self, instance: u64) {
        let mut service = self.lock_toast_service();
        let state = &mut service.surface.height;
        if state.host.is_some_and(|(id, _)| id == instance) {
            state.invalidate_document();
        }
    }

    fn destroy_toast_height_host(&self, instance: u64) {
        let mut service = self.lock_toast_service();
        let state = &mut service.surface.height;
        if state.host.is_some_and(|(id, _)| id == instance) {
            state.host = None;
            state.invalidate_document();
            state.hidden();
        }
    }
}
