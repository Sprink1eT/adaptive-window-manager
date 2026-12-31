//! Win32 热键后端与消息线程 worker（任务 83a）：复用 `win32_common` 的消息窗与消息泵。

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender};

use windows::Win32::Foundation::{SetLastError, ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, PostQuitMessage, WM_HOTKEY};

use super::runtime::{Command, CommandReply, HotkeyEventCallback, WM_APP_COMMAND};
use super::{HotkeyBackend, HotkeyEngine, HotkeyLogger};
use crate::win32_common::{create_message_window, destroy_message_window, message_loop};

/// 真实后端：组合与 ID 绑到运行时消息窗口句柄上。
struct Win32HotkeyBackend {
    hwnd: HWND,
}

impl HotkeyBackend for Win32HotkeyBackend {
    fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
        // 从绑定捕获的错误中还原 1409，区分热键占用与其他注册失败。
        unsafe {
            SetLastError(ERROR_SUCCESS);
            RegisterHotKey(self.hwnd, id, HOT_KEY_MODIFIERS(modifiers), vk)
        }
        .map_err(crate::win32_error_code)
    }

    fn unregister(&mut self, id: i32) -> Result<(), u32> {
        unsafe {
            SetLastError(ERROR_SUCCESS);
            UnregisterHotKey(self.hwnd, id)
        }
        .map_err(crate::win32_error_code)
    }
}

/// 消息线程内独占的状态；窗口过程经 thread-local 取用（同一线程串行访问）。
struct WorkerState {
    engine: HotkeyEngine<Win32HotkeyBackend>,
    commands: Receiver<Command>,
    logger: std::sync::Arc<dyn HotkeyLogger>,
    callback: HotkeyEventCallback,
}

thread_local! {
    static WORKER: RefCell<Option<WorkerState>> = const { RefCell::new(None) };
}

/// 排空命令队列并逐条执行；Shutdown 执行完请求退出消息循环。
fn drain_commands() {
    loop {
        let command = WORKER.with(|state| {
            state.try_borrow().ok().and_then(|s| {
                s.as_ref()
                    .and_then(|worker| worker.commands.try_recv().ok())
            })
        });
        let Some(command) = command else { break };
        if execute_command(command) {
            // 必须由本线程发 WM_QUIT 才算数；外面的清理随后在本线程进行。
            unsafe { PostQuitMessage(0) };
            break;
        }
    }
}

fn execute_command(command: Command) -> bool {
    WORKER.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return false;
        };
        let Some(worker) = state.as_mut() else {
            return false;
        };
        let logger = worker.logger.as_ref();
        match command {
            Command::RegisterStartup { entries, reply } => {
                let report = worker.engine.register_startup(&entries, logger);
                let _ = reply.send(CommandReply::Startup(report));
                false
            }
            Command::Rebind { target, reply } => {
                let outcome = worker.engine.rebind_atomic(&target, logger);
                let _ = reply.send(CommandReply::Rebind(outcome));
                false
            }
            Command::RestoreSnapshot { snapshot, reply } => {
                let outcome = worker.engine.restore_snapshot(&snapshot, logger);
                let _ = reply.send(CommandReply::Rebind(outcome));
                false
            }
            Command::SetPaused { paused, reply } => {
                worker.engine.set_paused(paused);
                let _ = reply.send(CommandReply::Paused(paused));
                false
            }
            Command::IsPaused { reply } => {
                let _ = reply.send(CommandReply::Paused(worker.engine.is_paused()));
                false
            }
            Command::ActiveRegistered { reply } => {
                let active = worker.engine.active_registered().clone();
                let _ = reply.send(CommandReply::Active(active));
                false
            }
            Command::Shutdown { reply } => {
                let _ = worker.engine.unregister_all(logger);
                let _ = reply.send(CommandReply::Shutdown);
                true
            }
        }
    })
}

/// 窗口过程：命令消息驱动队列，`WM_HOTKEY` 只判定分发、不在持借状态调回调。
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_APP_COMMAND {
        let _ = std::panic::catch_unwind(drain_commands);
        return LRESULT(0);
    }
    if msg == WM_HOTKEY {
        let hit = WORKER.with(|state| {
            let state = state.try_borrow().ok()?;
            let worker = state.as_ref()?;
            let found = worker
                .engine
                .handle_hotkey_id(wparam.0 as i32, worker.logger.as_ref());
            found.map(|hit| (hit, worker.callback.clone()))
        });
        if let Some(((action, combo), callback)) = hit {
            // 回调是外部代码：捕获其 panic，绝不让它穿透 FFI 边界。
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                callback(action, combo);
            }));
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 消息线程主体：建窗 -> 回报就绪 -> 泵消息 -> 注销热键、毁窗、注销类。
pub(super) fn run_worker(
    commands: Receiver<Command>,
    logger: std::sync::Arc<dyn HotkeyLogger>,
    callback: HotkeyEventCallback,
    ready: Sender<Result<usize, u32>>,
) {
    let (hwnd, class_name, instance) =
        match create_message_window("AdaptiveWM_HotkeyClass", Some(window_proc)) {
            Ok(created) => created,
            Err(code) => {
                let _ = ready.send(Err(code));
                return;
            }
        };
    WORKER.with(|state| {
        *state.borrow_mut() = Some(WorkerState {
            engine: HotkeyEngine::new(Win32HotkeyBackend { hwnd }),
            commands,
            logger: logger.clone(),
            callback,
        });
    });
    let _ = ready.send(Ok(hwnd.0 as usize));
    message_loop();
    // 循环只可能因 Shutdown 命令的 WM_QUIT 或取消息错误退出；两种都先全注销。
    WORKER.with(|state| {
        if let Some(mut worker) = state.borrow_mut().take() {
            let _ = worker.engine.unregister_all(worker.logger.as_ref());
        }
    });
    destroy_message_window(hwnd, &class_name, instance);
}
