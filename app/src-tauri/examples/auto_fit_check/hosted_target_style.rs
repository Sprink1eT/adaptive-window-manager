//! 托管靶窗使用普通扩展样式，显现时由 UI 线程调用 SW_SHOWNA。
//! 生产准入排除 WS_EX_NOACTIVATE 和 WS_EX_TOOLWINDOW。

pub(super) const HOSTED_TARGET_EX_STYLE: u32 = 0;
