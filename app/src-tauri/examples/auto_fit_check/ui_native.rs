//! UI 线程原生执行体（#168 真机死锁修复）：消息窗与命令执行的真实
//! Win32 调用集中于此文件，门面在 ui_thread.rs。

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender};

use super::ui_thread::{Cmd, CreateReq, WM_APP_CMD};

#[path = "hosted_contrast.rs"]
pub(super) mod contrast;

/// 线程内独占状态（只在 UI 线程访问）。
struct WorkerState {
    cmds: Receiver<Cmd>,
    windows: Vec<usize>,
    prompt_class: Option<super::prompt_win::PromptClass>,
}

thread_local! {
    static WORKER: std::cell::RefCell<Option<WorkerState>> = const { std::cell::RefCell::new(None) };
}

#[repr(C)]
#[derive(Default)]
struct RectEdges {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
}

type WndProc = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;

#[repr(C)]
struct WndClassW {
    style: u32,
    wndproc: Option<WndProc>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    instance: *mut c_void,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
}

#[link(name = "user32")]
extern "system" {
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: *mut c_void,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> *mut c_void;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn IsWindow(hwnd: *mut c_void) -> i32;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
    fn GetWindowRect(hwnd: *mut c_void, rect: *mut RectEdges) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetFocus() -> *mut c_void;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn SetFocus(hwnd: *mut c_void) -> *mut c_void;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, w_param: usize, l_param: isize) -> i32;
    fn PostQuitMessage(exit_code: i32);
    fn GetMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn UnregisterClassW(class_name: *const u16, instance: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
}

const SW_SHOW: i32 = 5;

unsafe extern "system" fn window_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    if msg == WM_APP_CMD {
        drain_commands();
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}

fn drain_commands() {
    loop {
        let cmd = WORKER.with(|state| {
            state
                .borrow()
                .as_ref()
                .and_then(|worker| worker.cmds.try_recv().ok())
        });
        let Some(cmd) = cmd else { break };
        if execute_command(cmd) {
            unsafe { PostQuitMessage(0) };
            break;
        }
    }
}

fn execute_command(cmd: Cmd) -> bool {
    match cmd {
        Cmd::Create { req, reply } => {
            let result = create_target_window(&req);
            if let Ok(raw) = &result {
                WORKER.with(|state| {
                    if let Some(worker) = state.borrow_mut().as_mut() {
                        worker.windows.push(*raw);
                    }
                });
            }
            let _ = reply.send(result);
            false
        }
        Cmd::Destroy { hwnd, reply } => {
            destroy_one(hwnd);
            let _ = reply.send(true);
            false
        }
        Cmd::Edges { hwnd, reply } => {
            let _ = reply.send(read_edges(hwnd));
            false
        }
        Cmd::HitTest { hwnd, mode, reply } => {
            let _ = reply.send(super::prompt_win::verify_hit_test(hwnd, mode));
            false
        }
        Cmd::Show { hwnd } => {
            unsafe {
                ShowWindow(hwnd as *mut c_void, SW_SHOW);
            }
            false
        }
        Cmd::Focus { reply } => {
            let _ = reply.send(unsafe { GetFocus() } as usize);
            false
        }
        Cmd::FocusHostedControl { hwnd, reply } => {
            let _ = reply.send(focus_hosted_control(hwnd));
            false
        }
        Cmd::ShowHosted { hwnd, stamp, reply } => {
            let _ = reply.send(show_hosted(hwnd, stamp));
            false
        }
        Cmd::CreateContrast {
            req,
            generation,
            reply,
        } => {
            let result = contrast::create(&req, generation);
            if reply.send(result).is_err() {
                contrast::retire_residual();
            }
            false
        }
        Cmd::BindContrast {
            hwnd,
            generation,
            identity,
            reply,
        } => {
            let _ = reply.send(contrast::bind(hwnd, generation, identity));
            false
        }
        Cmd::ShowContrast {
            hwnd,
            generation,
            reply,
        } => {
            let _ = reply.send(contrast::show(hwnd, generation));
            false
        }
        Cmd::CloseContrast {
            hwnd,
            generation,
            owned,
            reply,
        } => {
            let _ = reply.send(contrast::close(hwnd, generation, owned));
            false
        }
        Cmd::DestroyHosted { hwnd, stamp, reply } => {
            let owned = super::hosted_gate::property_matches(hwnd, stamp);
            if owned {
                destroy_one(hwnd);
            } else {
                forget_window(hwnd);
            }
            let destroyed = owned && unsafe { IsWindow(hwnd as *mut c_void) == 0 };
            let _ = reply.send(destroyed);
            false
        }
        Cmd::Foreground { reply } => {
            let _ = reply.send(unsafe { GetForegroundWindow() } as usize);
            false
        }
        Cmd::Shutdown { reply } => {
            let _ = reply.send(());
            true
        }
    }
}

