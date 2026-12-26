//! 适窗智能托盘。只对明确授权的新窗自动判断，操作期间不读取窗口内容。
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod feedback;
#[cfg(windows)]
mod key_page;
#[cfg(any(windows, test))]
mod keys;
#[cfg(any(windows, test))]
mod rules;
#[cfg(windows)]
mod target;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    ui::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("智能托盘需要 Windows 桌面。");
    std::process::exit(1);
}
