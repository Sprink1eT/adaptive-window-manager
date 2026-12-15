//! 隔离示例 UI 线程（#170）：全部建窗/销毁在专用线程泵内执行，
//! 主阶段线程只经通道收发句柄，绝不注入合成输入。

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

// Win32 最小门面（示例专用，风格与 auto_fit_check 的 ffi 一致）。
#[cfg(windows)]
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
    fn PeekMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn GetForegroundWindow() -> *mut c_void;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[cfg(windows)]
#[repr(C)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    point: Point,
    private: u32,
}

#[cfg(windows)]
enum UiCmd {
    Create {
        ex: u32,
        class: String,
        text: String,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        reply: Sender<usize>,
    },
    Destroy {
        hwnd: usize,
        reply: Sender<bool>,
    },
    Stop,
}

#[cfg(windows)]
pub(super) struct UiThread {
    tx: Sender<UiCmd>,
    stopped: Option<std::sync::mpsc::Receiver<bool>>,
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(Some(0))
        .collect()
}

fn pump_messages() {
    // 非模态泵：STATIC/BUTTON 只需转发关闭等标准消息即可过真机校验。
    let mut msg = Msg {
        hwnd: std::ptr::null_mut(),
        message: 0,
        w_param: 0,
        l_param: 0,
        time: 0,
        point: Point { x: 0, y: 0 },
        private: 0,
    };
    while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, 1) } != 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(windows)]
pub(super) fn spawn_ui_thread() -> UiThread {
    let (tx, rx) = channel::<UiCmd>();
    let (done, stopped) = channel();
    std::thread::spawn(move || {
        let mut owned = std::collections::HashSet::new();
        loop {
            match rx.try_recv() {
                Ok(UiCmd::Create {
                    ex,
                    class,
                    text,
                    style,
                    x,
                    y,
                    w,
                    h,
                    reply,
                }) => {
                    let hwnd = unsafe {
                        CreateWindowExW(
                            ex,
                            wide(&class).as_ptr(),
                            wide(&text).as_ptr(),
                            style,
                            x,
                            y,
                            w,
                            h,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        )
                    };
                    // 即使建窗回执超时或阶段线程 panic，所有权仍留在创建线程。
                    if !hwnd.is_null() {
                        owned.insert(hwnd as usize);
                    }
                    let _ = reply.send(hwnd as usize);
                }
                Ok(UiCmd::Destroy { hwnd, reply }) => {
                    let ok =
                        owned.contains(&hwnd) && unsafe { DestroyWindow(hwnd as *mut c_void) != 0 };
                    if ok {
                        owned.remove(&hwnd);
                    }
                    let _ = reply.send(ok);
                }
                Ok(UiCmd::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            pump_messages();
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut cleaned = true;
        for hwnd in owned {
            cleaned &= unsafe { DestroyWindow(hwnd as *mut c_void) != 0 };
        }
        let _ = done.send(cleaned);
    });
    UiThread {
        tx,
        stopped: Some(stopped),
    }
}

#[cfg(windows)]
impl UiThread {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create(
        &self,
        ex: u32,
        class: &str,
        text: &str,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> usize {
        let (tx, rx) = channel();
        self.tx
            .send(UiCmd::Create {
                ex,
                class: class.into(),
                text: text.into(),
                style,
                x,
                y,
                w,
                h,
                reply: tx,
            })
            .expect("UI 线程应存活");
        rx.recv_timeout(Duration::from_secs(5))
            .expect("建窗应答应及时")
    }
    pub(super) fn destroy(&self, hwnd: usize) -> bool {
        let (tx, rx) = channel();
        let _ = self.tx.send(UiCmd::Destroy { hwnd, reply: tx });
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or(false)
    }
    pub(super) fn stop(&mut self) -> bool {
        let Some(stopped) = self.stopped.take() else {
            return true;
        };
        let _ = self.tx.send(UiCmd::Stop);
        stopped
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or(false)
    }
}

impl Drop for UiThread {
    fn drop(&mut self) {
        if !self.stop() {
            eprintln!("FAIL 自建窗口清理未确认");
        }
    }
}

#[cfg(windows)]
/// 设基线对照窗前台（示例专用基线手段，绝不用于被测提示/靶窗）。
pub(super) fn set_foreground(hwnd: usize) {
    let _ = unsafe { SetForegroundWindow(hwnd as *mut c_void) };
}

/// 窗口是否可见（不激活只读回读）。
pub(super) fn is_visible(hwnd: usize) -> bool {
    hwnd != 0 && unsafe { IsWindowVisible(hwnd as *mut c_void) } != 0
}

pub(super) fn foreground() -> usize {
    unsafe { GetForegroundWindow() as usize }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 夹具异常展开时通知创建线程退出并等清理回执() {
        let (tx, rx) = channel();
        let (done, stopped) = channel();
        let owner = std::thread::spawn(move || {
            assert!(matches!(
                rx.recv_timeout(Duration::from_secs(2)),
                Ok(UiCmd::Stop)
            ));
            done.send(true).expect("必须等清理确认后才退出");
        });
        super::super::finish_phases(
            move || {
                let _ui = UiThread {
                    tx,
                    stopped: Some(stopped),
                };
                panic!("模拟阶段失败");
            },
            |code| {
                assert_eq!(code, 1);
                owner.join().unwrap();
            },
        );
    }
}
