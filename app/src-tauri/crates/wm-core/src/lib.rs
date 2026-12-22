//! 纯逻辑层（无平台依赖）。
//!
//! 只放与操作系统无关、可单测的决定：例如本机日志/调试目录的拼法。
//! 这样真实的 `%LOCALAPPDATA%` 解析留给绑定层，纯函数本身不读环境、不写盘。

use std::path::{Path, PathBuf};
use std::time::Duration;

/// 应用在本机数据目录下的根目录名（与旧版一致，便于并存时认出同一产品）。
pub const APP_NAME: &str = "AdaptiveWM";

/// 日志目录：`<local_app_data>/AdaptiveWM/logs`。
/// 规则要求日志只写本机该目录，禁止存标题/截图/密钥。
pub fn log_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join(APP_NAME).join("logs")
}

/// 调试图目录：`<local_app_data>/AdaptiveWM/debug`（空壳阶段不写图，仅约定路径）。
pub fn debug_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join(APP_NAME).join("debug")
}

/// 托盘注册确认的有限宽限：任务栏（Explorer）正在启动/恢复时图标可能延迟出现，
/// 给它这段时间；超过仍无法确认就判定失败并退出，绝不无限等待。
pub const TRAY_CONFIRM_TIMEOUT: Duration = Duration::from_secs(5);

/// 后台确认检查的间隔：短查即可，避免忙等占 CPU。
pub const TRAY_CONFIRM_INTERVAL: Duration = Duration::from_millis(250);

/// 托盘真实注册（Shell_NotifyIconGetRect 能查到图标）的确认状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayRegistrationState {
    /// 尚未确认：还没查到图标，也还没到期。
    Pending,
    /// 已确认图标真实注册：只有这一态允许记「就绪」日志。
    Ready,
    /// 宽限到期仍未确认：终态，此后不再变就绪（不假报）。
    Failed,
}

/// 托盘注册确认状态机（纯逻辑，不查系统、不睡线程）。
///
/// 背景：tray-icon 0.27 在 Windows 上 `Shell_NotifyIcon(NIM_ADD)` 失败时
/// 仍返回 Ok（指望任务栏恢复消息重注册），所以「构建成功」不等于图标出现。
/// 绑定层在后台周期性地把「是否查到图标 + 已过时间」喂给本状态机：
/// 查到 → Ready；到期没查到 → Failed；其余 → Pending 继续等。
pub struct TrayRegistrationWatch {
    timeout: Duration,
    state: TrayRegistrationState,
}

impl TrayRegistrationWatch {
    /// 新建观察器，初始为 Pending。
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            state: TrayRegistrationState::Pending,
        }
    }

    /// 喂入一次检查结果并返回当前状态。Ready 后忽略后续输入保持 Ready；
    /// Failed 为终态，后续查到也不改判（到期失败就是失败）。
    pub fn observe(&mut self, elapsed: Duration, registered: bool) -> TrayRegistrationState {
        if self.state != TrayRegistrationState::Pending {
            return self.state;
        }
        self.state = if registered {
            TrayRegistrationState::Ready
        } else if elapsed >= self.timeout {
            TrayRegistrationState::Failed
        } else {
            TrayRegistrationState::Pending
        };
        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_dir_拼在应用目录下() {
        #[cfg(windows)]
        let base = Path::new(r"C:\Users\example\AppData\Local");
        #[cfg(not(windows))]
        let base = Path::new("/home/example/.local/share");
        let path = log_dir(base);

        assert_eq!(path.strip_prefix(base), Ok(Path::new("AdaptiveWM/logs")));
        #[cfg(windows)]
        assert_eq!(
            path,
            Path::new(r"C:\Users\example\AppData\Local\AdaptiveWM\logs")
        );
    }

    #[test]
    fn 托盘注册立即确认即就绪() {
        let mut watch = TrayRegistrationWatch::new(std::time::Duration::from_secs(5));
        assert_eq!(
            watch.observe(std::time::Duration::ZERO, true),
            TrayRegistrationState::Ready
        );
    }

    #[test]
    fn 托盘注册延迟确认才就绪且之前不假报() {
        let mut watch = TrayRegistrationWatch::new(std::time::Duration::from_secs(5));
        assert_eq!(
            watch.observe(std::time::Duration::ZERO, false),
            TrayRegistrationState::Pending
        );
        assert_eq!(
            watch.observe(std::time::Duration::from_secs(2), false),
            TrayRegistrationState::Pending
        );
        assert_eq!(
            watch.observe(std::time::Duration::from_secs(3), true),
            TrayRegistrationState::Ready
        );
    }

    #[test]
    fn 托盘注册一直无法确认到期失败() {
        let timeout = std::time::Duration::from_secs(5);
        let mut watch = TrayRegistrationWatch::new(timeout);
        assert_eq!(
            watch.observe(timeout - std::time::Duration::from_millis(1), false),
            TrayRegistrationState::Pending
        );
        assert_eq!(watch.observe(timeout, false), TrayRegistrationState::Failed);
    }

    #[test]
    fn 托盘注册失败后不再变就绪() {
        let timeout = std::time::Duration::from_secs(5);
        let mut watch = TrayRegistrationWatch::new(timeout);
        assert_eq!(watch.observe(timeout, false), TrayRegistrationState::Failed);
        assert_eq!(
            watch.observe(timeout + std::time::Duration::from_secs(1), true),
            TrayRegistrationState::Failed
        );
    }

    #[test]
    fn debug_dir_拼在应用目录下() {
        #[cfg(windows)]
        let base = Path::new(r"D:\Data\Local");
        #[cfg(not(windows))]
        let base = Path::new("/home/example/.local/share");
        let path = debug_dir(base);

        assert_eq!(path.strip_prefix(base), Ok(Path::new("AdaptiveWM/debug")));
        #[cfg(windows)]
        assert_eq!(path, Path::new(r"D:\Data\Local\AdaptiveWM\debug"));
    }
}

/// 可见边框补偿的纯几何。
pub mod frame_geometry;

/// 事务式撤销历史。
pub mod undo_history;

/// 双次独立手调形成弱偏好的纯判断。
pub mod manual_preference;

/// 热键纯逻辑：解析、规范化、冲突检测与批量重绑计划。
pub mod hotkey;

/// M2 临时组选择轮次的纯逻辑。
pub mod selection;

/// 窗口写入纯决策：状态表、回读判定与重试上限。
pub mod window_write;

/// 开机自启纯逻辑：命令行构造/解析、路径比对与结构化状态判定。
pub mod autostart;

/// 提权窗口检测纯逻辑：完整性级别与 UIPI 拦截判定。
pub mod elevation;

pub mod dpi;
/// 托盘呈现与退出收敛纯逻辑：菜单显隐、暂停态呈现与防重入退出码锁定。
pub mod tray;

/// 新窗口自动适配纯策略：手动几何记忆、两阶段门禁与结构化跳过结论。
pub mod auto_fit_policy;

/// 缓存几何的显示器/DPI/工作区纯换算：拔屏与混合缩放写前复核（#168）。
pub mod monitor_geometry;

/// M4a 已选窗口的一次性排布纯逻辑（#291）。
pub mod layout;
