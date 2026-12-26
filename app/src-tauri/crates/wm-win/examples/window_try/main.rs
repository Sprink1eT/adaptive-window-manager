//! #363 独立单窗试用。预览不改窗，只有用户点应用或撤销才启动写入。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod comparison;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod trial;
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
    eprintln!("单窗试用需要 Windows 桌面。");
    std::process::exit(1);
}
