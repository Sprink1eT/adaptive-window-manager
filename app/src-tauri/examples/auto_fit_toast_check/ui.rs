//! 隔离示例 UI 线程（#170）：全部建窗/销毁在专用线程泵内执行，
//! 主阶段线程只经通道收发句柄，绝不注入合成输入。

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use wm_win::window_snapshot::{
    read_window_snapshot, verify_window_identity, WindowIdentity, WindowSnapshot,
};

use super::receipt::ReceiptWatch;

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
    fn WindowFromPoint(point: Point) -> *mut c_void;
    fn GetAncestor(hwnd: *mut c_void, flags: u32) -> *mut c_void;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn GetLastInputInfo(info: *mut InputInfo) -> i32;
    fn ShowWindow(hwnd: *mut c_void, command: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount() -> u32;
}

pub(super) fn window_at(x: i32, y: i32) -> usize {
    // GA_ROOT 只归一化子窗，按根窗核对本进程自建对照窗。
    let hit = unsafe { WindowFromPoint(Point { x, y }) };
    if hit.is_null() {
        return 0;
    }
    unsafe { GetAncestor(hit, 2) as usize }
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
    Show {
        hwnd: usize,
        identity: WindowIdentity,
        reply: Sender<Option<WindowSnapshot>>,
    },
    Watch {
        watch: ReceiptWatch,
        ready: Sender<bool>,
    },
    Destroy {
        hwnd: usize,
        identity: WindowIdentity,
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

fn pump_messages(watch: &mut Option<ReceiptWatch>) {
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
        let outcome = watch.as_mut().and_then(|watch| {
            watch.observe(
                msg.hwnd as usize,
                msg.message,
                msg.time,
                msg.point.x,
                msg.point.y,
            )
        });
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(outcome) = outcome {
            if let Some(watch) = watch.take() {
                let valid = outcome && watch.still_valid();
                watch.finish(valid);
            }
        }
    }
}

#[cfg(windows)]
pub(super) fn spawn_ui_thread() -> UiThread {
    let (tx, rx) = channel::<UiCmd>();
    let (done, stopped) = channel();
    std::thread::spawn(move || {
        let mut owned = std::collections::HashSet::new();
        let mut watch = None;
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
                Ok(UiCmd::Show {
                    hwnd,
                    identity,
                    reply,
                }) => {
                    let raw = HWND(hwnd as *mut c_void);
                    let snap = (owned.contains(&hwnd)
                        && verify_window_identity(raw, &identity).is_ok())
                    .then(|| {
                        // SW_SHOWNA 保留原位置且不激活。紧接显示回读原始双框及 showCmd。
                        unsafe { ShowWindow(raw.0, 8) };
                        read_window_snapshot(raw).ok()
                    })
                    .flatten()
                    .filter(|s| s.identity == identity && is_visible(hwnd));
                    let _ = reply.send(snap);
                }
                Ok(UiCmd::Watch {
                    watch: mut next,
                    ready,
                }) => {
                    // 先清空现有队列，只有明确布防后的新对照窗消息能构成回执。
                    pump_messages(&mut watch);
                    let ok =
                        watch.is_none() && owned.contains(&next.receiver) && next.still_valid();
                    if ok {
                        next.arm(unsafe { GetTickCount() });
                        watch = Some(next);
                    }
                    let _ = ready.send(ok);
                }
                Ok(UiCmd::Destroy {
                    hwnd,
                    identity,
                    reply,
                }) => {
                    let ok = owned.contains(&hwnd)
                        && owned_identity(hwnd) == Some(identity)
                        && unsafe { DestroyWindow(hwnd as *mut c_void) != 0 };
                    if ok {
                        owned.remove(&hwnd);
                    }
                    let _ = reply.send(ok);
                }
                Ok(UiCmd::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            pump_messages(&mut watch);
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut cleaned = true;
        for hwnd in owned {
            cleaned &= owned_identity(hwnd).is_some()
                && unsafe { DestroyWindow(hwnd as *mut c_void) != 0 };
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
    pub(super) fn show(&self, hwnd: usize, identity: WindowIdentity) -> Option<WindowSnapshot> {
        let (tx, rx) = channel();
        let _ = self.tx.send(UiCmd::Show {
            hwnd,
            identity,
            reply: tx,
        });
        rx.recv_timeout(Duration::from_secs(5)).ok().flatten()
    }
    pub(super) fn watch(&self, watch: ReceiptWatch) -> bool {
        let (tx, rx) = channel();
        let _ = self.tx.send(UiCmd::Watch { watch, ready: tx });
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
    }
    pub(super) fn destroy(&self, hwnd: usize, identity: WindowIdentity) -> bool {
        let (tx, rx) = channel();
        let _ = self.tx.send(UiCmd::Destroy {
            hwnd,
            identity,
            reply: tx,
        });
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

#[repr(C)]
struct InputInfo {
    size: u32,
    tick: u32,
}

pub(super) fn last_input_tick() -> Option<u32> {
    let mut info = InputInfo {
        size: std::mem::size_of::<InputInfo>() as u32,
        tick: 0,
    };
    (unsafe { GetLastInputInfo(&mut info) } != 0).then_some(info.tick)
}

pub(super) fn owned_identity(hwnd: usize) -> Option<WindowIdentity> {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(hwnd as *mut c_void, &mut pid) };
    if tid == 0 || pid != std::process::id() {
        return None;
    }
    read_window_snapshot(HWND(hwnd as *mut _))
        .ok()
        .map(|s| s.identity)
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
                assert_eq!(code, 2);
                owner.join().unwrap();
            },
        );
    }
}
