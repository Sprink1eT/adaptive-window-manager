//! 仅托管验收替换示例 main。调用原产品的采样、试用和撤销，不驱动预览 UI。
#![windows_subsystem = "windows"]

mod comparison;
#[allow(dead_code)] // 原来的确认框和窗口绘制只编译、不调用。
mod desktop;
mod trial;
mod view;

use std::{env, io::Write, path::PathBuf, process::ExitCode, thread, time::Duration};
use trial::{ResultKind, Trial};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
use wm_win::{
    current_thread_dpi_awareness, ensure_and_verify_pm_v2, window_snapshot::read_window_snapshot,
    SingleInstanceGuard,
};

fn main() -> ExitCode {
    check().err().unwrap_or(0).into()
}

fn check() -> Result<(), u8> {
    let env = |name| env::var(name).map_err(|_| 10u8);
    let root = PathBuf::from(env("LOCALAPPDATA")?);
    let receipt = PathBuf::from(env("AWM_TEST_RECEIPT")?);
    if env("RUNNER_ENVIRONMENT")? != "github-hosted"
        || env("GITHUB_EVENT_NAME")? != "workflow_dispatch"
        || env("GITHUB_REF")? != "refs/heads/codex/364-window-try-check"
        || !env("AWM_TEST_DESKTOP")?.starts_with("AWM364")
        || !root.is_absolute()
        || !root
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("awm-364-"))
        || receipt != root.join("receipt")
        || receipt.exists()
    {
        return Err(10);
    }
    let raw = env("AWM_TEST_HWND")?.parse::<usize>().map_err(|_| 10u8)?;
    let pid = env("AWM_TEST_PID")?.parse::<u32>().map_err(|_| 10u8)?;
    let hwnd = HWND(raw as _);
    let owned = move || {
        let mut owner = 0;
        let h = HWND(raw as _);
        unsafe {
            raw != 0
                && pid != 0
                && pid != std::process::id()
                && GetWindowThreadProcessId(h, Some(&mut owner)) != 0
                && owner == pid
        }
    };
    let foreground = move || unsafe { GetForegroundWindow().0 as usize == raw };
    let bound = || foreground() && owned();
    if !ensure_and_verify_pm_v2().actual_level.is_pm_v2() || !bound() {
        return Err(11);
    }
    let _instance = SingleInstanceGuard::acquire()
        .map_err(|_| 12u8)?
        .ok_or(12u8)?;
    let _watch = desktop::Watch::start(hwnd).map_err(|_| 13u8)?;
    let baseline = read_window_snapshot(hwnd).map_err(|_| 14u8)?;
    let (target, preview) = desktop::capture(hwnd).map_err(|_| 15u8)?;
    if !bound()
        || target.handle != raw
        || target.snap != baseline
        || read_window_snapshot(hwnd) != Ok(baseline)
    {
        return Err(16);
    }
    if !preview.actionable() {
        return Err(17);
    }

    // 与产品一样，在后台线程进行写入；主线程继续接收指定窗口生命周期事件。
    let worker = thread::spawn(move || -> Result<(), u8> {
        let mut trial = Trial::new(target);
        for undo in [false, true] {
            let pre = if undo { 35u8 } else { 31 };
            if !current_thread_dpi_awareness().is_pm_v2() {
                return Err(pre);
            }
            if !owned() {
                return Err(pre + 1);
            }
            if !foreground() {
                return Err(pre + 2);
            }

            // 失败码 = 应用 110 / 撤销 180 + 产品返回分类 × 10 + 外部回读分类。
            let outcome = trial.perform(&preview, raw);
            let kind = match outcome {
                ResultKind::Applied { exact: true } => 0,
                ResultKind::Applied { exact: false } => 1,
                ResultKind::Restored => 2,
                ResultKind::Negligible => 3,
                ResultKind::Unchanged => 4,
                ResultKind::Refused => 5,
                ResultKind::Uncertain => 6,
            };
            let code = (if undo { 180u8 } else { 110 }) + 10 * kind;
            if !owned() {
                return Err(code);
            }
            if !foreground() {
                return Err(code + 1);
            }
            let actual = trial.original.current().ok_or(code + 2)?;
            if !foreground() {
                return Err(code + 1);
            }
            if actual.snap.placement.show_cmd != baseline.placement.show_cmd {
                return Err(code + 9);
            }
            let frame = actual.sample.frame;
            let goal = if undo {
                preview.sample.frame
            } else {
                preview.suggested
            };
            let passed = if undo {
                matches!(outcome, ResultKind::Restored)
                    && trial.applied.is_none()
                    && actual.snap == baseline
            } else {
                matches!(outcome, ResultKind::Applied { exact: true })
                    && trial.applied.as_ref() == Some(&actual)
                    && frame == goal
            };
            if !passed {
                let observed = match () {
                    _ if actual.snap == baseline => 3,
                    _ if frame == preview.suggested => 4,
                    _ if frame == preview.sample.frame => 5,
                    _ if frame.x == goal.x && frame.y == goal.y => 6,
                    _ if frame.width == goal.width && frame.height == goal.height => 7,
                    _ => 8,
                };
                return Err(code + observed);
            }
        }
        Ok(())
    });
    while !worker.is_finished() {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = DispatchMessageW(&msg);
            }
        }
        thread::sleep(Duration::from_millis(8));
    }
    worker.join().map_err(|_| 25u8)??;
    // 全快照包含原始摆放、show_cmd、外框与 DWM 可见框。
    if !bound() || read_window_snapshot(hwnd) != Ok(baseline) {
        return Err(26);
    }
    std::fs::File::create_new(receipt)
        .and_then(|mut file| file.write_all(b"AWM_364_PASS\n"))
        .map_err(|_| 30)
}