fn show_hosted(hwnd: usize, stamp: usize) -> bool {
    let native = hwnd as *mut c_void;
    super::hosted_gate::property_matches(hwnd, stamp)
        && unsafe {
            IsWindowVisible(native) == 0 && {
                ShowWindow(native, 8); // SW_SHOWNA
                IsWindowVisible(native) != 0
            }
        }
}

/// 仅在托管 VM 的准备阶段激活本线程自有的对照窗。
fn focus_hosted_control(raw: usize) -> bool {
    let owned = WORKER.with(|state| {
        state
            .borrow()
            .as_ref()
            .is_some_and(|worker| worker.windows.contains(&raw))
    });
    if !owned {
        return false;
    }
    let hwnd = raw as *mut c_void;
    unsafe {
        if GetForegroundWindow() != hwnd {
            SetForegroundWindow(hwnd);
        }
        if GetForegroundWindow() == hwnd {
            SetFocus(hwnd);
        }
        GetForegroundWindow() == hwnd && GetFocus() == hwnd
    }
}

/// 向命令消息窗投递唤醒消息（门面 `wake` 的原生实现）。
pub(super) fn post_wake(hwnd_raw: usize) -> bool {
    unsafe { PostMessageW(hwnd_raw as *mut c_void, WM_APP_CMD, 0, 0) != 0 }
}

