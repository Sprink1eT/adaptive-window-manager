//! 设置窗口：从托盘打开，无边框 + 自绘标题栏 + Mica。关闭即销毁（不是隐藏）。

use crate::config::{config, epoch_ms, log, metric};
use serde_json::json;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use window_vibrancy::{apply_acrylic, apply_mica, clear_acrylic, clear_mica};

pub const LABEL: &str = "settings";
pub const TITLE: &str = "外观设置";

/// 已存在就前置；否则在新线程里建窗（在主线程回调里同步建窗口，Windows 上有死锁风险）。
pub fn open(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.set_focus();
        return;
    }
    let t0 = epoch_ms();
    let handle = app.clone();
    std::thread::spawn(move || {
        let script = format!("window.__T0__ = {t0};");
        let built = WebviewWindowBuilder::new(&handle, LABEL, WebviewUrl::App("settings.html".into()))
            .title(TITLE)
            .initialization_script(script)
            .inner_size(720.0, 800.0)
            .center()
            .decorations(false)
            .transparent(true)
            .visible(false)
            .build();
        match built {
            Ok(win) => {
                // 失败（例如系统不支持）只记日志，窗口仍可用
                if let Err(e) = apply_material(&win, &config().material) {
                    log(&format!("设置窗口 材质 {} 失败 原因={e}", config().material));
                }
            }
            Err(e) => log(&format!("设置窗口 创建失败 原因={e}")),
        }
    });
}

/// 页面首帧已画完 → 显示窗口并记录“打开到可见”耗时。
pub fn on_first_frame(app: &AppHandle, t0: f64, raf_epoch: f64) {
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.show();
        let _ = win.set_focus();
        metric(json!({
            "kind": "settings_open",
            "raf_ms": raf_epoch - t0,
            "visible_ms": epoch_ms() - t0,
        }));
    }
}

/// 材质切换：mica / acrylic / none。
pub fn set_material(app: &AppHandle, kind: &str) -> Result<(), String> {
    let win = app.get_webview_window(LABEL).ok_or("设置窗口未打开")?;
    let _ = clear_mica(&win);
    let _ = clear_acrylic(&win);
    apply_material(&win, kind).map_err(|e| e.to_string())
}

fn apply_material(win: &tauri::WebviewWindow, kind: &str) -> Result<(), window_vibrancy::Error> {
    match kind {
        "mica" => apply_mica(win, None), // None = 跟随系统明暗
        "acrylic" => apply_acrylic(win, Some((18, 18, 20, 125))),
        _ => Ok(()),
    }
}
