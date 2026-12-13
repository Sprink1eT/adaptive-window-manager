//! 同步运行时门面：命令队列 + `PostMessageW` 驱动消息线程（任务 83a）。
//!
//! 所有引擎操作都在 worker 线程串行执行，调用方只发命令、等回复；
//! `WM_HOTKEY` 未暂停时经构造时注入的回调通知调用方（回调须快速返回）。

use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use wm_core::hotkey::{BindingTable, HotkeyCombo};

use super::native::run_worker;
use super::{HotkeyLogger, RebindOutcome, RebindValidationError, StartupHotkeyReport};

/// 热键到达时的回调（在运行时消息线程执行，须快速返回、不得阻塞泵消息，
/// 更不得在回调内同步调用本运行时的方法，否则会与消息线程自锁）。
pub type HotkeyEventCallback = std::sync::Arc<dyn Fn(String, HotkeyCombo) + Send + Sync>;

/// 运行时通道/启动失败：线程已退出，或窗口创建阶段带错误码失败。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyRuntimeError {
    ChannelClosed,
    StartFailed(u32),
    PostFailed(u32),
    Protocol,
    Validation(RebindValidationError),
}

impl std::fmt::Display for HotkeyRuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ChannelClosed => write!(f, "热键运行时线程已退出"),
            Self::StartFailed(code) => write!(f, "热键消息窗口创建失败: {code}"),
            Self::PostFailed(code) => write!(f, "唤醒热键消息线程失败: {code}"),
            Self::Protocol => write!(f, "热键运行时回复不匹配"),
            Self::Validation(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for HotkeyRuntimeError {}

/// 命令唤醒消息（`WM_APP` 起为应用私有，避开系统预留区）。
pub(super) const WM_APP_COMMAND: u32 = WM_APP + 1;

/// 同步命令：消息线程逐条执行并经附带通道回送结果。
pub(super) enum Command {
    RegisterStartup {
        entries: BindingTable,
        reply: Sender<CommandReply>,
    },
    Rebind {
        target: BindingTable,
        reply: Sender<CommandReply>,
    },
    RestoreSnapshot {
        snapshot: BindingTable,
        reply: Sender<CommandReply>,
    },
    SetPaused {
        paused: bool,
        reply: Sender<CommandReply>,
    },
    IsPaused {
        reply: Sender<CommandReply>,
    },
    ActiveRegistered {
        reply: Sender<CommandReply>,
    },
    Shutdown {
        reply: Sender<CommandReply>,
    },
}

pub(super) enum CommandReply {
    Startup(StartupHotkeyReport),
    Rebind(Result<RebindOutcome, RebindValidationError>),
    Paused(bool),
    Active(BindingTable),
    Shutdown,
}

/// 同步门面：所有引擎操作经命令队列在消息线程执行，调用方线程只等回复。
pub struct Win32HotkeyRuntime {
    commands: Sender<Command>,
    hwnd: usize,
    thread: Option<JoinHandle<()>>,
}

impl Win32HotkeyRuntime {
    /// 启消息线程并等其建好消息窗口；失败带 Win32 错误码返回，不留半截线程。
    pub fn new(
        logger: std::sync::Arc<dyn HotkeyLogger>,
        on_hotkey: HotkeyEventCallback,
    ) -> Result<Self, HotkeyRuntimeError> {
        let (commands, receiver) = channel();
        let (ready_tx, ready_rx) = channel();
        let thread = thread::spawn(move || run_worker(receiver, logger, on_hotkey, ready_tx));
        match ready_rx.recv() {
            Ok(Ok(hwnd)) => Ok(Self {
                commands,
                hwnd,
                thread: Some(thread),
            }),
            Ok(Err(code)) => {
                let _ = thread.join();
                Err(HotkeyRuntimeError::StartFailed(code))
            }
            Err(_) => {
                let _ = thread.join();
                Err(HotkeyRuntimeError::ChannelClosed)
            }
        }
    }

    fn wake(&self) -> Result<(), HotkeyRuntimeError> {
        let hwnd = HWND(self.hwnd as *mut c_void);
        // 与后端注册一致：调用前清零、失败紧读原始码，避免残留码误报。
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            PostMessageW(hwnd, WM_APP_COMMAND, WPARAM(0), LPARAM(0))
        };
        result.map_err(|_| HotkeyRuntimeError::PostFailed(unsafe { GetLastError() }.0))
    }

    fn call(
        &self,
        build: impl FnOnce(Sender<CommandReply>) -> Command,
    ) -> Result<CommandReply, HotkeyRuntimeError> {
        let (reply_tx, reply_rx) = channel();
        self.commands
            .send(build(reply_tx))
            .map_err(|_| HotkeyRuntimeError::ChannelClosed)?;
        self.wake()?;
        reply_rx
            .recv()
            .map_err(|_| HotkeyRuntimeError::ChannelClosed)
    }

    pub fn register_startup(
        &self,
        entries: &BindingTable,
    ) -> Result<StartupHotkeyReport, HotkeyRuntimeError> {
        let entries = entries.clone();
        match self.call(move |reply| Command::RegisterStartup { entries, reply })? {
            CommandReply::Startup(report) => Ok(report),
            _ => Err(HotkeyRuntimeError::Protocol),
        }
    }

    pub fn rebind_atomic(
        &self,
        target: &BindingTable,
    ) -> Result<RebindOutcome, HotkeyRuntimeError> {
        let target = target.clone();
        match self.call(move |reply| Command::Rebind { target, reply })? {
            CommandReply::Rebind(outcome) => outcome.map_err(HotkeyRuntimeError::Validation),
            _ => Err(HotkeyRuntimeError::Protocol),
        }
    }

    pub fn restore_snapshot(
        &self,
        snapshot: &BindingTable,
    ) -> Result<RebindOutcome, HotkeyRuntimeError> {
        let snapshot = snapshot.clone();
        match self.call(move |reply| Command::RestoreSnapshot { snapshot, reply })? {
            CommandReply::Rebind(outcome) => outcome.map_err(HotkeyRuntimeError::Validation),
            _ => Err(HotkeyRuntimeError::Protocol),
        }
    }

    pub fn set_paused(&self, paused: bool) -> Result<(), HotkeyRuntimeError> {
        match self.call(move |reply| Command::SetPaused { paused, reply })? {
            CommandReply::Paused(_) => Ok(()),
            _ => Err(HotkeyRuntimeError::Protocol),
        }
    }

    pub fn is_paused(&self) -> Result<bool, HotkeyRuntimeError> {
        match self.call(|reply| Command::IsPaused { reply })? {
            CommandReply::Paused(paused) => Ok(paused),
            _ => Err(HotkeyRuntimeError::Protocol),
        }
    }

    pub fn active_registered(&self) -> Result<BindingTable, HotkeyRuntimeError> {
        match self.call(|reply| Command::ActiveRegistered { reply })? {
            CommandReply::Active(active) => Ok(active),
            _ => Err(HotkeyRuntimeError::Protocol),
        }
    }

    /// 注销全部热键并退出消息线程（本线程毁窗、注销类、join）；重复调用为空操作。
    pub fn shutdown(&mut self) -> Result<(), HotkeyRuntimeError> {
        if self.thread.is_none() {
            return Ok(());
        }
        let result = self.call(|reply| Command::Shutdown { reply });
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        match result {
            Ok(CommandReply::Shutdown) => Ok(()),
            Ok(_) => Err(HotkeyRuntimeError::Protocol),
            Err(error) => Err(error),
        }
    }
}

impl Drop for Win32HotkeyRuntime {
    /// 未显式 shutdown 直接析构也必须零残留（尽力而为，错误无处回报）。
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
