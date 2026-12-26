//! 主程序与旧体验入口共用一个智能托盘。启动时由 UI 线程核验 PMv2、持有单实例锁。
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod feedback;
#[cfg(windows)]
mod key_page;
mod keys;
mod minimum;
mod recent;
mod rules;
mod signal;
#[cfg(windows)]
mod target;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
pub use ui::run;
