//! 主程序与旧体验入口共用一个智能托盘。启动时由 UI 线程核验 PMv2、持有单实例锁。
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod feedback;
#[cfg(windows)]
mod key_page;
mod keys;
mod menu;
mod minimum;
mod recent;
mod rules;
mod scope;
mod signal;
#[cfg(windows)]
mod target;
#[cfg(windows)]
mod tray;
mod trials;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
pub use ui::run;
