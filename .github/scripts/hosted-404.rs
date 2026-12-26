//! 仅在托管验收副本替换示例 main。按原模块层级直接编译受测版本的三个生产模块。
//! 不调用面板或热键。观察限自建空窗进程，适配和撤销只经原 Controller。
#![windows_subsystem = "windows"]

#[allow(dead_code)]
#[path = "../../src/smart_tray"]
mod smart_tray {
    pub mod engine;
    pub mod rules;
    pub mod target;
}

use smart_tray::{
    engine::{Controller, Notice, Trial},
    rules, target,
};
use std::{
    env, fs, io::Write, path::PathBuf, process::ExitCode, sync::mpsc, thread, time::Duration,
};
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
    let old = rules::suggest_trial(layout, false).map_err(|_| 16u8)?;
    let new = rules::suggest_trial(layout, true).map_err(|_| 16u8)?;
    let cost = |r: Rect| r.width.abs_diff(start.width) + r.height.abs_diff(start.height);
    let between = rules::coords(start)
        .into_iter()
        .zip(rules::coords(old))
        .zip(rules::coords(new))
        .all(|((a, b), c)| (a.min(b)..=a.max(b)).contains(&c));
    if rules::suggest(layout) != Ok(old)
        || !rules::changed(start, old)
        || !rules::changed(start, new)
        || !rules::changed(old, new)
        || !between
        || cost(new) >= cost(old)
    {
        return Err(17);
    }
    Ok([old, new])
}

fn check() -> Result<(), u8> {
    let env = |name| env::var(name).map_err(|_| 10u8);
    let root = PathBuf::from(env("LOCALAPPDATA")?);
    let receipt = PathBuf::from(env("AWM_TEST_RECEIPT")?);
    let desktop = env("AWM_TEST_DESKTOP")?;
    if env("GITHUB_ACTIONS")? != "true"
        || env("RUNNER_ENVIRONMENT")? != "github-hosted"
        || env("GITHUB_REPOSITORY")? != "Sprink1eT/adaptive-window-manager"
        || env("GITHUB_EVENT_NAME")? != "workflow_dispatch"
        || env("GITHUB_REF")? != "refs/heads/codex/404-isolated-trial-check"
        || !desktop.starts_with("AWM404")
        || desktop.len() != 38
        || !desktop[6..].bytes().all(|b| b.is_ascii_hexdigit())
        || !root.is_absolute()
        || !root
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("awm-404-"))
        || receipt != root.join("receipt")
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
    let baseline = target::current(raw, &root, false).map_err(|_| 14u8)?;
    if baseline.snap != initial.0 {
        return Err(15);
    }
    let goals = goals(&baseline.layout)?;
    let empty = || {
        rules::load(&root.join("AdaptiveWM/smart-apps-v1.json")).is_ok_and(|rows| rows.is_empty())
    };
    if !empty() {
        return Err(18);
    }
    let (tx, rx) = mpsc::channel();
    let c = Controller::new(pid, move |notice| {
        let _ = tx.send(notice);
    })
    .map_err(|_| 19u8)?;
    let next = |code: u8| rx.recv_timeout(Duration::from_secs(4)).map_err(|_| code);
    let result = (|| -> Result<String, u8> {
        if !matches!(next(20)?, Notice::State(rows, _) if rows.is_empty()) {
            return Err(21);
        }
        let mut rows = String::new();
        for (i, goal) in goals.into_iter().enumerate() {
            let code = 30 + 10 * i as u8;
            let outer = outer_for_visible(goal, initial.1.margins).map_err(|_| code)?;
            if !empty()
                || sample() != Some(initial)
                || target::current(raw, &root, false).as_ref() != Ok(&baseline)
            {
                return Err(code + 1);
            }
            c.fit(raw, i == 1);
            let notice = next(code + 2)?;
            let actual = sample().ok_or(code + 3)?;
            if actual.0.identity != initial.0.identity || actual == initial {
                return Err(code + 4);
            }
            let exact = matches!(notice, Notice::FitDone(Ok(Trial::Adjusted(_))))
                && actual.1.visible == goal
                && actual.1.outer == outer
                && actual.0.placement.show_cmd == initial.0.placement.show_cmd
                && empty();

            // 即便目标有偏差也先让生产撤销检查同代与写后快照。不直接补写。
            c.undo(raw);
            if !matches!(next(code + 5)?, Notice::Undone) {
                return Err(code + 6);
            }
            let restored = sample().ok_or(code + 7)?;
            thread::sleep(Duration::from_millis(150));
            if restored != initial || sample() != Some(initial) || !empty() {
                return Err(code + 8);
            }
            if !exact {
                return Err(code + 9);
            }
            let frames = [
                initial.1.visible,
                initial.1.outer,
                goal,
                actual.1.visible,
                actual.1.outer,
                restored.1.visible,
                restored.1.outer,
            ];
            let row = [
                i as i32,
                baseline.layout.dpi,
                initial.0.placement.show_cmd as i32,
            ]
            .into_iter()
            .chain(baseline.layout.area)
            .chain(frames.into_iter().flat_map(rules::coords))
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(" ");
            rows.push_str(&row);
            rows.push('\n');
        }
        Ok(rows)
    })();
    c.stop();
    let stopped = matches!(next(50), Ok(Notice::Stopped));
    let rows = result?;
    if !stopped || sample() != Some(initial) || !empty() {
        return Err(51);
    }
    fs::File::create_new(receipt)
        .and_then(|mut f| f.write_all(rows.as_bytes()))
        .map_err(|_| 52)
}
