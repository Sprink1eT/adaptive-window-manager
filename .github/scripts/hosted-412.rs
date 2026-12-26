//! 由隔离脚本临时编入独立验证程序，永远不编入个人入口。
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use wm_win::{process_privacy, window_actions, window_observation, window_snapshot, window_write};

#[path = "window_signal/measure.rs"]
#[allow(dead_code)]
mod measure;

fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

fn verify() -> bool {
    let mut pid = 0;
    let hwnd = unsafe { GetForegroundWindow() };
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    !hwnd.0.is_null()
        && pid != 0
        && tid != 0
        && env("AWM_TEST_HWND") == (hwnd.0 as usize).to_string()
        && env("AWM_TEST_PID") == pid.to_string()
        && env("AWM_TEST_TID") == tid.to_string()
}

fn check() -> Result<(), i32> {
    if env("GITHUB_REPOSITORY") != "Sprink1eT/adaptive-window-manager"
        || env("GITHUB_REF") != "refs/heads/codex/412-window-size-evidence"
        || env("RUNNER_ENVIRONMENT") != "github-hosted"
        || env("GITHUB_EVENT_NAME") != "workflow_dispatch"
        || env("GITHUB_ACTIONS") != "true"
        || !env("AWM_TEST_DESKTOP").starts_with("AWM412")
    {
        return Err(120);
    }
    measure::init().map_err(|_| 121)?;
    if !verify() {
        return Err(122);
    }
    // 前台有变化就停止，绝不把校准对象改成临时来到前台的其他窗口。
    let raw = env("AWM_TEST_HWND").parse::<usize>().map_err(|_| 122)?;
    if env("AWM_TEST_CASE") == "3" {
        return match measure::stable(raw) {
            Err(reason) if reason.starts_with("隐私或保护窗口") => {
                println!("privacy_skipped");
                Ok(())
            }
            _ => Err(127),
        };
    }
    let selected = measure::stable(raw).map_err(|s| {
        if s.contains("核实窗口的显示保护") {
            130
        } else if s.contains("标题栏样式") {
            131
        } else if s.contains("隐私或保护窗口") {
            132
        } else if s.contains("变化") {
            133
        } else {
            123
        }
    })?;
    let before = selected.outer;
    let v = selected.visible;
    let a = selected.original;
    let b = selected.less;
    let dpi = selected.dpi();
    if !verify() {
        return Err(124);
    }
    let result = selected.ask_once().map_err(|s| {
        if s.contains("缩放口径") {
            134
        } else if s.contains("不一致") {
            135
        } else if s.contains("变化") {
            136
        } else {
            125
        }
    })?;
    if !verify() {
        return Err(126);
    }
    let [x, y] = result.baseline;
    let [w, h] = result.reply;
    let [old, trial] = result.caution.map(i32::from);
    println!(
        "{dpi} {} {} {} {} {} {} {} {} {x} {y} {w} {h} {old} {trial}",
        before.width, before.height, v.width, v.height, a.width, a.height, b.width, b.height
    );
    Ok(())
}

fn main() {
    if let Err(code) = check() {
        std::process::exit(code);
    }
}
