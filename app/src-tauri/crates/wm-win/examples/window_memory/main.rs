//! 旧体验入口复用主程序的智能托盘，不接受其他启动参数。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    if std::env::args_os().nth(1).is_some() {
        std::process::exit(1);
    }
    wm_win::smart_tray::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("智能托盘需要 Windows 桌面。");
    std::process::exit(1);
}
