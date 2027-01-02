//! --smart-tray 首次打开和从托盘唤起共用管理首页。
//! Tauri 拥有主循环。原生 UI 线程仍独占互斥量、快捷键和引擎。
mod control;
use adaptive_wm::{append_log, ipc};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use wm_win::smart_tray::PageActivation;

fn fallback(handle: &AppHandle) {
    append_log("smart tray status window unavailable");
    handle
        .state::<wm_win::tray_session::Reader>()
        .home_unavailable();
}

fn show(handle: &AppHandle, intent: PageActivation) -> tauri::Result<()> {
    let label = ipc::auto_fit::MAIN_WINDOW_LABEL;
    let existing = handle.get_webview_window(label);
    let reuse = existing.is_some();
    let window = match existing {
        Some(window) => window,
        None => control::build(
            WebviewWindowBuilder::new(
                handle,
                label,
                WebviewUrl::App("index.html#smart-tray".into()),
            )
            // 初次只显示。避免 WebView2 加载完成后自行夺回焦点。
            .focused(false)
            .title("适窗")
            .inner_size(760.0, 540.0)
            .min_inner_size(520.0, 400.0),
        )?,
    };
    // 持有原窗口对象，不在延迟回调里按可复用的 main 标签找新窗口。
    handle.run_on_main_thread(move || {
        // 主动关闭不算展示失败，不能在用户收起管理页后又弹出原生面板。
        if !present(&window, reuse, intent).unwrap_or(false) && !control::closed(&window) {
            fallback(window.app_handle());
        }
    })
}

fn present(
    window: &tauri::WebviewWindow,
    reuse: bool,
    intent: PageActivation,
) -> tauri::Result<bool> {
    if reuse && intent.is_current() {
        if window.is_minimized()? {
            window.unminimize()?;
        }
        window.show()?;
    }
    // 新窗若已被用户最小化，不应在构建完成后再次恢复。
    let raw_hwnd = window.hwnd()?.0 as usize;
    wm_win::smart_tray::apply_system_backdrop(raw_hwnd);
    intent.request(raw_hwnd);
    // 窗口创建成功也可能仍不可见。用户主动最小化时保留任务栏入口即可。
    Ok(window.is_visible()? || window.is_minimized()?)
}

fn serve(login: bool, handle: AppHandle, publisher: wm_win::tray_session::Publisher) {
    let opening = Arc::new(Mutex::new(()));
    wm_win::smart_tray::run_with_status(publisher, login, move || {
        // WebView2 创建不能阻塞 Tauri 同步事件处理或托盘消息泵。
        let intent = PageActivation::capture();
        let handle = handle.clone();
        let opening = opening.clone();
        let _task = tauri::async_runtime::spawn_blocking(move || {
            let Ok(_opening) = opening.try_lock() else {
                return;
            };
            if show(&handle, intent).is_err() {
                fallback(&handle);
            }
        });
    });
}

pub(super) fn run(login: bool) {
    let standalone = || {
        if !login {
            wm_win::smart_tray::run();
        }
    };
    // 在 Tauri 建立任何原生窗口前设置进程 DPI。原生 UI 仍会自行回读核验。
    if !super::verify_pm_v2_at_startup().is_pm_v2_verified() {
        return standalone();
    }
    // 缺失 WebView2 时直接使用独立原生入口，避免创建用户无法打开的空管理窗。
    if tauri::webview_version().is_err() {
        append_log("smart tray webview unavailable");
        return standalone();
    }
    // tauri.conf.json 的 main.create=false，由原生线程取得单实例锁后再请求首页。
    let read: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
        ipc::commands::ipc_handshake,
        ipc::smart_tray::get_smart_tray_state,
        ipc::smart_tray::get_smart_tray_policy,
        ipc::smart_tray::get_smart_tray_recent,
        ipc::smart_tray::get_smart_tray_recent_detail,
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
        return standalone();
    };
    let publisher = ipc::smart_tray::prepare_session(&app);
    let handle = app.handle().clone();
    if std::thread::Builder::new()
        .name("smart-tray-ui".into())
        .spawn(move || {
            // 启动失败或异常返回也不能留下没有托盘、没有窗口的空进程。
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                serve(login, handle.clone(), publisher)
            }));
            handle.exit(i32::from(result.is_err()));
        })
        .is_err()
    {
        drop(app);
        return standalone();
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
