//! 在夹具的 Tauri STA 仍泵消息时等待本轮 WebView2 释放数据目录。

use std::cell::RefCell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{App, AppHandle, Manager, RunEvent, Webview, WindowEvent, Wry};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Environment5, ICoreWebView2Environment7,
    COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND_NORMAL,
};
use webview2_com::{BrowserProcessExitedEventHandler, CoTaskMemPWSTR};
use windows_core::Interface;

use super::retirement_rules::{
    retired_code, retirement_signal, BrowserExitProof, ExitRequest, RetirementSignal,
    PHASE_FINISHED, RETIREMENT_FINISHED,
};
use super::ui;

const RETIREMENT_WAIT: Duration = Duration::from_millis(2900);
const PROBE_LABELS: &[&str] = &["cleanup-probe-main", "cleanup-probe-toast"];
pub(super) const EMPTY_INVENTORY_EARLY_FAILURE: i32 = 3;

type Observed = Result<(usize, u32, bool, Instant), &'static str>;

struct Subscription {
    environment: ICoreWebView2Environment5,
    token: i64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // 句柄只存在于 Tauri 主线程，在 STA 退出前退订。
        let _ = unsafe { self.environment.remove_BrowserProcessExited(self.token) };
    }
}

thread_local! {
    static SUBSCRIPTIONS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

fn clear_subscriptions() {
    let subscriptions = SUBSCRIPTIONS.with(|bindings| std::mem::take(&mut *bindings.borrow_mut()));
    drop(subscriptions);
}

fn bind_webview(
    view: &Webview<Wry>,
    expected: &Path,
    slot: usize,
    send: Sender<Observed>,
) -> Result<u32, &'static str> {
    let expected = expected.to_owned();
    let (reply, response) = channel();
    view.with_webview(move |platform| {
        let result = subscribe(platform, &expected, slot, send).map(|(pid, binding)| {
            SUBSCRIPTIONS.with(|bindings| bindings.borrow_mut().push(binding));
            pid
        });
        let _ = reply.send(result);
    })
    .map_err(|_| "webview_platform_unavailable")?;
    // Wry 在主线程同步分派 with_webview。任何未送达的回执都直接失败，不在 STA 等待。
    response
        .try_recv()
        .map_err(|_| "webview_platform_unverified")?
}

fn subscribe(
    platform: tauri::webview::PlatformWebview,
    expected: &Path,
    slot: usize,
    send: Sender<Observed>,
) -> Result<(u32, Subscription), &'static str> {
    let environment = platform.environment();
    let folder = environment
        .cast::<ICoreWebView2Environment7>()
        .map_err(|_| "webview_udf_interface")?;
    let mut value = Default::default();
    let result = unsafe { folder.UserDataFolder(&mut value) };
    let value = CoTaskMemPWSTR::from(value);
    result.map_err(|_| "webview_udf_read")?;
    let wide = value.as_ref();
    let actual = OsString::from_wide(unsafe { wide.as_pcwstr().as_wide() });
    if Path::new(&actual) != expected {
        return Err("webview_udf_mismatch");
    }
    let mut pid = 0;
    // 平台控制器和对应的环境均由已核身的自有视图返回。
    unsafe {
        platform
            .controller()
            .CoreWebView2()
            .and_then(|view| view.BrowserProcessId(&mut pid))
    }
    .map_err(|_| "webview_browser_identity")?;
    if pid == 0 {
        return Err("webview_browser_identity");
    }
    let environment = environment
        .cast::<ICoreWebView2Environment5>()
        .map_err(|_| "webview_exit_interface")?;
    let callback = BrowserProcessExitedEventHandler::create(Box::new(move |_, args| {
        let result = args
            .and_then(|args| {
                let mut kind = COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND_NORMAL;
                let mut exited_pid = 0;
                unsafe {
                    args.BrowserProcessExitKind(&mut kind).ok()?;
                    args.BrowserProcessId(&mut exited_pid).ok()?;
                }
                Some((
                    slot,
                    exited_pid,
                    kind == COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND_NORMAL,
                    Instant::now(),
                ))
            })
            .ok_or("webview_exit_arguments");
        let _ = send.send(result);
        Ok(())
    }));
    let mut token = 0;
    unsafe { environment.add_BrowserProcessExited(&callback, &mut token) }
        .map_err(|_| "webview_exit_subscribe")?;
    Ok((pid, Subscription { environment, token }))
}

