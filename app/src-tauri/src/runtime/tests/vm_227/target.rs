use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, SetFocus, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetGUIThreadInfo, GetWindowThreadProcessId, PeekMessageW, RegisterClassW, SetForegroundWindow,
    ShowWindow, TranslateMessage, UnregisterClassW, GUITHREADINFO, MSG, PM_REMOVE, SW_SHOW,
    SW_SHOWNA, WINDOWPOS, WINDOW_EX_STYLE, WM_WINDOWPOSCHANGING, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use wm_core::frame_geometry::Rect;
use wm_win::window_snapshot::{
    read_window_snapshot, verify_window_identity, WindowIdentity, WindowSnapshot,
};

use super::{wait_until, WAIT};
const HOLD_LIMIT: Duration = Duration::from_secs(14);
const PREFIX: &str = "AWM227_PIPE ";
const PROPERTY: &[u16] = &[65, 87, 77, 50, 50, 55, 79, 119, 110, 101, 100, 0];

#[link(name = "user32")]
extern "system" {
    fn SetPropW(hwnd: *mut c_void, name: *const u16, value: *mut c_void) -> i32;
    fn GetPropW(hwnd: *mut c_void, name: *const u16) -> *mut c_void;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
}

#[derive(Clone, Copy)]
pub(super) struct Owned {
    pub(super) identity: WindowIdentity,
    raw: usize,
    stamp: usize,
    pid: u32,
    tid: u32,
}

impl Owned {
    pub(super) fn still_owned(self) -> bool {
        let mut pid = 0;
        let hwnd = HWND(self.raw as *mut c_void);
        (unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) == self.tid })
            && pid == self.pid
            && unsafe { GetPropW(hwnd.0, PROPERTY.as_ptr()) as usize == self.stamp }
            && verify_window_identity(hwnd, &self.identity).is_ok()
    }

    pub(super) fn snapshot(self) -> WindowSnapshot {
        assert!(self.still_owned(), "private target identity");
        let snap =
            read_window_snapshot(HWND(self.raw as *mut c_void)).expect("private target snapshot");
        assert_eq!(snap.identity, self.identity);
        snap
    }
}

#[derive(Clone, Copy)]
pub(super) struct Control {
    window: Owned,
    input_tick: u32,
}

impl Control {
    pub(super) fn capture(window: Owned) -> Self {
        let control = Self {
            window,
            input_tick: last_input().expect("input tick"),
        };
        wait_until("owned control focus", || control.valid());
        control
    }

    pub(super) fn valid(self) -> bool {
        let hwnd = HWND(self.window.raw as *mut c_void);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..GUITHREADINFO::default()
        };
        self.window.still_owned()
            && last_input() == Some(self.input_tick)
            && unsafe { GetForegroundWindow() == hwnd }
            && unsafe { GetGUIThreadInfo(self.window.tid, &mut info).is_ok() }
            && info.hwndActive == hwnd
            && info.hwndFocus == hwnd
    }
}

fn last_input() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe { GetLastInputInfo(&mut info).as_bool() }.then_some(info.dwTime)
}

pub(super) struct ChildTarget {
    child: Child,
    input: Option<ChildStdin>,
    messages: Receiver<String>,
}

impl ChildTarget {
    pub(super) fn spawn() -> Self {
        let mut child = Command::new(std::env::current_exe().expect("fixture exe"))
            .args([
                "runtime::tests::vm_227::target::vm_target",
                "--exact",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("AWM227_CHILD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("fixture child");
        let (send, messages) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some((_, private)) = line.split_once(PREFIX) {
                    if send.send(private.to_owned()).is_err() {
                        break;
                    }
                }
            }
        });
        Self {
            input: child.stdin.take(),
            child,
            messages,
        }
    }

    pub(super) fn command(&mut self, line: &str) {
        assert!(
            self.child.try_wait().unwrap().is_none(),
            "fixture target exited"
        );
        let stdin = self.input.as_mut().expect("fixture input");
        writeln!(stdin, "{line}").expect("fixture command");
        stdin.flush().expect("fixture flush");
    }

