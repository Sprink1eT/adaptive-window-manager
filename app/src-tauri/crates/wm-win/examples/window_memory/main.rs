//! 日常布局记忆。用户选择当前窗后才允许同类新窗复用，不从拖动、沉默或推荐学习。
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod engine;
#[cfg(any(windows, test))]
mod rules;
#[cfg(windows)]
mod target;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    ui::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("布局记忆需要 Windows 桌面。");
    std::process::exit(1);
}