fn begin(
    app: &AppHandle<Wry>,
    labels: &[&str],
    webview_dir: &Path,
    result: Sender<bool>,
) -> Result<(), &'static str> {
    let deadline = Instant::now() + RETIREMENT_WAIT;
    let views = app.webview_windows();
    if views.is_empty() || views.keys().any(|label| !labels.contains(&label.as_str())) {
        return Err("webview_retirement_inventory");
    }
    let (send, events) = channel();
    let mut owned = Vec::with_capacity(views.len());
    let mut pids = Vec::with_capacity(views.len());
    for (slot, view) in views.into_values().enumerate() {
        let hwnd = view.hwnd().map_or(0, |hwnd| hwnd.0 as usize);
        let identity = ui::owned_identity(hwnd).ok_or("webview_retirement_identity")?;
        pids.push(bind_webview(
            view.as_ref(),
            webview_dir,
            slot,
            send.clone(),
        )?);
        owned.push((view, hwnd, identity));
    }
    drop(send);
    for (_, hwnd, identity) in &owned {
        if ui::owned_identity(*hwnd) != Some(*identity) {
            return Err("webview_retirement_identity");
        }
    }
    let armed = Instant::now();
    if armed >= deadline {
        return Err("webview_exit_timeout");
    }
    for (view, _, _) in owned {
        // 关闭视图而非原生顶层窗，避免空窗列表抢先终止 Tauri 消息循环。
        view.as_ref().close().map_err(|_| "webview_close_failed")?;
    }
    if !app.webview_windows().is_empty() {
        return Err("webview_close_unverified");
    }
    let handle = app.clone();
    std::thread::Builder::new().spawn(move || {
        let verified = match wait_for_exit(events, pids, armed, deadline) {
            Ok(count) => {
                println!("OBSERVED stage=webview_retirement closed={count} browser_exit_confirmed=true");
                true
            }
            Err(code) => {
                eprintln!("UNVERIFIED code={code}");
                false
            }
        };
        let _ = result.send(verified);
        request_exit_event(&handle, RETIREMENT_FINISHED);
    }).map_err(|_| "webview_exit_waiter")?;
    Ok(())
}

fn wait_for_exit(
    events: Receiver<Observed>,
    pids: Vec<u32>,
    armed: Instant,
    deadline: Instant,
) -> Result<usize, &'static str> {
    let count = pids.len();
    let mut proof = BrowserExitProof::new(pids);
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("webview_exit_timeout")?;
        let (slot, pid, normal, at) =
            events
                .recv_timeout(remaining)
                .map_err(|error| match error {
                    std::sync::mpsc::RecvTimeoutError::Timeout => "webview_exit_timeout",
                    std::sync::mpsc::RecvTimeoutError::Disconnected => "webview_exit_disconnected",
                })??;
        if proof.record(slot, pid, normal, (armed..deadline).contains(&at))? {
            return Ok(count);
        }
    }
}

fn request_exit_event(app: &AppHandle<Wry>, code: i32) {
    let handle = app.clone();
    // 后台线程先排主线程任务。若事件循环已离开，不调用 AppHandle::exit 的进程退出后备。
    if app.run_on_main_thread(move || handle.exit(code)).is_err() {
        eprintln!("UNVERIFIED code=webview_exit_dispatch");
    }
}

pub(super) fn request_retirement(app: &AppHandle<Wry>) {
    request_exit_event(app, PHASE_FINISHED);
}