    pub(super) fn expect(&self, kind: &str) {
        assert_eq!(self.messages.recv_timeout(WAIT).as_deref(), Ok(kind));
    }

    pub(super) fn make(&mut self, role: &str) -> Owned {
        self.command(&format!("make {role}"));
        let reply = self
            .messages
            .recv_timeout(WAIT)
            .expect("fixture create receipt");
        let mut fields = reply.split_ascii_whitespace();
        assert_eq!(fields.next(), Some("owned"));
        let raw = fields.next().unwrap().parse::<usize>().unwrap();
        let stamp = fields.next().unwrap().parse::<usize>().unwrap();
        assert!(fields.next().is_none() && raw != 0 && stamp != 0);
        let hwnd = HWND(raw as *mut c_void);
        let mut pid = 0;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        assert!(tid != 0 && pid == self.child.id() && self.child.try_wait().unwrap().is_none());
        let identity = read_window_snapshot(hwnd)
            .expect("bound target snapshot")
            .identity;
        let owned = Owned {
            identity,
            raw,
            stamp,
            pid,
            tid,
        };
        assert!(owned.still_owned());
        owned
    }

    pub(super) fn pid(&self) -> u32 {
        self.child.id()
    }

    pub(super) fn finish(&mut self) {
        drop(self.input.take());
        wait_until("fixture process exit", || {
            self.child
                .try_wait()
                .expect("fixture child status")
                .is_some_and(|s| {
                    assert!(s.success(), "fixture child exit");
                    true
                })
        });
    }
}

impl Drop for ChildTarget {
    fn drop(&mut self) {
        // EOF 让子进程自行解除屏障和销毁自建窗，外层进程检查失败不得当作通过。
        drop(self.input.take());
    }
}

#[derive(Default)]
struct HoldState {
    expected: Option<(usize, Rect)>,
    released: bool,
}
static HOLD: OnceLock<(Mutex<HoldState>, Condvar)> = OnceLock::new();

fn pipe(message: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{PREFIX}{message}");
    let _ = stdout.flush();
}

unsafe extern "system" fn target_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_WINDOWPOSCHANGING && l.0 != 0 {
        let pos = &*(l.0 as *const WINDOWPOS);
        let next = Rect {
            x: pos.x,
            y: pos.y,
            width: pos.cx,
            height: pos.cy,
        };
        if let Some((state, changed)) = HOLD.get() {
            if let Ok(mut state) = state.lock() {
                if state.expected == Some((hwnd.0 as usize, next)) {
                    state.expected = None;
                    pipe("blocked");
                    if let Ok((state, _)) =
                        changed.wait_timeout_while(state, HOLD_LIMIT, |s| !s.released)
                    {
                        pipe(if state.released {
                            "released"
                        } else {
                            "self_release"
                        });
                    }
                }
            }
        }
    }
    DefWindowProcW(hwnd, msg, w, l)
}

enum Ui {
    Make {
        stamp: usize,
        reply: Sender<usize>,
    },
    Show {
        raw: usize,
        activate: bool,
        reply: Sender<()>,
    },
    Stop,
}

