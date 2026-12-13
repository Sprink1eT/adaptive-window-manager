//! Win32 热键后端与消息线程 worker（任务 83a）。
//!
//! 为什么手写 `RegisterClassW`/`GetModuleHandleW` 的 FFI 而非用 windows 绑定：
//! 这两个 API 的类型化绑定由 `Win32_Graphics_Gdi`/`Win32_System_LibraryLoader`
//! feature 门控，而本任务只允许增开 `KeyboardAndMouse`（IC-4，Gdi 归 83b），
//! 故类注册用与官方签名等价的本地声明，其余全部走 windows 绑定。

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, SetLastError, ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, PostQuitMessage,
    TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_HOTKEY, WNDPROC,
};

use super::runtime::{Command, CommandReply, HotkeyEventCallback, WM_APP_COMMAND};
use super::{HotkeyBackend, HotkeyEngine, HotkeyLogger};

/// 真实后端：组合与 ID 绑到运行时消息窗口句柄上。
struct Win32HotkeyBackend {
    hwnd: HWND,
}

impl HotkeyBackend for Win32HotkeyBackend {
    fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
        // 调用前清零线程错误，失败紧读原始码，才能可靠区分 1409（见旧版约定）。
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            RegisterHotKey(self.hwnd, id, HOT_KEY_MODIFIERS(modifiers), vk)
        };
        match result {
            Ok(()) => Ok(()),
            Err(_) => Err(unsafe { GetLastError() }.0),
        }
    }

    fn unregister(&mut self, id: i32) -> Result<(), u32> {
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            UnregisterHotKey(self.hwnd, id)
        };
        match result {
            Ok(()) => Ok(()),
            Err(_) => Err(unsafe { GetLastError() }.0),
        }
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
            state
                .borrow()
                .as_ref()
                .and_then(|worker| worker.commands.try_recv().ok())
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
        let mut state = state.borrow_mut();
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
        drain_commands();
        return LRESULT(0);
    }
    if msg == WM_HOTKEY {
        let hit = WORKER.with(|state| {
            let state = state.borrow();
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

/// 本地等价声明的 `WNDCLASSW`（字段顺序与官方一致，仅类注册所需）。
#[repr(C)]
struct NativeWndClassW {
    style: u32,
    wndproc: WNDPROC,
    class_extra: i32,
    window_extra: i32,
    instance: HINSTANCE,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const NativeWndClassW) -> u16;
    fn UnregisterClassW(class_name: *const u16, instance: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
}

fn module_instance() -> HINSTANCE {
    HINSTANCE(unsafe { GetModuleHandleW(std::ptr::null()) })
}

/// 每实例唯一类名：防止同进程多运行时互相顶掉窗口类。
fn unique_class_name() -> Vec<u16> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("AdaptiveWM_HotkeyClass_{}_{}", std::process::id(), serial);
    name.encode_utf16().chain(std::iter::once(0)).collect()
}

fn message_loop() {
    let mut message = MSG::default();
    loop {
        let fetched = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if fetched.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// 消息线程主体：建窗 -> 回报就绪 -> 泵消息 -> 注销热键、毁窗、注销类。
pub(super) fn run_worker(
    commands: Receiver<Command>,
    logger: std::sync::Arc<dyn HotkeyLogger>,
    callback: HotkeyEventCallback,
    ready: Sender<Result<usize, u32>>,
) {
    let class_name = unique_class_name();
    let class_ptr = class_name.as_ptr();
    let instance = module_instance();
    let class = NativeWndClassW {
        style: 0,
        wndproc: Some(window_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: std::ptr::null_mut(),
        cursor: std::ptr::null_mut(),
        background: std::ptr::null_mut(),
        menu_name: std::ptr::null(),
        class_name: class_ptr,
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        let _ = ready.send(Err(unsafe { GetLastError() }.0));
        return;
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_ptr),
            PCWSTR(class_ptr),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            instance,
            None,
        )
    };
    let hwnd = match hwnd {
        Ok(hwnd) => hwnd,
        Err(_) => {
            let code = unsafe { GetLastError() }.0;
            let _ = unsafe { UnregisterClassW(class_ptr, instance.0) };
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
    let _ = unsafe { DestroyWindow(hwnd) };
    let _ = unsafe { UnregisterClassW(class_ptr, instance.0) };
}
