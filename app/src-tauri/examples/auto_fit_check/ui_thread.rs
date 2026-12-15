//! 自建靶窗 UI 消息泵线程（#168 真机死锁修复）：所有靶窗的创建/销毁/激活
//! 均在本线程执行并真实泵消息，避免主线程阻塞收通道时 `SetWindowPos`
//! 向建窗线程同步派发 `WM_WINDOWPOSCHANGING` 互相死锁。
//!
//! 本包未直接依赖 `windows` crate，故照既有本地声明先例以
//! `#[link(name = "user32")]` 声明所需 API；绝不注入任何合成输入。
#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use super::ffi::Wnd;

/// UI 通道调用失败类别（脱敏码供焦点诊断区分通道故障与系统拒绝）。
/// 变体名与通道阶段一一对应，`Failed` 后缀是刻意保留的对照语义。
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UiCallError {
    SendFailed,
    WakeFailed,
    RecvFailed,
}

impl UiCallError {
    /// 脱敏稳定码（只进示例诊断输出，绝不带自由文本）。
    pub(super) fn code(&self) -> &'static str {
        match self {
            Self::SendFailed => "ui_channel_send_failed",
            Self::WakeFailed => "ui_channel_wake_failed",
            Self::RecvFailed => "ui_channel_recv_failed",
        }
    }
}

/// 置前台与聚焦的结构化结果（Win32 返回值与末次错误原样回传，不臆断原因）。
#[derive(Clone, Copy, Debug)]
pub(super) struct ActivateOutcome {
    pub(super) set_foreground_ok: bool,
    pub(super) set_foreground_last_error: u32,
    pub(super) set_focus_ok: bool,
    pub(super) set_focus_last_error: u32,
    pub(super) focus_returned_raw: usize,
}

/// 建窗请求（文本在此短暂存在，建窗后即丢弃）。
pub(super) struct CreateReq {
    pub(super) class: String,
    pub(super) text: String,
    pub(super) style: u32,
    pub(super) ex_style: u32,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
}

pub(super) enum Cmd {
    Create {
        req: CreateReq,
        reply: Sender<Result<usize, String>>,
    },
    Destroy {
        hwnd: usize,
        reply: Sender<bool>,
    },
    Edges {
        hwnd: usize,
        reply: Sender<(i32, i32, i32, i32)>,
    },
    Show {
        hwnd: usize,
    },
    Activate {
        hwnd: usize,
        reply: Sender<ActivateOutcome>,
    },
    Focus {
        reply: Sender<usize>,
    },
    Foreground {
        reply: Sender<usize>,
    },
    Shutdown {
        reply: Sender<()>,
    },
}

/// 单例 UI 线程槽（进程内唯一；shutdown 后下次使用重新拉起）。
static UI_THREAD: Mutex<Option<Arc<TargetUiThread>>> = Mutex::new(None);

/// 取（或拉起）全局靶窗 UI 线程。
pub(super) fn ui_thread() -> Arc<TargetUiThread> {
    let mut slot = UI_THREAD.lock().expect("UI 线程槽锁中毒");
    if let Some(thread) = slot.as_ref() {
        return thread.clone();
    }
    let thread = Arc::new(TargetUiThread::new().expect("靶窗 UI 线程应启动"));
    *slot = Some(thread.clone());
    thread
}

/// 关闭全局 UI 线程：先销毁其残留窗口，再退出消息循环并 join（幂等）。
pub(super) fn shutdown_target_ui_thread() {
    let thread = {
        let mut slot = UI_THREAD.lock().expect("UI 线程槽锁中毒");
        slot.take()
    };
    if let Some(thread) = thread {
        thread.shutdown();
    }
}

/// 靶窗 UI 线程门面：同步命令 + `WM_APP` 唤醒。
pub(super) struct TargetUiThread {
    cmds: Sender<Cmd>,
    msg_hwnd: usize,
    join: Mutex<Option<JoinHandle<()>>>,
}

pub(super) const WM_APP_CMD: u32 = 0x8001;

impl TargetUiThread {
    fn new() -> Result<Self, String> {
        let (cmds, rx) = channel::<Cmd>();
        let (ready_tx, ready_rx) = channel::<Result<usize, String>>();
        let join = std::thread::spawn(move || super::ui_native::run_worker(rx, ready_tx));
        let msg_hwnd = ready_rx
            .recv()
            .map_err(|_| "ui_thread_start_channel".to_owned())??;
        Ok(Self {
            cmds,
            msg_hwnd,
            join: Mutex::new(Some(join)),
        })
    }

    fn wake(&self) -> Result<(), UiCallError> {
        if super::ui_native::post_wake(self.msg_hwnd) {
            Ok(())
        } else {
            Err(UiCallError::WakeFailed)
        }
    }

    fn call<T>(&self, build: impl FnOnce(Sender<T>) -> Cmd) -> Result<T, UiCallError> {
        let (tx, rx) = channel::<T>();
        self.cmds
            .send(build(tx))
            .map_err(|_| UiCallError::SendFailed)?;
        self.wake()?;
        rx.recv().map_err(|_| UiCallError::RecvFailed)
    }

    pub(super) fn create(&self, req: CreateReq) -> Result<Wnd, String> {
        let raw = self
            .call(|reply| Cmd::Create { req, reply })
            .map_err(|e| e.code().to_owned())??;
        Ok(Wnd(raw as *mut c_void))
    }

    pub(super) fn destroy(&self, hwnd: Wnd) -> Result<(), UiCallError> {
        self.call(|reply| Cmd::Destroy {
            hwnd: hwnd.0 as usize,
            reply,
        })
        .map(|_| ())
    }

    pub(super) fn edges(&self, hwnd: Wnd) -> Result<(i32, i32, i32, i32), UiCallError> {
        self.call(|reply| Cmd::Edges {
            hwnd: hwnd.0 as usize,
            reply,
        })
    }

    pub(super) fn show(&self, hwnd: Wnd) {
        let _ = self.cmds.send(Cmd::Show {
            hwnd: hwnd.0 as usize,
        });
        let _ = self.wake();
    }

    /// 置前台并聚焦（须在建窗同线程调用才准确），通道故障经 `UiCallError` 明示。
    pub(super) fn activate(&self, hwnd: Wnd) -> Result<ActivateOutcome, UiCallError> {
        self.call(|reply| Cmd::Activate {
            hwnd: hwnd.0 as usize,
            reply,
        })
    }

    pub(super) fn focus(&self) -> Result<Wnd, UiCallError> {
        self.call(|reply| Cmd::Focus { reply })
            .map(|raw| Wnd(raw as *mut c_void))
    }

    pub(super) fn foreground(&self) -> Result<Wnd, UiCallError> {
        self.call(|reply| Cmd::Foreground { reply })
            .map(|raw| Wnd(raw as *mut c_void))
    }

    fn shutdown(&self) {
        let _ = self.call(|reply| Cmd::Shutdown { reply });
        let mut slot = self.join.lock().expect("UI 线程句柄锁中毒");
        if let Some(join) = slot.take() {
            let _ = join.join();
        }
    }
}
