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
use wm_win::{ensure_and_verify_pm_v2, window_snapshot::read_window_snapshot, SingleInstanceGuard};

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
    let bound = move || {
        let mut owner = 0;
        let h = HWND(raw as _);
        unsafe {
            raw != 0
                && pid != 0
                && pid != std::process::id()
                && GetForegroundWindow() == h
                && GetWindowThreadProcessId(h, Some(&mut owner)) != 0
                && owner == pid
        }
    };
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
        if !bound()
            || !matches!(
                trial.perform(&preview, raw),
                ResultKind::Applied { exact: true }
            )
        {
            return Err(21);
        }
        let actual = trial.original.current().ok_or(22u8)?;
        if !bound()
            || actual.sample.frame != preview.suggested
            || actual.snap.placement.show_cmd != baseline.placement.show_cmd
            || trial.applied.as_ref() != Some(&actual)
        {
            return Err(23);
        }
        if !matches!(trial.perform(&preview, raw), ResultKind::Restored) || trial.applied.is_some()
        {
            return Err(24);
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
