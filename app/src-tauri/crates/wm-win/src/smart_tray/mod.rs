//! 主程序与旧体验入口共用一个智能托盘。启动时由 UI 线程核验 PMv2、持有单实例锁。
mod activation;
#[cfg(windows)]
pub use activation::PageActivation;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod feedback;
#[cfg(all(windows, test))]
pub(crate) use engine::observe::withdrawn_for_test;
#[cfg(windows)]
mod key_page;
pub(crate) mod keys;
mod menu;
mod minimum;
// 非 Windows 上也运行面板的纯输入测试，不加载原生控件。
#[cfg(all(test, not(windows)))]
#[path = "ui/input.rs"]
mod panel_input;
mod recent;
mod resume;
mod rule_menu;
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
mod write_check;

#[cfg(windows)]
pub use ui::{apply_system_backdrop, run, run_with_session, run_with_status};

#[cfg(windows)]
impl crate::tray_session::Publisher {
    fn observe(&self, notice: &engine::Notice) {
        match notice {
            engine::Notice::State(rows, active, all, reset, _, memory) => {
                let mode = recent::Mode::from_state(
                    *active,
                    *all,
                    rows.iter().any(|r| r.enabled),
                    rows.is_empty(),
                );
                self.publish_policy(memory.map(|remembered| (mode, remembered)), *reset);
            }
            engine::Notice::Automatic(opening) => self.capture_opening(opening),
            engine::Notice::LoginChanged
            | engine::Notice::HintWithdrawn
            | engine::Notice::ExceptionStatus(_) => self.invalidate_state(),
            engine::Notice::Stopped => self.publish(None, false),
            _ => {}
        }
    }
}
