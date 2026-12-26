//! #361 手动启动的资源管理器只读预览。独立于托盘和自动适配运行。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod comparison;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod view;

#[cfg(windows)]
fn main() {
    if let Err(reason) = desktop::run() {
        desktop::explain(reason);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("只读预览需要 Windows 桌面。");
    std::process::exit(1);
}
