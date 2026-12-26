//! 仅托管验收时替换 main。保留产品引擎与门禁，受测进程仅含一个自建普通窗。
#![windows_subsystem = "windows"]

#[allow(dead_code)] // 体验面板里的其他命令只编译，不调用。
mod engine;
mod feedback;
#[allow(dead_code)]
mod keys;
mod rules;
mod target;

use engine::{Controller, Notice, Trial};
use std::{
    env, fs, io::Write, path::PathBuf, process::ExitCode, sync::mpsc, thread, time::Duration,
};
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS},
        WindowsAndMessaging::*,
    },
};
use wm_core::hotkey::HotkeyCombo;
use wm_win::{
    ensure_and_verify_pm_v2,
    window_actions::snapshot_has_trusted_dwm_frame,
    window_snapshot::{read_window_snapshot, WindowFrame, WindowState},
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
        || env("GITHUB_REF")? != "refs/heads/codex/373-quick-check"
        || !env("AWM_TEST_DESKTOP")?.starts_with("AWM373")
        || !root.is_absolute()
        || !root
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("awm-373-"))
        || receipt != root.join("receipt")
        || receipt.exists()
    {
        return Err(10);
    }
    let raw = env("AWM_TEST_HWND")?.parse::<usize>().map_err(|_| 10u8)?;
    let pid = env("AWM_TEST_PID")?.parse::<u32>().map_err(|_| 10u8)?;
    let hwnd = HWND(raw as _);
    let sample = || {
        let mut owner = 0;
        if raw == 0
            || unsafe { GetForegroundWindow() } != hwnd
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
    if pid == 0 || pid == std::process::id() || !ensure_and_verify_pm_v2().actual_level.is_pm_v2() {
        return Err(11);
    }
    let _instance = SingleInstanceGuard::acquire()
        .map_err(|_| 12u8)?
        .ok_or(12u8)?;
    let initial = sample().ok_or(13u8)?;
    let target = target::current(raw, &root, false).map_err(|_| 14u8)?;
    if target.snap != initial.0 {
        return Err(15);
    }
    let goal = rules::suggest(&target.layout).map_err(|_| 16u8)?;
    if goal == initial.1 {
        return Err(17);
    }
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
    let next = |stage: u8| match rx.recv_timeout(Duration::from_secs(5)) {
        Err(_) => Err(stage),
        Ok(Notice::Problem(_) | Notice::FitDone(Err(_)) | Notice::UndoFailed(_)) => Err(stage + 1),
        Ok(other) => Ok(other),
    };
    let result = (|| -> Result<(), u8> {
        if !matches!(next(20)?, Notice::State(rows,_) if rows.is_empty())
            || sample() != Some(initial)
        {
            return Err(22);
        }
        c.fit(raw);
        if !matches!(next(23)?, Notice::FitDone(Ok(Trial::Adjusted(text))) if !text.is_empty()) {
            return Err(25);
        }
        let applied = sample().ok_or(26u8)?;
        if applied.0.identity != initial.0.identity || applied.1 != goal || !empty() {
            return Err(27);
        }
        c.fit(raw);
        if !matches!(next(30)?, Notice::FitDone(Ok(Trial::Kept))) || sample() != Some(applied) {
            return Err(32);
        }
        check_feedback(hwnd)?;
        if sample() != Some(applied) || !empty() {
            return Err(33);
        }
        c.undo(raw);
        if !matches!(next(40)?, Notice::Undone) || sample() != Some(initial) {
            return Err(42);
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
    if !empty() || sample() != Some(initial) {
        return Err(46);
    }
    check_shortcuts()?;
    fs::File::create_new(receipt)
        .and_then(|mut file| file.write_all(b"AWM_373_PASS\n"))
        .map_err(|_| 50)
}

fn check_feedback(target: HWND) -> Result<(), u8> {
    unsafe {
        let popup = feedback::show(HWND::default(), "暂时保留原样").ok_or(51u8)?;
        let mut owner = 0;
        if GetWindowThreadProcessId(popup, Some(&mut owner)) == 0
            || owner != std::process::id()
            || !IsWindowVisible(popup).as_bool()
        {
            return Err(52);
        }
        let mut msg = MSG::default();
        let started = std::time::Instant::now();
        while IsWindow(popup).as_bool() && started.elapsed() < Duration::from_secs(5) {
            if GetForegroundWindow() != target {
                return Err(53);
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = DispatchMessageW(&msg);
            }
            thread::sleep(Duration::from_millis(10));
        }
        if IsWindow(popup).as_bool() {
            let _ = DestroyWindow(popup);
            return Err(54);
        }
    }
    Ok(())
}

fn check_shortcuts() -> Result<(), u8> {
    let old = keys::parse(keys::PRESETS[0]).map_err(|_| 60u8)?;
    let new = keys::parse(keys::PRESETS[1]).map_err(|_| 61u8)?;
    let mut bindings = keys::Shortcuts::new(HWND::default());
    bindings.apply(old, || Ok(())).map_err(|_| 62u8)?;
    // 独立线程占用第二组撤销组合。回滚后再验证原撤销组合仍被占用；从不发送按键。
    let (tx, ready) = mpsc::channel();
    let (release, wait) = mpsc::channel::<()>();
    let holder = thread::spawn(move || unsafe {
        let register = |id, k: HotkeyCombo| {
            RegisterHotKey(
                HWND::default(),
                id,
                HOT_KEY_MODIFIERS(u32::from(k.register_modifiers(false))),
                u32::from(k.vk()),
            )
        };
        if register(4444, new[2]).is_err() {
            return false;
        }
        let _ = tx.send(());
        let _ = wait.recv();
        let kept = register(4445, old[2]).is_err();
        if !kept {
            let _ = UnregisterHotKey(HWND::default(), 4445);
        }
        UnregisterHotKey(HWND::default(), 4444).is_ok() && kept
    });
    let rolled_back = ready.recv().is_ok()
        && bindings.apply(new, || Ok(())).is_err()
        && bindings.active() == Some(old);
    drop(release);
    if !matches!(holder.join(), Ok(true)) || !rolled_back {
        return Err(63);
    }
    let failed = bindings.apply(new, || Err("save_refused".into()));
    if failed != Err("save_refused".into()) || bindings.active() != Some(old) {
        return Err(66);
    }
    bindings.apply(new, || Ok(())).map_err(|_| 64u8)?;
    if bindings.active() != Some(new) {
        return Err(65);
    }
    Ok(())
}