fn run_ui(commands: Receiver<Ui>, role: &str) {
    let class: Vec<u16> = format!("AWM227FixtureOwned{role}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let instance = HINSTANCE(unsafe { GetModuleHandleW(std::ptr::null()) });
    let wc = WNDCLASSW {
        lpfnWndProc: Some(target_proc),
        hInstance: instance,
        lpszClassName: PCWSTR(class.as_ptr()),
        ..WNDCLASSW::default()
    };
    assert_ne!(unsafe { RegisterClassW(&wc) }, 0);
    let mut owned = Vec::new();
    loop {
        match commands.try_recv() {
            Ok(Ui::Make { stamp, reply }) => {
                let offset = i32::try_from(stamp).unwrap();
                let hwnd = unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(class.as_ptr()),
                        PCWSTR::null(),
                        WS_OVERLAPPEDWINDOW,
                        70 + offset * 55,
                        80 + offset * 35,
                        390,
                        280,
                        None,
                        None,
                        instance,
                        None,
                    )
                }
                .expect("owned fixture window");
                owned.push(hwnd);
                assert_ne!(
                    unsafe { SetPropW(hwnd.0, PROPERTY.as_ptr(), stamp as *mut c_void) },
                    0
                );
                let _ = reply.send(hwnd.0 as usize);
            }
            Ok(Ui::Show {
                raw,
                activate,
                reply,
            }) => {
                let hwnd = HWND(raw as *mut c_void);
                assert!(owned.contains(&hwnd));
                unsafe {
                    let _ = ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNA });
                    if activate {
                        let _ = SetForegroundWindow(hwnd);
                        let _ = SetFocus(hwnd);
                    }
                }
                let _ = reply.send(());
            }
            Ok(Ui::Stop) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    for hwnd in owned {
        unsafe { DestroyWindow(hwnd) }.expect("destroy fixture window");
    }
    unsafe { UnregisterClassW(PCWSTR(class.as_ptr()), instance) }
        .expect("unregister fixture class");
}

fn release() {
    let (state, changed) = HOLD.get().unwrap();
    state.lock().unwrap().released = true;
    changed.notify_one();
}

#[test]
#[ignore = "仅精确托管 Windows VM 的自建靶窗子进程"]
fn vm_target() {
    super::verify_environment();
    assert_eq!(std::env::var("AWM227_CHILD").as_deref(), Ok("1"));
    assert!(HOLD
        .set((Mutex::new(HoldState::default()), Condvar::new()))
        .is_ok());
    let (commands, ui) = mpsc::channel();
    let worker = std::thread::spawn(move || run_ui(ui, "Normal"));
    // 单独窗口线程让退出后到达的合成业务事件不依赖被阻塞的恢复靶窗。
    let (late_commands, late_ui) = mpsc::channel();
    let late_worker = std::thread::spawn(move || run_ui(late_ui, "Late"));
    let mut windows = std::collections::BTreeMap::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("private fixture pipe");
        let mut fields = line.split_ascii_whitespace();
        match fields.next() {
            Some("make") => {
                let role = fields.next().unwrap().to_owned();
                let stamp = windows.len() + 1;
                assert!(matches!(
                    role.as_str(),
                    "control" | "seed" | "target" | "late"
                ));
                let (reply, current) = mpsc::channel();
                let queue = if role == "late" {
                    &late_commands
                } else {
                    &commands
                };
                queue.send(Ui::Make { stamp, reply }).unwrap();
                let raw = current.recv_timeout(WAIT).unwrap();
                assert!(windows.insert(role, raw).is_none());
                pipe(&format!("owned {raw} {stamp}"));
            }
            Some("show") => {
                let role = fields.next().unwrap();
                let (reply, current) = mpsc::channel();
                let queue = if role == "late" {
                    &late_commands
                } else {
                    &commands
                };
                queue
                    .send(Ui::Show {
                        raw: windows[role],
                        activate: role == "control",
                        reply,
                    })
                    .unwrap();
                current.recv_timeout(WAIT).unwrap();
                pipe("shown");
            }
            Some("arm") => {
                let mut next = || fields.next().unwrap().parse::<i32>().unwrap();
                let mut guard = HOLD.get().unwrap().0.lock().unwrap();
                assert!(guard.expected.is_none());
                guard.expected = Some((
                    windows["target"],
                    Rect {
                        x: next(),
                        y: next(),
                        width: next(),
                        height: next(),
                    },
                ));
                guard.released = false;
                pipe("armed");
            }
            Some("release") => release(),
            _ => panic!("unknown private fixture command"),
        }
    }
    release();
    commands.send(Ui::Stop).unwrap();
    late_commands.send(Ui::Stop).unwrap();
    worker.join().unwrap();
    late_worker.join().unwrap();
}
