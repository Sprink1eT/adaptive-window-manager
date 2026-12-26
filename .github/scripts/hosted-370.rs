//! 仅托管验收时替换 main。保留产品引擎与门禁，受测进程仅含三个自建普通窗。
#![windows_subsystem = "windows"]

#[allow(dead_code)] // 体验面板里的其他命令只编译，不调用。
mod engine;
mod rules;
mod target;

use engine::{Controller, Notice};
use std::{
    env, fs, io::Write, path::PathBuf, process::ExitCode, sync::mpsc, thread, time::Duration,
};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};
use wm_core::frame_geometry::Rect;
use wm_win::{
    ensure_and_verify_pm_v2,
    window_actions::snapshot_has_trusted_dwm_frame,
    window_snapshot::{read_window_snapshot, WindowFrame, WindowSnapshot, WindowState},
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
        || env("GITHUB_REF")? != "refs/heads/codex/370-smart-check"
        || !env("AWM_TEST_DESKTOP")?.starts_with("AWM370")
        || !root.is_absolute()
        || !root
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("awm-370-"))
        || receipt != root.join("receipt")
        || receipt.exists()
    {
        return Err(10);
    }
    let raw = env("AWM_TEST_HWND")?.parse::<usize>().map_err(|_| 10u8)?;
    let pid = env("AWM_TEST_PID")?.parse::<u32>().map_err(|_| 10u8)?;
    let foreground = |h| unsafe { GetForegroundWindow().0 as usize == h };
    let sample = |h: usize| -> Option<(WindowSnapshot, Rect)> {
        let mut owner = 0;
        let hwnd = HWND(h as _);
        if h == 0
            || unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) } == 0
            || owner != pid
        {
            return None;
        }
        let snap = read_window_snapshot(hwnd).ok()?;
        let WindowFrame::Current(frame) = snap.frame else {
            return None;
        };
        (snap.state == WindowState::Normal && snapshot_has_trusted_dwm_frame(&snap))
            .then_some((snap, frame.visible))
    };
    if pid == 0
        || pid == std::process::id()
        || !ensure_and_verify_pm_v2().actual_level.is_pm_v2()
        || !foreground(raw)
    {
        return Err(11);
    }
    let _instance = SingleInstanceGuard::acquire()
        .map_err(|_| 12u8)?
        .ok_or(12u8)?;
    let a = sample(raw).ok_or(13u8)?;
    let (tx, rx) = mpsc::channel();
    let c = Controller::new(pid, move |notice| {
        let _ = tx.send(notice);
    })
    .map_err(|_| 14u8)?;
    let next = |stage: u8| match rx.recv_timeout(Duration::from_secs(5)) {
        Err(_) => Err(stage),
        Ok(Notice::Problem(_)) => Err(stage + 1),
        Ok(other) => Ok(other),
    };
    let result = (|| -> Result<(), u8> {
        if !matches!(next(15)?, Notice::State(rows,true) if rows.is_empty()) {
            return Err(17);
        }
        c.select(raw);
        if !matches!(next(20)?, Notice::Confirm(_)) || !foreground(raw) || sample(raw) != Some(a) {
            return Err(22);
        }
        c.confirm(true);
        if !matches!(next(23)?, Notice::State(rows,true) if rows.len()==1 && rows[0].2)
            || !matches!(next(23)?, Notice::Saved)
        {
            return Err(25);
        }
        thread::sleep(Duration::from_millis(1400));
        if !foreground(raw) || sample(raw) != Some(a) {
            return Err(26);
        }
        fs::File::create_new(root.join("create-b")).map_err(|_| 27u8)?;
        if !matches!(next(30)?, Notice::Applied(_)) {
            return Err(32);
        }

        // B 的原始外框由创建方保存并独立复核，避免争抢自动调整前的采样时机。
        let b = fs::read_to_string(root.join("b-ready"))
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or(33u8)?;
        if b == raw || !foreground(b) || sample(raw) != Some(a) {
            return Err(34);
        }
        let (moved, applied) = sample(b).ok_or(35u8)?;
        if moved.identity == a.0.identity || applied == a.1 {
            return Err(36);
        }
        c.undo(b);
        if !matches!(next(40)?, Notice::Undone) {
            return Err(42);
        }
        let (restored, visible) = sample(b).ok_or(43u8)?;
        if !foreground(b)
            || restored.identity != moved.identity
            || restored.placement.show_cmd != moved.placement.show_cmd
            || visible != a.1
            || sample(raw) != Some(a)
        {
            return Err(44);
        }
        // 在 B 撤销后用它自己的原始框、工作区、DPI 重算，不以授权时 A 的框作推荐值。
        let original = target::current(b, &root, false).map_err(|_| 46u8)?;
        if original.snap != restored || rules::suggest(&original.layout) != Ok(applied) {
            return Err(47);
        }

        // 暂停后新开同样的 C，等待超过新窗发现及写入时限；单次操作仍须另行触发。
        c.enable(false);
        let key = original.layout.key;
        if !matches!(next(51)?,Notice::State(rows, false) if rows.len()==1 && rows[0].0==key && rows[0].2)
        {
            return Err(53);
        }
        fs::File::create_new(root.join("create-c")).map_err(|_| 54u8)?;
        let ready = root.join("c-ready");
        for _ in 0..100 {
            if ready.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let third = fs::read_to_string(ready)
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or(55u8)?;
        if third == raw
            || third == b
            || !foreground(third)
            || !matches!(
                rx.recv_timeout(Duration::from_millis(1500)),
                Err(mpsc::RecvTimeoutError::Timeout)
            )
        {
            return Err(56);
        }
        let initial = sample(third).ok_or(57u8)?;
        if !foreground(third) || initial.1 != a.1 || sample(b) != Some((restored, visible)) {
            return Err(58);
        }
        fs::File::create_new(root.join("manual-c")).map_err(|_| 59u8)?;
        c.fit(third);
        if !matches!(next(60)?, Notice::Applied(_))
            || !foreground(third)
            || !matches!(sample(third),Some((snap,frame)) if snap.identity==initial.0.identity && frame==applied)
        {
            return Err(62);
        }
        if !matches!(next(69)?, Notice::FitDone) {
            return Err(71);
        }
        c.undo(third);
        if !matches!(next(63)?, Notice::Undone)
            || !foreground(third)
            || sample(third) != Some(initial)
            || sample(b) != Some((restored, visible))
            || sample(raw) != Some(a)
        {
            return Err(65);
        }
        c.forget(key);
        if !matches!(next(66)?,Notice::State(rows,false) if rows.is_empty()) {
            return Err(68);
        }
        Ok(())
    })();
    c.stop();
    let mut clean = true;
    let stopped = loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Notice::Stopped) => break clean,
            Ok(_) => clean = false,
            Err(_) => break false,
        }
    };
    result?;
    if !stopped {
        return Err(45);
    }
    fs::File::create_new(receipt)
        .and_then(|mut file| file.write_all(b"AWM_370_PASS\n"))
        .map_err(|_| 50)
}
