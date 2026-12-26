//! #411 只在独立的托管副本替换示例入口。正式主程序尚未启动。
//! 校准自建前台空窗，预置两份隔离授权供主程序读取。不安装观察器，不调整任何窗口。
#![windows_subsystem = "windows"]

#[allow(dead_code)]
#[path = "../../src/smart_tray"]
mod smart_tray {
    pub mod rules;
    pub mod target;
}

use smart_tray::{rules, target};
use std::{env, fs, io::Write, path::PathBuf, process::ExitCode, thread, time::Duration};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};
use wm_core::frame_geometry::{outer_for_visible, Rect};
use wm_win::{
    ensure_and_verify_pm_v2, process_privacy, window_actions,
    window_actions::snapshot_has_trusted_dwm_frame,
    window_observation, window_snapshot,
    window_snapshot::{read_window_snapshot, WindowFrame, WindowState},
    window_write, SingleInstanceGuard,
};

fn main() -> ExitCode {
    check().err().unwrap_or(0).into()
}

// 不在桌面上搜索能通过的例子。按初始实测框前置校验，不可区分时停止。
fn goals(layout: &rules::Layout) -> Result<[Rect; 2], u8> {
    let start = layout.rect();
    let old = rules::suggest(layout).map_err(|_| 16u8)?;
    let new = rules::suggest_trial(layout, true).map_err(|_| 16u8)?;
    let cost = |r: Rect| r.width.abs_diff(start.width) + r.height.abs_diff(start.height);
    if cost(new) == 0 || cost(new) >= cost(old) {
        return Err(17);
    }
    Ok([old, new])
}

fn check() -> Result<(), u8> {
    let env = |name| env::var(name).map_err(|_| 10u8);
    let root = PathBuf::from(env("LOCALAPPDATA")?);
    let receipt = root.join("geometry");
    let desktop = env("AWM_TEST_DESKTOP")?;
    if env("GITHUB_ACTIONS")? != "true"
        || env("RUNNER_ENVIRONMENT")? != "github-hosted"
        || env("GITHUB_REPOSITORY")? != "Sprink1eT/adaptive-window-manager"
        || env("GITHUB_EVENT_NAME")? != "workflow_dispatch"
        || env("GITHUB_REF")? != "refs/heads/codex/411-single-open-acceptance"
        || !desktop.starts_with("AWM411")
        || desktop.len() != 38
        || !desktop[6..].bytes().all(|b| b.is_ascii_hexdigit())
        || !root.is_absolute()
        || !root
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("awm-411-"))
        || receipt.exists()
    {
        return Err(10);
    }
    let raw = env("AWM_TEST_HWND")?.parse::<usize>().map_err(|_| 10u8)?;
    let pid = env("AWM_TEST_PID")?.parse::<u32>().map_err(|_| 10u8)?;
    let tid = env("AWM_TEST_TID")?.parse::<u32>().map_err(|_| 10u8)?;
    if raw == 0
        || pid == 0
        || tid == 0
        || pid == std::process::id()
        || !ensure_and_verify_pm_v2().actual_level.is_pm_v2()
    {
        return Err(11);
    }
    let _instance = SingleInstanceGuard::acquire()
        .map_err(|_| 12u8)?
        .ok_or(12u8)?;
    let hwnd = HWND(raw as _);
    let sample = || {
        let mut owner = 0;
        if unsafe { GetForegroundWindow() } != hwnd
            || unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) } != tid
            || owner != pid
        {
            return None;
        }
        let snap = read_window_snapshot(hwnd).ok()?;
        let WindowFrame::Current(frame) = snap.frame else {
            return None;
        };
        (snap.state == WindowState::Normal && snapshot_has_trusted_dwm_frame(&snap))
            .then_some((snap, frame))
    };
    // 空窗所在的 UI 线程继续分发消息，等首次绘制结束再核对双框。
    thread::sleep(Duration::from_millis(150));
    let initial = sample().ok_or(13u8)?;
    let baseline = target::current(raw, &root, true).map_err(|_| 14u8)?;
    if baseline.snap != initial.0 {
        return Err(15);
    }
    let goals = goals(&baseline.layout)?;
    let old_outer = outer_for_visible(goals[0], initial.1.margins).map_err(|_| 18u8)?;
    let layout = &baseline.layout;
    for i in 0..=2 {
        let dir = root.join(i.to_string());
        fs::create_dir(&dir).map_err(|_| 19u8)?;
        let path = dir.join("AdaptiveWM/smart-apps-v1.json");
        if i == 0 {
            continue;
        }
        // 2 是反向测试数据，当前用户界面只可认可原建议。两项尺寸均与起始尺寸不同。
        let row = rules::Rule::approved(layout, goals[i - 1]);
        if row.allows(layout, goals[0]) != (i == 1) || row.allows(layout, goals[1]) != (i == 2) {
            return Err(20);
        }
        rules::save(&path, std::slice::from_ref(&row)).map_err(|_| 21u8)?;
        if rules::load(&path).map_err(|_| 22u8)? != [row] {
            return Err(23);
        }
    }
    if sample() != Some(initial) {
        return Err(24);
    }
    let frames = [
        initial.1.visible,
        initial.1.outer,
        goals[0],
        old_outer,
        goals[1],
    ];
    let row = [layout.dpi]
        .into_iter()
        .chain(layout.area)
        .chain(frames.into_iter().flat_map(rules::coords))
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    fs::File::create_new(receipt)
        .and_then(|mut f| f.write_all(row.as_bytes()))
        .map_err(|_| 25)
}
