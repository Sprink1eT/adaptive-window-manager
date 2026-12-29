//! --smart-tray 只给原有的智能托盘提供按需创建的状态页。
//! Tauri 拥有主循环。原生 UI 线程仍独占互斥量、快捷键和引擎。
mod control;
use adaptive_wm::{append_log, ipc};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

fn show(handle: &AppHandle) -> tauri::Result<()> {
    let label = ipc::auto_fit::MAIN_WINDOW_LABEL;
    if let Some(window) = handle.get_webview_window(label) {
        if window.is_minimized()? {
            window.unminimize()?;
        }
        window.show()?;
        return window.set_focus();
    }
    control::build(
        WebviewWindowBuilder::new(
            handle,
            label,
            WebviewUrl::App("index.html#smart-tray".into()),
        )
        .title("适窗 · 适配状态")
        .inner_size(476.0, 342.0),
    )
}

fn serve(handle: AppHandle, publisher: wm_win::tray_session::Publisher) {
    let opening = Arc::new(Mutex::new(()));
    wm_win::smart_tray::run_with_status(publisher, move || {
        // WebView2 创建不能阻塞 Tauri 同步事件处理或托盘消息泵。
        let handle = handle.clone();
        let opening = opening.clone();
        let _task = tauri::async_runtime::spawn_blocking(move || {
            let Ok(_opening) = opening.try_lock() else {
                return;
            };
            if show(&handle).is_err() {
                append_log("smart tray status window unavailable");
            }
        });
    });
}

pub(super) fn run() {
    // 在 Tauri 建立任何原生窗口前设置进程 DPI。原生 UI 仍会自行回读核验。
    if !super::verify_pm_v2_at_startup().is_pm_v2_verified() {
        return wm_win::smart_tray::run();
    }
    // tauri.conf.json 的 main.create=false，启动不创建 WebView。
    let read: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
        ipc::commands::ipc_handshake,
        ipc::smart_tray::get_smart_tray_state,
        ipc::smart_tray::get_smart_tray_policy,
        ipc::smart_tray::get_smart_tray_recent,
    ];
    let Ok(app) = tauri::Builder::default()
        .on_window_event(control::on_window_event)
        .invoke_handler(move |invoke| {
            if control::handles(invoke.message.command()) {
                control::dispatch(invoke)
            } else {
                read(invoke)
            }
        })
        .build(tauri::generate_context!())
    else {
        append_log("smart tray host unavailable");
        return wm_win::smart_tray::run();
    };
    let publisher = ipc::smart_tray::prepare_session(&app);
    let handle = app.handle().clone();
    if std::thread::Builder::new()
        .name("smart-tray-ui".into())
        .spawn(move || {
            // 启动失败或异常返回也不能留下没有托盘、没有窗口的空进程。
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                serve(handle.clone(), publisher)
            }));
            handle.exit(i32::from(result.is_err()));
        })
        .is_err()
    {
        drop(app);
        return wm_win::smart_tray::run();
    }
    app.run(|_, event| {
        // 允许关闭并销毁最后一个 WebView，只拦截随之发生的自动退出。
        // 原生服务停止时显式 exit(code) 必须通过。
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
}
