//! 舞台层：全屏透明置顶穿透窗口。三种策略见 config::StageMode。

use crate::config::{config, epoch_ms, log, StageMode};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
};
use windows::core::Interface;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

pub const LABEL: &str = "stage";

/// 动画载荷：目标矩形用“相对显示器左上角”的物理像素，舞台窗口正好盖住整个显示器。
pub fn payload(t0: f64, target: RECT, monitor: RECT) -> Value {
    json!({
        "t0": t0,
        "particles": config().particles,
        "rect": {
            "x": target.left - monitor.left, "y": target.top - monitor.top,
            "w": target.right - target.left, "h": target.bottom - target.top,
        },
    })
}

/// 创建舞台窗口（隐藏）。`play` 非空时页面加载完立即播放（按需创建策略）。
pub fn build(app: &AppHandle, play: Option<&Value>) -> tauri::Result<WebviewWindow> {
    let monitor = app.primary_monitor()?.expect("没有显示器");
    let (pos, size) = (monitor.position(), monitor.size());
    let script = format!(
        "window.__PLAY__ = {}; window.__RENDERER__ = {:?};",
        play.map_or("null".into(), Value::to_string),
        config().renderer
    );
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .initialization_script(script)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()?;
    win.set_position(PhysicalPosition::new(pos.x, pos.y))?;
    win.set_size(PhysicalSize::new(size.width, size.height))?;
    win.set_ignore_cursor_events(true)?;
    apply_no_activate(&win)?;
    Ok(win)
}

/// 不抢焦点：WS_EX_NOACTIVATE；不进 Alt+Tab：WS_EX_TOOLWINDOW（并去掉 WS_EX_APPWINDOW）。
/// 穿透由 set_ignore_cursor_events 设的 WS_EX_TRANSPARENT。实测 show() 之后 tao 会把这些位改回去，
/// 所以显示前后各设一次（见 play）。
fn apply_no_activate(win: &WebviewWindow) -> tauri::Result<()> {
    let hwnd = HWND(win.hwnd()?.0);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex | want) & !(WS_EX_APPWINDOW.0 as isize));
    }
    Ok(())
}

/// 控制 WebView2 的可见性与内存目标档位。隐藏时 IsVisible=false + LOW，WebView2 会主动回收内存。
fn set_webview_idle(win: &WebviewWindow, idle: bool) {
    let _ = win.with_webview(move |wv| unsafe {
        let controller = wv.controller();
        let _ = controller.SetIsVisible(!idle);
        let Ok(core) = controller.CoreWebView2() else { return };
        if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
            let level = if idle {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            };
            let _ = core19.SetMemoryUsageTargetLevel(level);
        }
    });
}

/// 快捷键触发：预热策略下显示并发事件；按需策略下现建窗口。
pub fn play(app: &AppHandle, payload: Value) {
    if config().mode == StageMode::OnDemand {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || match build(&handle, Some(&payload)) {
            Ok(win) => {
                let _ = win.show();
                let _ = apply_no_activate(&win);
            }
            Err(e) => log(&format!("舞台层 创建失败 原因={e}")),
        });
        return;
    }
    let Some(win) = app.get_webview_window(LABEL) else {
        log("舞台层 跳过 原因=窗口尚未预热完成");
        return;
    };
    if config().mode == StageMode::WarmLow {
        set_webview_idle(&win, false);
    }
    let _ = apply_no_activate(&win);
    let _ = win.show();
    let _ = apply_no_activate(&win);
    let _ = app.emit_to(LABEL, "stage-play", payload);
}

/// 页面播放结束：隐藏（预热）或销毁（按需）。渲染循环已由页面自己停掉。
pub fn finish(app: &AppHandle) {
    let Some(win) = app.get_webview_window(LABEL) else { return };
    match config().mode {
        StageMode::OnDemand => {
            let _ = win.destroy();
        }
        mode => {
            let _ = win.hide();
            if mode == StageMode::WarmLow {
                set_webview_idle(&win, true);
            }
        }
    }
}

/// 页面首次加载完成：预热策略下按档位进入空闲。
pub fn on_page_ready(app: &AppHandle) {
    if config().mode == StageMode::WarmLow {
        if let Some(win) = app.get_webview_window(LABEL) {
            set_webview_idle(&win, true);
        }
    }
    crate::config::metric(json!({ "kind": "stage_ready", "epoch_ms": epoch_ms() }));
}
