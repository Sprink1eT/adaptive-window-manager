//! 仅限显式手测，一次启动只处理一轮。真实验收另按安全流程授权。
#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    use wm_core::selection::Phase;
    use wm_win::selection::native::{preview_hint, run_once, Error};

    let preview = std::env::args_os().skip(1).eq(["--hint-only"]);
    if !preview && !std::env::args_os().skip(1).eq(["--start"]) {
        eprintln!("selection_check --hint-only   只显示 6 秒提示，不注册按键");
        eprintln!("selection_check --start   5 秒后选择前台窗，切窗加选，Backspace 撤回，Enter 确认，Esc 取消");
        return ExitCode::FAILURE;
    }
    if !wm_win::ensure_and_verify_pm_v2().actual_level.is_pm_v2() {
        let mode = if preview { "hint" } else { "selection" };
        println!("{mode}=error reason={:?}", Error::Dpi);
        return ExitCode::FAILURE;
    }
    if preview {
        return match preview_hint() {
            Ok(()) => {
                println!("hint=painted cleanup=ok");
                ExitCode::SUCCESS
            }
            Err(e) => {
                println!("hint=error reason={e:?}");
                ExitCode::FAILURE
            }
        };
    }
    println!("selection=waiting delay_ms=5000");
    std::thread::sleep(std::time::Duration::from_secs(5));
    // 不接触用户配置与数据库。内置隐私名单仍生效，所有合资格窗口均只计数。
    match run_once(vec![]) {
        Ok(snapshot) => {
            let status = match snapshot.phase {
                Phase::Cancelled => "cancelled",
                Phase::Confirmed => "confirmed",
                Phase::Collecting => unreachable!(),
            };
            println!("selection={status} count={} cleanup=ok", snapshot.count);
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!("selection=error reason={error:?}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Windows only");
}
