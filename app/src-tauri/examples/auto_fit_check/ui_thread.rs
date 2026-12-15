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
        reply: Sender<(bool, usize)>,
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

    fn wake(&self) -> Result<(), ()> {
        if super::ui_native::post_wake(self.msg_hwnd) {
            Ok(())
        } else {
            Err(())
        }
    }

    fn call<T>(&self, build: impl FnOnce(Sender<T>) -> Cmd) -> Result<T, ()> {
        let (tx, rx) = channel::<T>();
        self.cmds.send(build(tx)).map_err(|_| ())?;
        self.wake()?;
        rx.recv().map_err(|_| ())
    }

    pub(super) fn create(&self, req: CreateReq) -> Result<Wnd, String> {
        let raw = self
            .call(|reply| Cmd::Create { req, reply })
            .map_err(|()| "ui_thread_call_failed".to_owned())??;
        Ok(Wnd(raw as *mut c_void))
    }

    pub(super) fn destroy(&self, hwnd: Wnd) -> Result<(), ()> {
        self.call(|reply| Cmd::Destroy {
            hwnd: hwnd.0 as usize,
            reply,
        })
        .map(|_| ())
    }

    pub(super) fn edges(&self, hwnd: Wnd) -> Result<(i32, i32, i32, i32), ()> {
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

    /// 置前台并聚焦（须在建窗同线程调用才准确），返回（系统是否接受, 焦点窗口）。
    pub(super) fn activate(&self, hwnd: Wnd) -> (bool, Wnd) {
        match self.call(|reply| Cmd::Activate {
            hwnd: hwnd.0 as usize,
            reply,
        }) {
            Ok((ok, focus_raw)) => (ok, Wnd(focus_raw as *mut c_void)),
            Err(()) => (false, Wnd(std::ptr::null_mut())),
        }
    }

    pub(super) fn focus(&self) -> Wnd {
        match self.call(|reply| Cmd::Focus { reply }) {
            Ok(raw) => Wnd(raw as *mut c_void),
            Err(()) => Wnd(std::ptr::null_mut()),
        }
    }

    pub(super) fn foreground(&self) -> Wnd {
        match self.call(|reply| Cmd::Foreground { reply }) {
            Ok(raw) => Wnd(raw as *mut c_void),
            Err(()) => Wnd(std::ptr::null_mut()),
        }
    }

    fn shutdown(&self) {
        let _ = self.call(|reply| Cmd::Shutdown { reply });
        let mut slot = self.join.lock().expect("UI 线程句柄锁中毒");
        if let Some(join) = slot.take() {
            let _ = join.join();
        }
    }
}