fn create_target_window(req: &CreateReq) -> Result<usize, String> {
    let system_class = wide(&req.class);
    let class_ptr = if req.prompt_class {
        let registered = WORKER.with(|state| {
            state
                .borrow()
                .as_ref()
                .and_then(|worker| worker.prompt_class.as_ref().map(|class| class.name_ptr()))
        });
        match registered {
            Some(ptr) => ptr,
            None => return Err("prompt_class_not_registered".to_owned()),
        }
    } else {
        system_class.as_ptr()
    };
    let text_w = wide(&req.text);
    // hInstance 与 RegisterClassW 一致（本模块句柄），系统类同样适用该约定。
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let hwnd = unsafe {
        CreateWindowExW(
            req.ex_style,
            class_ptr,
            text_w.as_ptr(),
            req.style,
            req.x,
            req.y,
            req.width,
            req.height,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        Err(format!("create_window_failed class={}", req.class))
    } else {
        Ok(hwnd as usize)
    }
}

fn destroy_one(hwnd_raw: usize) {
    let hwnd = hwnd_raw as *mut c_void;
    let alive = unsafe { IsWindow(hwnd) != 0 };
    if alive {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    forget_window(hwnd_raw);
}

fn forget_window(hwnd_raw: usize) {
    WORKER.with(|state| {
        if let Some(worker) = state.borrow_mut().as_mut() {
            worker.windows.retain(|w| *w != hwnd_raw);
        }
    });
}

fn destroy_residual_windows() -> bool {
    let residual: Vec<usize> = WORKER.with(|state| {
        state
            .borrow()
            .as_ref()
            .map(|worker| worker.windows.clone())
            .unwrap_or_default()
    });
    let mut cleaned = contrast::retire_residual();
    for raw in residual {
        destroy_one(raw);
        cleaned &= unsafe { IsWindow(raw as *mut c_void) == 0 };
    }
    cleaned
}

fn read_edges(hwnd_raw: usize) -> (i32, i32, i32, i32) {
    let mut rect = RectEdges::default();
    let ok = unsafe { GetWindowRect(hwnd_raw as *mut c_void, std::ptr::from_mut(&mut rect)) };
    assert!(ok != 0, "读取靶窗外框失败");
    (rect.left, rect.top, rect.right, rect.bottom)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 每实例唯一类名：原子序号防同进程多 UI 线程重复注册同名类冲突
/// （同 `window_observation/worker` 先例），各自退出时照常注销。
fn unique_class_name() -> Vec<u16> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("AdaptiveWM_AutoFitCheckMsg_{}_{serial}", std::process::id())
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

/// 注册消息窗类并创建隐形命令消息窗；失败带错误描述返回。
fn create_message_window() -> Result<(*mut c_void, Vec<u16>, *mut c_void), String> {
    let class_name = unique_class_name();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class = WndClassW {
        style: 0,
        wndproc: Some(window_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        instance,
        icon: std::ptr::null_mut(),
        cursor: std::ptr::null_mut(),
        background: std::ptr::null_mut(),
        menu_name: std::ptr::null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(std::ptr::addr_of!(class)) } == 0 {
        return Err("register_class_failed".to_owned());
    }
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            -3isize as *mut c_void, // HWND_MESSAGE
            std::ptr::null_mut(),
            instance,
            std::ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        unsafe {
            UnregisterClassW(class_name.as_ptr(), instance);
        }
        return Err("create_message_window_failed".to_owned());
    }
    Ok((hwnd, class_name, instance))
}

fn message_loop() -> bool {
    let mut message = Msg::default();
    loop {
        let fetched =
            unsafe { GetMessageW(std::ptr::from_mut(&mut message), std::ptr::null_mut(), 0, 0) };
        if fetched <= 0 {
            return fetched == 0;
        }
        unsafe {
            TranslateMessage(std::ptr::addr_of!(message));
            DispatchMessageW(std::ptr::addr_of!(message));
        }
    }
}

/// UI 线程主体：建消息窗与提示窗类 → 就绪 → 泵消息 → 全量清理
/// （残留窗/消息窗/提示窗类对称注销，零残留）。
pub(super) fn run_worker(
    cmds: Receiver<Cmd>,
    ready: Sender<Result<usize, String>>,
) -> (bool, Option<contrast::DeferredClass>) {
    let (msg_hwnd, class_name, instance) = match create_message_window() {
        Ok(created) => created,
        Err(error) => {
            let _ = ready.send(Err(error));
            return (false, None);
        }
    };
    let prompt_class = match super::prompt_win::register_prompt_class() {
        Ok(registered) => Some(registered),
        Err(error) => {
            unsafe {
                DestroyWindow(msg_hwnd);
                UnregisterClassW(class_name.as_ptr(), instance);
            }
            let _ = ready.send(Err(error));
            return (false, None);
        }
    };
    WORKER.with(|state| {
        *state.borrow_mut() = Some(WorkerState {
            cmds,
            windows: Vec::new(),
            prompt_class,
        });
    });
    let exited = ready.send(Ok(msg_hwnd as usize)).is_ok() && message_loop();
    // 循环退出后在本线程全量清理：残留窗口 → 消息窗 → 注销类。
    let residuals_gone = destroy_residual_windows();
    let (message_gone, message_class_gone) = unsafe {
        (
            DestroyWindow(msg_hwnd) != 0,
            UnregisterClassW(class_name.as_ptr(), instance) != 0,
        )
    };
    let prompt_class = WORKER.with(|state| {
        state
            .borrow_mut()
            .take()
            .and_then(|mut worker| worker.prompt_class.take())
    });
    let prompt_class_gone = prompt_class.is_some_and(|class| class.unregister());
    let clean = exited && residuals_gone && message_gone && message_class_gone && prompt_class_gone;
    (clean, contrast::defer_class_until_thread_exit())
}
