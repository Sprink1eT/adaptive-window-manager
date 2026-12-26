//! 同步运行时门面：独立消息线程 + `SetWinEventHook` 只读监听（#167）。
//!
//! 生命周期不变量：钩子在本线程安装、种子基线在本线程先行登记、核心状态
//! 只在本线程访问；`shutdown()` 幂等，`Drop` 兜底清理——全部监听注销、
//! 消息窗销毁、窗口类注销、线程 `join`，取消后零残留。
//!
//! `SetWinEventHook`/`UnhookWinEvent` 的正式绑定受 `Win32_UI_Accessibility`
//! feature 门控，本任务经主管确认不改 `Cargo.toml`，照
//! `hotkey/native.rs` 本地声明先例仅以 `link(name = "user32")` 声明这两个
//! API（64 位 ABI：指针宽参数与 `extern "system"` 回调签名逐项核对过）。
use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};
use std::sync::{atomic::AtomicBool, Arc};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use wm_core::auto_fit_policy::WaitInteractionState;

use super::worker::run_worker;
use super::{ObservationConfig, ObservationEvent, ObservedWindow, PendingFitWriteMark};

/// 观察事件接收方（在运行时消息线程被调用）：必须快速返回、不得阻塞泵消息，
/// 更不得在回调内同步调用本运行时的命令方法（会与消息线程自锁）。
pub trait ObservationSink: Send + Sync {
    fn on_observation(&self, event: &ObservationEvent);

    /// 同一次分发可附带一个待核来源的样本。普通接收方保持原行为。
    fn on_manual_sample(&self, event: &ObservationEvent, _sample: super::PendingManualSample) {
        self.on_observation(event);
    }
}

/// 运行时通道/启动失败：线程退出、钩子或窗口创建失败、唤醒失败、回复不匹配。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObservationRuntimeError {
    ChannelClosed,
    StartFailed(u32),
    PostFailed(u32),
    Protocol,
}

impl std::fmt::Display for ObservationRuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ChannelClosed => write!(f, "窗口观察线程已退出"),
            Self::StartFailed(code) => write!(f, "窗口观察监听启动失败: {code}"),
            Self::PostFailed(code) => write!(f, "唤醒窗口观察线程失败: {code}"),
            Self::Protocol => write!(f, "窗口观察运行时回复不匹配"),
        }
    }
}

impl std::error::Error for ObservationRuntimeError {}

/// 命令唤醒消息（`WM_APP` 起为应用私有；本运行时用独立消息窗 +1 号）。
pub(super) const WM_APP_COMMAND: u32 = WM_APP + 1;

/// 同步命令：在 worker 线程串行执行核心操作并经附带通道回送结果。
pub(super) enum Command {
    StartPreferences {
        window: ObservedWindow,
        tolerance: wm_core::manual_preference::PreferenceTolerance,
        reply: Sender<CommandReply>,
    },
    MarkIfIdle {
        window: ObservedWindow,
        cancelled: Arc<AtomicBool>,
        reply: Sender<CommandReply>,
    },
    MarkProgrammatic {
        window: ObservedWindow,
        reply: Sender<CommandReply>,
    },
    Instance {
        identity: crate::window_snapshot::WindowIdentity,
        reply: Sender<CommandReply>,
    },
    MarkByIdentity {
        identity: crate::window_snapshot::WindowIdentity,
        reply: Sender<CommandReply>,
    },
    WaitInteraction {
        window: ObservedWindow,
        reply: Sender<CommandReply>,
    },
    Shutdown {
        reply: Sender<CommandReply>,
    },
}

pub(super) enum CommandReply {
    Preferences(Option<super::ManualPreferenceSession>),
    Marked(bool),
    Instance(Option<ObservedWindow>),
    WaitInteraction(WaitInteractionState),
    Shutdown,
}

/// 同步门面：构造即启线程装钩子并等种子基线登记完，失败不留半截线程。
pub struct WindowObservationRuntime {
    commands: Sender<Command>,
    hwnd: usize,
    thread: Option<JoinHandle<()>>,
}

impl WindowObservationRuntime {
    /// 启消息线程并等其装好钩子、完成种子基线；`config.watched_process_id`
    /// 直接作钩子 `idProcess`（非 0 时操作系统层屏蔽其他进程窗口事件）。
    /// 调用方须先按既有规则在入口确保 PMv2，否则快照全数失败关闭（只跳过、不误报）。
    pub fn new(
        config: ObservationConfig,
        sink: Arc<dyn ObservationSink>,
    ) -> Result<Self, ObservationRuntimeError> {
        let (commands, receiver) = channel();
        let (ready_tx, ready_rx) = channel();
        let thread = thread::spawn(move || run_worker(receiver, config, sink, ready_tx));
        match ready_rx.recv() {
            Ok(Ok(hwnd)) => Ok(Self {
                commands,
                hwnd,
                thread: Some(thread),
            }),
            Ok(Err(code)) => {
                let _ = thread.join();
                Err(ObservationRuntimeError::StartFailed(code))
            }
            Err(_) => {
                let _ = thread.join();
                Err(ObservationRuntimeError::ChannelClosed)
            }
        }
    }

