//! 自建靶窗 UI 消息泵线程（#168 真机死锁修复）：所有靶窗的创建/销毁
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
use super::hosted_gate::OwnedTarget;
use super::ui_native::contrast::{DeferredClass, Receipt};
use wm_win::window_snapshot::WindowIdentity;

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

/// 建窗请求（文本在此短暂存在，建窗后即丢弃）。
/// `prompt_class` 为真时使用本线程已注册的自定义提示窗类（忽略 `class`），
/// 否则普通建窗使用请求中的系统类名；观察对照另使用 Case 注册的类。
pub(super) struct CreateReq {
    pub(super) prompt_class: bool,
    pub(super) class: String,
    pub(super) text: String,
    pub(super) style: u32,
    pub(super) ex_style: u32,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
}

/// 命中自检范围：可拖动窗须全边命中，可点击窗只核标题栏与客户区。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HitTestMode {
    Draggable,
    Clickable,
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
    HitTest {
        hwnd: usize,
        mode: HitTestMode,
        reply: Sender<Result<String, String>>,
    },
    Show {
        hwnd: usize,
    },
    Focus {
        reply: Sender<usize>,
    },
    FocusHostedControl {
        hwnd: usize,
        reply: Sender<bool>,
    },
    ShowHosted {
        hwnd: usize,
        stamp: usize,
        reply: Sender<bool>,
    },
    CreateContrast {
        req: CreateReq,
        generation: usize,
        reply: Sender<Result<usize, &'static str>>,
    },
    BindContrast {
        hwnd: usize,
        generation: usize,
        identity: WindowIdentity,
        reply: Sender<Option<OwnedTarget>>,
    },
    ShowContrast {
        hwnd: usize,
        generation: usize,
        reply: Sender<bool>,
    },
    CloseContrast {
        hwnd: usize,
        generation: usize,
        owned: Option<OwnedTarget>,
        reply: Sender<Result<Receipt, &'static str>>,
    },
    DestroyHosted {
        hwnd: usize,
        stamp: usize,
        reply: Sender<bool>,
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

/// 拉起一个独立 UI 线程实例（#168 L2 焦点人工验收专用）：不进全局槽，
/// 随对照窗销毁时由调用方同步 `shutdown`，与全局线程队列互不共享。
pub(super) fn new_independent_ui_thread() -> Result<Arc<TargetUiThread>, String> {
    TargetUiThread::new().map(Arc::new)
}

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
pub(super) fn shutdown_target_ui_thread() -> bool {
    let thread = {
        let mut slot = UI_THREAD.lock().expect("UI 线程槽锁中毒");
        slot.take()
    };
    let Some(thread) = thread else { return true };
    if thread.shutdown() {
        return true;
    }
    // Ctx 的析构仍可进行本进程内的清退重试。
    if thread.join.lock().is_ok_and(|join| join.is_some()) {
        let mut slot = UI_THREAD.lock().expect("UI 线程槽锁中毒");
        if slot.is_none() {
            *slot = Some(thread);
        }
    }
    false
}

type WorkerExit = (bool, Option<DeferredClass>);

/// 靶窗 UI 线程门面：同步命令 + `WM_APP` 唤醒。
pub(super) struct TargetUiThread {
    cmds: Sender<Cmd>,
    msg_hwnd: usize,
    join: Mutex<Option<JoinHandle<WorkerExit>>>,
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

    /// 同步只读命中自检（建窗同线程执行）；通道失败与核验失败分开返回。
    pub(super) fn hit_test(
        &self,
        hwnd: Wnd,
        mode: HitTestMode,
    ) -> Result<Result<String, String>, UiCallError> {
        self.call(|reply| Cmd::HitTest {
            hwnd: hwnd.0 as usize,
            mode,
            reply,
        })
    }

    pub(super) fn show(&self, hwnd: Wnd) {
        let _ = self.cmds.send(Cmd::Show {
            hwnd: hwnd.0 as usize,
        });
        let _ = self.wake();
    }

    /// 只读回读当前键盘焦点窗（建窗同线程口径）；通道故障经 `UiCallError` 明示，
    /// 绝不主动抢焦点（焦点只能由用户真实点击改变）。
    pub(super) fn focus(&self) -> Result<Wnd, UiCallError> {
        self.call(|reply| Cmd::Focus { reply })
            .map(|raw| Wnd(raw as *mut c_void))
    }

    pub(super) fn show_hosted(&self, hwnd: Wnd, stamp: usize) -> Result<bool, UiCallError> {
        self.call(|reply| Cmd::ShowHosted {
            hwnd: hwnd.0 as usize,
            stamp,
            reply,
        })
    }

    pub(super) fn create_contrast(
        &self,
        req: CreateReq,
        generation: usize,
    ) -> Result<Wnd, &'static str> {
        self.call(|reply| Cmd::CreateContrast {
            req,
            generation,
            reply,
        })
        .map_err(|e| e.code())?
        .map(|raw| Wnd(raw as *mut c_void))
    }

    pub(super) fn bind_contrast(
        &self,
        hwnd: Wnd,
        generation: usize,
        identity: WindowIdentity,
    ) -> Option<OwnedTarget> {
        self.call(|reply| Cmd::BindContrast {
            hwnd: hwnd.0 as usize,
            generation,
            identity,
            reply,
        })
        .ok()
        .flatten()
    }

    pub(super) fn show_contrast(&self, hwnd: Wnd, generation: usize) -> bool {
        self.call(|reply| Cmd::ShowContrast {
            hwnd: hwnd.0 as usize,
            generation,
            reply,
        })
        .unwrap_or(false)
    }

    pub(super) fn close_contrast(
        &self,
        hwnd: Wnd,
        generation: usize,
        owned: Option<OwnedTarget>,
    ) -> Result<Receipt, &'static str> {
        self.call(|reply| Cmd::CloseContrast {
            hwnd: hwnd.0 as usize,
            generation,
            owned,
            reply,
        })
        .map_err(|e| e.code())?
    }

    pub(super) fn destroy_hosted(&self, hwnd: Wnd, stamp: usize) -> Result<bool, UiCallError> {
        self.call(|reply| Cmd::DestroyHosted {
            hwnd: hwnd.0 as usize,
            stamp,
            reply,
        })
    }

    pub(super) fn focus_hosted_control(&self, hwnd: Wnd) -> Result<bool, UiCallError> {
        self.call(|reply| Cmd::FocusHostedControl {
            hwnd: hwnd.0 as usize,
            reply,
        })
    }

    pub(super) fn foreground(&self) -> Result<Wnd, UiCallError> {
        self.call(|reply| Cmd::Foreground { reply })
            .map(|raw| Wnd(raw as *mut c_void))
    }

    /// 同步关闭本实例（独立线程随对照窗销毁调用；全局槽关闭复用同一路径）。
    pub(super) fn shutdown(&self) -> bool {
        let mut slot = self.join.lock().expect("UI 线程句柄锁中毒");
        let Some(join) = slot.as_ref() else {
            return true;
        };
        // 唤醒失败时，消息泵可能仍在等待。保留句柄给上层清退，拒绝报成功。
        if self.call(|reply| Cmd::Shutdown { reply }).is_err() && !join.is_finished() {
            return false;
        }
        let Some(Ok((clean, deferred))) = slot.take().map(JoinHandle::join) else {
            return false;
        };
        let retired = deferred.is_none_or(DeferredClass::unregister);
        clean && retired
    }
}
