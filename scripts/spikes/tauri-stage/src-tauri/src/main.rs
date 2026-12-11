// Release 下不要控制台窗口
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod hotkey;
mod settings;
mod stage;
mod win32;

use config::{config, epoch_ms, metric, StageMode};
use serde_json::json;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, RunEvent};

/// 舞台层页面首帧（M3）：t0=WM_HOTKEY，raf1=第一次 rAF 回调，raf2=第二次（首帧已提交之后）。
#[tauri::command]
async fn stage_first_frame(t0: f64, raf1: f64, raf2: f64, visibility: String) {
    metric(json!({ "kind": "stage_first_frame", "t0": t0, "first_frame_ms": raf1 - t0,
        "second_frame_ms": raf2 - t0, "visibility": visibility, "mode": format!("{:?}", config().mode) }));
}

#[tauri::command]
async fn stage_frames(intervals: Vec<f64>, particles: u32) {
    metric(json!({ "kind": "stage_frames", "particles": particles, "intervals": intervals }));
}

#[tauri::command]
async fn stage_ready(app: AppHandle) {
    stage::on_page_ready(&app);
}

#[tauri::command]
async fn stage_done(app: AppHandle) {
    stage::finish(&app);
}

#[tauri::command]
async fn settings_ready(app: AppHandle, t0: f64, raf_epoch: f64) {
    settings::on_first_frame(&app, t0, raf_epoch);
}

#[tauri::command]
async fn set_material(app: AppHandle, kind: String) -> Result<(), String> {
    settings::set_material(&app, &kind)
}

/// 热键分发。M4 = SetWindowPos 完成时刻 - WM_HOTKEY 时刻；舞台层在落位之后才启动。
fn on_hotkey(app: &AppHandle, id: i32, t0: f64) {
    match id {
        hotkey::ID_ARRANGE => {
            if let Some(done) = win32::arrange_left_third() {
                metric(json!({ "kind": "arrange", "t0": t0, "setpos_ms": epoch_ms() - t0 }));
                stage::play(app, stage::payload(t0, done.target, done.monitor));
            }
        }
        hotkey::ID_UNDO => win32::undo(),
        hotkey::ID_SETTINGS => settings::open(app),
        _ => {}
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?,
            &MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?,
        ],
    )?;
    TrayIconBuilder::new()
        .icon(app.default_window_icon().expect("缺少图标").clone())
        .tooltip("AWM Tauri Spike")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "settings" => settings::open(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    metric(json!({ "kind": "tray_ready", "epoch_ms": epoch_ms() }));
    Ok(())
}

fn main() {
    config::init();
    // 与 Python 版一致：Per-Monitor V2，所有坐标为物理像素（tao 通常已设置，重复设置返回失败可忽略）
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            stage_first_frame, stage_frames, stage_ready, stage_done, settings_ready, set_material
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            build_tray(&handle)?;
            hotkey::spawn(handle.clone(), on_hotkey);
            if config().mode != StageMode::OnDemand {
                stage::build(&handle, None)?;
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Tauri 启动失败");
    app.run(|_, event| {
        // 关掉最后一个窗口时不退出：托盘常驻，只有“退出”菜单才退出
        if let RunEvent::ExitRequested { api, code, .. } = event {
            if code.is_none() {
                api.prevent_exit();
            }
        }
    });
}