    /// 线程已完成收尾（`shutdown` 调用后恒为真；构造成功时为假）。
    pub fn is_shutdown(&self) -> bool {
        self.thread.is_none()
    }

    fn wake(&self) -> Result<(), ObservationRuntimeError> {
        let hwnd = HWND(self.hwnd as *mut c_void);
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            PostMessageW(hwnd, WM_APP_COMMAND, WPARAM(0), LPARAM(0))
        };
        result.map_err(|_| ObservationRuntimeError::PostFailed(unsafe { GetLastError() }.0))
    }

    fn call(
        &self,
        build: impl FnOnce(Sender<CommandReply>) -> Command,
    ) -> Result<CommandReply, ObservationRuntimeError> {
        let (reply_tx, reply_rx) = channel();
        self.commands
            .send(build(reply_tx))
            .map_err(|_| ObservationRuntimeError::ChannelClosed)?;
        self.wake()?;
        reply_rx
            .recv()
            .map_err(|_| ObservationRuntimeError::ChannelClosed)
    }

    /// 在已有观察线程显式选择一个实例。替换、退役、关闭或放下句柄后不再保留历史。
    pub fn start_preferences(
        &self,
        window: ObservedWindow,
        tolerance: wm_core::manual_preference::PreferenceTolerance,
    ) -> Result<Option<super::ManualPreferenceSession>, ObservationRuntimeError> {
        match self.call(|reply| Command::StartPreferences {
            window,
            tolerance,
            reply,
        })? {
            CommandReply::Preferences(session) => Ok(session),
            _ => Err(ObservationRuntimeError::Protocol),
        }
    }

    /// 登记一次本进程程序性写入的保护窗（须在真正 `SetWindowPos` 前调用）。
    pub fn mark_programmatic_write(
        &self,
        window: &ObservedWindow,
    ) -> Result<bool, ObservationRuntimeError> {
        let window = *window;
        match self.call(move |reply| Command::MarkProgrammatic { window, reply })? {
            CommandReply::Marked(marked) => Ok(marked),
            _ => Err(ObservationRuntimeError::Protocol),
        }
    }

    /// 仅自动适配用。复核与标记在观察线程的同一个命令内完成，撤销仍走身份标记。
    pub fn mark_if_idle(
        &self,
        window: &ObservedWindow,
    ) -> Result<Option<PendingFitWriteMark>, ObservationRuntimeError> {
        let window = *window;
        // 应答失败或命令迟到时，先失效再离开；延迟处理的标记也不会生效。
        let (pending, cancelled) = PendingFitWriteMark::new();
        match self.call(move |reply| Command::MarkIfIdle {
            window,
            cancelled,
            reply,
        })? {
            CommandReply::Marked(marked) => Ok(marked.then_some(pending)),
            _ => Err(ObservationRuntimeError::Protocol),
        }
    }

    /// 用户主动调整已有窗口时，沿用基线登记的代次。绝不为查不到的窗口补登记。
    pub fn tracked_instance(
        &self,
        identity: crate::window_snapshot::WindowIdentity,
    ) -> Result<Option<ObservedWindow>, ObservationRuntimeError> {
        match self.call(move |reply| Command::Instance { identity, reply })? {
            CommandReply::Instance(window) => Ok(window),
            _ => Err(ObservationRuntimeError::Protocol),
        }
    }

    /// 按已核实身份登记自写保护（撤销路径不持有观察序列号时用，#168 返修）。
    pub fn mark_programmatic_by_identity(
        &self,
        identity: &crate::window_snapshot::WindowIdentity,
    ) -> Result<bool, ObservationRuntimeError> {
        let identity = *identity;
        match self.call(move |reply| Command::MarkByIdentity { identity, reply })? {
            CommandReply::Marked(marked) => Ok(marked),
            _ => Err(ObservationRuntimeError::Protocol),
        }
    }

    /// 查等待适配期间是否发生过交互（只回枚举结论，不含任何输入内容）。
    pub fn wait_interaction_state(
        &self,
        window: &ObservedWindow,
    ) -> Result<WaitInteractionState, ObservationRuntimeError> {
        let window = *window;
        match self.call(move |reply| Command::WaitInteraction { window, reply })? {
            CommandReply::WaitInteraction(state) => Ok(state),
            _ => Err(ObservationRuntimeError::Protocol),
        }
    }

    /// 注销全部监听并退出消息线程（本线程毁窗、注销类、join）；重复调用为空操作。
    pub fn shutdown(&mut self) -> Result<(), ObservationRuntimeError> {
        if self.thread.is_none() {
            return Ok(());
        }
        let result = self.call(|reply| Command::Shutdown { reply });
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        match result {
            Ok(CommandReply::Shutdown) => Ok(()),
            Ok(_) => Err(ObservationRuntimeError::Protocol),
            Err(error) => Err(error),
        }
    }
}

impl Drop for WindowObservationRuntime {
    /// 未显式 shutdown 直接析构也必须零残留（尽力而为，错误无处回报）。
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