pub(super) fn run(
    app: App<Wry>,
    webview_dir: PathBuf,
    labels: &'static [&'static str],
    phase_rx: Receiver<i32>,
    cancelled: Arc<AtomicBool>,
) -> i32 {
    let (result, result_rx) = channel();
    let (decision, decision_rx) = channel();
    let event_cancelled = cancelled.clone();
    let mut phase = None;
    let mut empty_inventory_early_failure = false;
    let code = app.run_return(move |handle, event| {
        let requested = match &event {
            RunEvent::ExitRequested { code, .. } => ExitRequest::Process(*code),
            RunEvent::WindowEvent {
                event: WindowEvent::CloseRequested { .. },
                ..
            } => ExitRequest::WindowClose,
            _ => return,
        };
        let prevent = || match &event {
            RunEvent::ExitRequested { api, .. } => api.prevent_exit(),
            RunEvent::WindowEvent {
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } => api.prevent_close(),
            _ => {}
        };
        let confirmed = matches!(requested, ExitRequest::Process(Some(RETIREMENT_FINISHED)))
            .then(|| result_rx.try_recv().ok())
            .flatten();
        match retirement_signal(requested, phase.is_some(), confirmed.is_some()) {
            RetirementSignal::Start => {
                prevent();
                phase = Some(phase_rx.try_recv().unwrap_or(2));
                if super::retirement_rules::can_retire_empty(
                    phase.unwrap_or(2),
                    handle.webview_windows().is_empty(),
                ) {
                    // 仍须在外层复核固定数据目录从未写入，才允许回收。
                    empty_inventory_early_failure = true;
                    let _ = result.send(false);
                    request_exit_event(handle, RETIREMENT_FINISHED);
                } else if let Err(code) = begin(handle, labels, &webview_dir, result.clone()) {
                    eprintln!("UNVERIFIED code={code}");
                    let _ = result.send(false);
                    request_exit_event(handle, RETIREMENT_FINISHED);
                }
            }
            RetirementSignal::Finish => {
                clear_subscriptions();
                let _ = decision.send((
                    phase.unwrap_or(2),
                    confirmed == Some(true),
                    empty_inventory_early_failure && handle.webview_windows().is_empty(),
                ));
            }
            RetirementSignal::Cancel => {
                prevent();
                event_cancelled.store(true, Ordering::Release);
                eprintln!("UNVERIFIED code=exit_requested");
            }
        }
    });
    clear_subscriptions();
    let (phase, confirmed, empty_inventory) = decision_rx.try_recv().unwrap_or((2, false, false));
    if super::retirement_rules::confirmed_empty_exit(
        empty_inventory,
        code == RETIREMENT_FINISHED,
        cancelled.load(Ordering::Acquire),
    ) {
        return EMPTY_INVENTORY_EARLY_FAILURE;
    }
    retired_code(
        phase,
        code == RETIREMENT_FINISHED,
        confirmed,
        cancelled.load(Ordering::Acquire),
    )
}

pub(super) fn probe(webview_dir: PathBuf) -> i32 {
    let user_data = webview_dir.clone();
    let (phase, outcome) = channel();
    let app = tauri::Builder::default()
        .setup(move |app| {
            let before = ui::foreground();
            let mut ok = true;
            for label in PROBE_LABELS {
                let url = tauri::WebviewUrl::External("about:blank".parse()?);
                let window = tauri::WebviewWindowBuilder::new(app, *label, url)
                    .visible(false)
                    .focused(false)
                    .data_directory(user_data.clone())
                    .build();
                ok &= window.is_ok_and(|window| {
                    window.hwnd().is_ok_and(|hwnd| {
                        let hwnd = hwnd.0 as usize;
                        ui::owned_identity(hwnd).is_some() && !ui::is_visible(hwnd)
                    })
                });
            }
            ok &= ui::foreground() == before;
            println!("OBSERVED stage=cleanup_probe hidden_owned_and_foreground_kept={ok}");
            let _ = phase.send(i32::from(!ok));
            request_retirement(app.handle());
            Ok(())
        })
        .build(super::embedded_context())
        .expect("清理复测 Tauri 应用应构建");
    run(
        app,
        webview_dir,
        PROBE_LABELS,
        outcome,
        Arc::new(AtomicBool::new(false)),
    )
}
