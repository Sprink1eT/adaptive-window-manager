//! 隔离示例 UI 线程（#170）：全部建窗/销毁在专用线程泵内执行，
//! 主阶段线程只经通道收发句柄，绝不注入合成输入。

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use wm_core::frame_geometry::Rect;
use wm_win::window_snapshot::{
    read_window_snapshot, verify_window_identity, WindowIdentity, WindowSnapshot,
};

use super::receipt::ReceiptWatch;
use super::receipt_pair::{after_hint_tick, ReceiptPair, ENTRY_CLICK_WINDOW_MS};
use super::scene_dpi;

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
    fn GetDlgCtrlID(hwnd: *mut c_void) -> i32;
    fn GetAncestor(hwnd: *mut c_void, flags: u32) -> *mut c_void;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn GetLastInputInfo(info: *mut InputInfo) -> i32;
    fn ScreenToClient(hwnd: *mut c_void, point: *mut Point) -> i32;
    fn RedrawWindow(hwnd: *mut c_void, rect: *const c_void, region: *mut c_void, flags: u32)
        -> i32;
    fn SetWindowTextW(hwnd: *mut c_void, text: *const u16) -> i32;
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

pub(super) type TargetGate = Arc<dyn Fn() -> Result<(), &'static str> + Send + Sync>;

pub(super) enum CreationPermit {
    First(ProbePermit),
    Stack(TargetGate),
}

impl CreationPermit {
    fn before_create(&self) -> Result<(), &'static str> {
        match self {
            Self::First(permit) => permit.before_create(),
            Self::Stack(gate) => gate(),
        }
    }
}

#[cfg(windows)]
enum UiCmd {
    Create {
        ex: u32,
        class: String,
        text: String,
        style: u32,
        rect: Rect,
        permit: Option<CreationPermit>,
        reply: Sender<Result<usize, &'static str>>,
    },
    Show {
        hwnd: usize,
        identity: WindowIdentity,
        expected_dpi: i32,
        gate: Option<TargetGate>,
        reply: Sender<Result<WindowSnapshot, &'static str>>,
    },
    Seat {
        hwnd: usize,
        identity: WindowIdentity,
        deadline: Instant,
        retry: bool,
        expected_dpi: i32,
        result: Sender<Result<u32, &'static str>>,
        ready: Sender<bool>,
    },
    WatchFocus {
        hwnd: usize,
        identity: WindowIdentity,
        lost: Arc<AtomicBool>,
        trace: Option<Arc<super::stack_focus::FocusTrace>>,
        ready: Sender<bool>,
    },
    Prompt {
        hwnd: usize,
        identity: WindowIdentity,
        prompt: Prompt,
        ready: Sender<bool>,
    },
    RetireStackCue {
        child: usize,
        parent: usize,
        token: u64,
        deadline: Instant,
        reply: Sender<bool>,
    },
    DrawStackCue {
        request: super::stack_draw::Request,
        reply: Sender<Option<(u64, super::stack_draw::Cue)>>,
    },
    PresentClick {
        watch: ReceiptWatch,
        ready: Sender<Result<(), &'static str>>,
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

pub(super) enum Prompt {
    Seat,
    Reseat,
    Preparing,
    Wait,
    Undo,
}

fn set_prompt(hwnd: usize, prompt: Prompt) -> bool {
    let caption = match prompt {
        Prompt::Seat => "开始验收 · 在此按下并抬起左键",
        Prompt::Reseat => "重按开始验收 · 在此左键点按一次",
        Prompt::Preparing => "正在建立静默基线 · 请停手",
        Prompt::Wait => "请等待下一条提示",
        Prompt::Undo => "现在点提示卡内的「撤销」",
    };
    unsafe { SetWindowTextW(hwnd as *mut c_void, wide(caption).as_ptr()) != 0 }
}

pub(super) fn verify_baseline(hwnd: usize, identity: WindowIdentity) -> Result<(), &'static str> {
    super::receipt_pair::baseline_status(
        foreground() == hwnd,
        owned_identity(hwnd) == Some(identity),
    )
}

pub(super) struct ProbePermit {
    pub(super) hwnd: usize,
    pub(super) identity: WindowIdentity,
    pub(super) tick: u32,
    pub(super) deadline: Instant,
    pub(super) cancelled: Arc<AtomicBool>,
}

impl ProbePermit {
    pub(super) fn verify(&self) -> Result<(), &'static str> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err("exit_requested");
        }
        verify_baseline(self.hwnd, self.identity)?;
        super::receipt_pair::probe_deadline(Instant::now(), self.deadline)
    }

    pub(super) fn ready(&self) -> Result<bool, &'static str> {
        self.verify()?;
        let latest_input = last_input_tick();
        super::receipt_pair::probe_can_start(
            input_clock(),
            self.tick,
            latest_input,
            wm_win::window_observation::ObservationConfig::default().typing_idle_ms,
        )
        .or(Ok(false))
    }

    fn before_create(&self) -> Result<(), &'static str> {
        if self.ready()? {
            Ok(())
        } else {
            Err("probe_quiet_resample")
        }
    }
}

pub(super) fn create_stack_hint(
    hwnd: usize,
    token: u64,
    region: Rect,
    caption: &str,
) -> Option<usize> {
    let control_id = u32::try_from(token).ok()?;
    if control_id == 0 {
        return None;
    }
    let parent = hwnd as *mut c_void;
    let mut origin = Point {
        x: region.x,
        y: region.y,
    };
    if unsafe { ScreenToClient(parent, &mut origin) } == 0 {
        return None;
    }
    let child = unsafe {
        CreateWindowExW(
            0x20,
            wide("STATIC").as_ptr(),
            wide(caption).as_ptr(),
            0x5800_0201, // 禁用的自有子控件，不接管焦点。
            origin.x,
            origin.y,
            region.width,
            region.height,
            parent,
            control_id as usize as *mut c_void,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (!child.is_null()).then_some(child as usize)
}

pub(super) fn same_stack_hint(child: usize, parent: usize, token: u64) -> bool {
    let mut pid = 0;
    let child = child as *mut c_void;
    let parent = parent as *mut c_void;
    unsafe {
        let thread = GetWindowThreadProcessId(child, &mut pid);
        thread != 0
            && pid == std::process::id()
            && GetWindowThreadProcessId(parent, std::ptr::null_mut()) == thread
            && GetAncestor(child, 1) == parent
            && u64::from(GetDlgCtrlID(child) as u32) == token
    }
}

pub(super) fn destroy_stack_hint(hwnd: usize) {
    unsafe { DestroyWindow(hwnd as *mut c_void) };
}

fn show_click_hint(hwnd: usize, region: Rect) -> Option<*mut c_void> {
    let parent = hwnd as *mut c_void;
    let mut origin = Point {
        x: region.x,
        y: region.y,
    };
    if unsafe { ScreenToClient(parent, &mut origin) } == 0 {
        return None;
    }
    // 禁用的 STATIC 只在获准区域中居中绘字。实际按下/抬起仍由父对照窗接收。
    let hint = unsafe {
        CreateWindowExW(
            0x20,
            wide("STATIC").as_ptr(),
            wide("按这里").as_ptr(),
            0x5800_0201, // WS_CHILD | WS_VISIBLE | WS_DISABLED | SS_CENTERIMAGE | SS_CENTER
            origin.x,
            origin.y,
            region.width,
            region.height,
            parent,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    let painted = !hint.is_null()
        && unsafe { SetWindowTextW(parent, wide("").as_ptr()) } != 0
        && unsafe { RedrawWindow(parent, std::ptr::null(), std::ptr::null_mut(), 0x0185) } != 0
        && window_at(region.x + region.width / 2, region.y + region.height / 2) == hwnd;
    if painted {
        Some(hint)
    } else {
        if !hint.is_null() {
            unsafe { DestroyWindow(hint) };
        }
        None
    }
}

struct PresentedClick {
    watch: ReceiptWatch,
    hint: *mut c_void,
}

struct SeatWatch {
    hwnd: usize,
    identity: WindowIdentity,
    deadline: Instant,
    pair: ReceiptPair,
    retry: bool,
    result: Sender<Result<u32, &'static str>>,
}

impl SeatWatch {
    fn check_retry_press(&self, msg: &Msg) -> Result<(), &'static str> {
        if self.retry
            && msg.hwnd as usize == self.hwnd
            && msg.message == 0x0201 // WM_LBUTTONDOWN
            && self.pair.in_window_for(msg.time, ENTRY_CLICK_WINDOW_MS)
        {
            // 在派发前核身与前台，避免重按本身重新取得前台后才被核对。
            verify_baseline(self.hwnd, self.identity)?;
        }
        Ok(())
    }

    fn observe(&mut self, msg: &Msg) -> Option<Result<u32, &'static str>> {
        let down =
            match self
                .pair
                .entry_button(msg.message, msg.hwnd as usize == self.hwnd, msg.time)
            {
                Ok(down) => down?,
                Err(code) => return Some(Err(code)),
            };
        if Instant::now() >= self.deadline {
            return Some(Err("entry_click_timeout"));
        }
        if owned_identity(self.hwnd) != Some(self.identity) {
            return Some(Err("entry_identity_changed"));
        }
        let hit = is_visible(self.hwnd) && window_at(msg.point.x, msg.point.y) == self.hwnd;
        let pair = self.pair.advance(down, hit)?;
        if !pair {
            return Some(Err("entry_click_pair_invalid"));
        }
        if foreground() != self.hwnd {
            return Some(Err("entry_foreground_changed"));
        }
        Some(Ok(msg.time))
    }
}

fn arm_seat(
    hwnd: usize,
    identity: WindowIdentity,
    deadline: Instant,
    retry: bool,
    result: Sender<Result<u32, &'static str>>,
) -> Option<SeatWatch> {
    let expected_foreground = || (foreground() == hwnd) == retry;
    let bound =
        || owned_identity(hwnd) == Some(identity) && is_visible(hwnd) && expected_foreground();
    if !bound() || Instant::now() >= deadline {
        return None;
    }
    let tick = after_hint_tick(
        || {
            let prompt = if retry { Prompt::Reseat } else { Prompt::Seat };
            if set_prompt(hwnd, prompt)
                && unsafe {
                    RedrawWindow(
                        hwnd as *mut c_void,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        0x0185,
                    )
                } != 0
                && bound()
                && Instant::now() < deadline
            {
                Ok(())
            } else {
                Err(())
            }
        },
        input_clock,
    )
    .ok()?;
    let mut pair = ReceiptPair::default();
    pair.arm(tick);
    if retry {
        println!("STAGE name=entry_retry_ready");
    } else {
        println!("STAGE name=entry_ready");
    }
    Some(SeatWatch {
        hwnd,
        identity,
        deadline,
        pair,
        retry,
        result,
    })
}

fn pump_messages(
    watch: &mut Option<PresentedClick>,
    seat: &mut Option<SeatWatch>,
    owned: &std::collections::HashSet<usize>,
) {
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
        let seat_error = seat
            .as_ref()
            .and_then(|item| item.check_retry_press(&msg).err());
        let outcome = watch.as_mut().and_then(|presented| {
            let hwnd = msg.hwnd as usize;
            if !owned.contains(&hwnd) && msg.hwnd != presented.hint {
                return None;
            }
            presented
                .watch
                .observe(hwnd, msg.message, msg.time, || (msg.point.x, msg.point.y))
        });
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let seat_result = seat_error
            .map(Err)
            .or_else(|| seat.as_mut().and_then(|item| item.observe(&msg)));
        if let Some(result) = seat_result {
            if let Some(item) = seat.take() {
                let result = result.and_then(|tick| {
                    set_prompt(item.hwnd, Prompt::Preparing)
                        .then_some(tick)
                        .ok_or("entry_prompt_write")
                });
                let _ = item.result.send(result);
            }
        }
        if let Some(outcome) = outcome {
            if let Some(presented) = watch.take() {
                let remove = outcome.is_err() || presented.watch.clear_hint_after_receipt();
                let removed = !remove || unsafe { DestroyWindow(presented.hint) } != 0;
                let outcome = outcome.and(removed.then_some(()).ok_or("outside_hint_remove"));
                presented.watch.finish(outcome, msg.time);
            }
        }
    }
}

fn show_owned_window(
    owned: bool,
    hwnd: usize,
    identity: WindowIdentity,
    expected_dpi: i32,
    gate: Option<TargetGate>,
) -> Result<WindowSnapshot, &'static str> {
    if !owned {
        return Err("show_window_not_owned");
    }
    let raw = HWND(hwnd as *mut c_void);
    verify_window_identity(raw, &identity).map_err(|_| "show_identity_precheck")?;
    scene_dpi::owned("before_show", hwnd, &identity, expected_dpi)?;
    if let Some(gate) = gate {
        gate()?;
    }
    // SW_SHOWNA 保留原位置且不激活。紧接显示回读原始双框及 showCmd。
    unsafe { ShowWindow(raw.0, 8) };
    let snap = read_window_snapshot(raw).map_err(|_| "show_snapshot_unreadable")?;
    if snap.identity != identity {
        return Err("show_identity_changed");
    }
    if !is_visible(hwnd) {
        return Err("show_not_visible");
    }
    Ok(snap)
}

#[cfg(windows)]
pub(super) fn spawn_ui_thread() -> UiThread {
    let (tx, rx) = channel::<UiCmd>();
    let (done, stopped) = channel();
    std::thread::spawn(move || {
        let mut owned = std::collections::HashSet::new();
        let mut watch = None;
        let mut seat = None;
        loop {
            match rx.try_recv() {
                Ok(UiCmd::Create {
                    ex,
                    class,
                    text,
                    style,
                    rect,
                    permit,
                    reply,
                }) => {
                    let precheck = permit
                        .as_ref()
                        .map_or(Ok(()), CreationPermit::before_create);
                    if let Err(code) = precheck {
                        let _ = reply.send(Err(code));
                        continue;
                    }
                    let hwnd = unsafe {
                        CreateWindowExW(
                            ex,
                            wide(&class).as_ptr(),
                            wide(&text).as_ptr(),
                            style,
                            rect.x,
                            rect.y,
                            rect.width,
                            rect.height,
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
                    let _ = reply.send(
                        (!hwnd.is_null())
                            .then_some(hwnd as usize)
                            .ok_or("fixture_create_failed"),
                    );
                }
                Ok(UiCmd::Show {
                    hwnd,
                    identity,
                    expected_dpi,
                    gate,
                    reply,
                }) => {
                    let _ = reply.send(show_owned_window(
                        owned.contains(&hwnd),
                        hwnd,
                        identity,
                        expected_dpi,
                        gate,
                    ));
                }
                Ok(UiCmd::Seat {
                    hwnd,
                    identity,
                    deadline,
                    retry,
                    expected_dpi,
                    result,
                    ready,
                }) => {
                    pump_messages(&mut watch, &mut seat, &owned);
                    let armed = if watch.is_none() && seat.is_none() && owned.contains(&hwnd) {
                        match scene_dpi::owned("before_seat", hwnd, &identity, expected_dpi) {
                            Ok(()) => {
                                seat = arm_seat(hwnd, identity, deadline, retry, result);
                                seat.is_some()
                            }
                            Err(code) => result.send(Err(code)).is_ok(),
                        }
                    } else {
                        false
                    };
                    let _ = ready.send(armed);
                }
                Ok(UiCmd::WatchFocus {
                    hwnd,
                    identity,
                    lost,
                    trace,
                    ready,
                }) => {
                    let ok = owned.contains(&hwnd)
                        && verify_baseline(hwnd, identity).is_ok()
                        && super::stack_focus::install(hwnd, lost, trace);
                    let _ = ready.send(ok);
                }
                Ok(UiCmd::Prompt {
                    hwnd,
                    identity,
                    prompt,
                    ready,
                }) => {
                    let ok = owned.contains(&hwnd)
                        && owned_identity(hwnd) == Some(identity)
                        && is_visible(hwnd)
                        && set_prompt(hwnd, prompt);
                    let _ = ready.send(ok);
                }
                Ok(UiCmd::RetireStackCue {
                    child,
                    parent,
                    token,
                    deadline,
                    reply,
                }) => {
                    let retired = Instant::now() < deadline
                        && owned.contains(&parent)
                        && same_stack_hint(child, parent, token)
                        && unsafe { DestroyWindow(child as *mut _) } != 0;
                    let _ = reply.send(retired);
                }
                Ok(UiCmd::DrawStackCue { request, reply }) => {
                    // 使用当前线程持有的对照窗，过期排队请求在画字之前即作废。
                    if owned.contains(&request.hwnd) {
                        if let Some(cue) = request.draw() {
                            let child = cue.child();
                            if reply.send(Some((request.token, cue))).is_err() {
                                destroy_stack_hint(child);
                            }
                            continue;
                        }
                    }
                    let _ = reply.send(None);
                }
                Ok(UiCmd::PresentClick {
                    watch: mut next,
                    ready,
                }) => {
                    let result =
                        if watch.is_some() || seat.is_some() || !owned.contains(&next.receiver) {
                            Err("outside_watch_arm")
                        } else {
                            // 从清消息队列到同步绘制及布防都在本线程，中途不分派左键消息。
                            pump_messages(&mut watch, &mut seat, &owned);
                            let mut painted = None;
                            let armed = after_hint_tick(
                                || {
                                    if !next.still_valid() {
                                        return Err("outside_pre_hint_state_changed");
                                    }
                                    let hint = next.hint_area().ok_or("outside_hint_frame")?;
                                    painted = show_click_hint(next.receiver, hint);
                                    if painted.is_none() {
                                        return Err("outside_hint_root_or_paint");
                                    }
                                    if !next.still_valid() {
                                        return Err("outside_during_hint_state_changed");
                                    }
                                    Ok(())
                                },
                                || unsafe { GetTickCount() },
                            );
                            match (armed, painted) {
                                (Ok(tick), Some(hint)) => {
                                    next.arm(tick);
                                    watch = Some(PresentedClick { watch: next, hint });
                                    Ok(())
                                }
                                (result, hint) => {
                                    if let Some(hint) = hint {
                                        unsafe { DestroyWindow(hint) };
                                    }
                                    result.and(Err("outside_hint_root_or_paint"))
                                }
                            }
                        };
                    let _ = ready.send(result);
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
            pump_messages(&mut watch, &mut seat, &owned);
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
    pub(super) fn create(
        &self,
        ex: u32,
        class: &str,
        text: &str,
        style: u32,
        rect: Rect,
        permit: Option<CreationPermit>,
    ) -> Result<usize, &'static str> {
        let (tx, rx) = channel();
        self.tx
            .send(UiCmd::Create {
                ex,
                class: class.into(),
                text: text.into(),
                style,
                rect,
                permit,
                reply: tx,
            })
            .map_err(|_| "fixture_create_request")?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "fixture_create_receipt")?
    }
    pub(super) fn show(
        &self,
        hwnd: usize,
        identity: WindowIdentity,
        expected_dpi: i32,
    ) -> Result<WindowSnapshot, &'static str> {
        self.show_with_gate(hwnd, identity, expected_dpi, None)
    }

    pub(super) fn show_with_gate(
        &self,
        hwnd: usize,
        identity: WindowIdentity,
        expected_dpi: i32,
        gate: Option<TargetGate>,
    ) -> Result<WindowSnapshot, &'static str> {
        let (tx, rx) = channel();
        self.tx
            .send(UiCmd::Show {
                hwnd,
                identity,
                expected_dpi,
                gate,
                reply: tx,
            })
            .map_err(|_| "show_request_lost")?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "show_receipt_missing")?
    }
    pub(super) fn seat(
        &self,
        hwnd: usize,
        identity: WindowIdentity,
        deadline: Instant,
        retry: bool,
        expected_dpi: i32,
    ) -> Option<Receiver<Result<u32, &'static str>>> {
        let (tx, rx) = channel();
        let (result, returned) = channel();
        self.tx
            .send(UiCmd::Seat {
                hwnd,
                identity,
                deadline,
                retry,
                expected_dpi,
                result,
                ready: tx,
            })
            .ok()?;
        rx.recv_timeout(
            deadline
                .checked_duration_since(Instant::now())?
                .min(Duration::from_secs(2)),
        )
        .ok()?
        .then_some(returned)
    }

    pub(super) fn watch_focus(
        &self,
        hwnd: usize,
        identity: WindowIdentity,
    ) -> Option<Arc<AtomicBool>> {
        self.watch_focus_with_trace(hwnd, identity, None)
    }

    pub(super) fn watch_focus_with_trace(
        &self,
        hwnd: usize,
        identity: WindowIdentity,
        trace: Option<Arc<super::stack_focus::FocusTrace>>,
    ) -> Option<Arc<AtomicBool>> {
        let lost = Arc::new(AtomicBool::new(false));
        let (ready, reply) = channel();
        self.tx
            .send(UiCmd::WatchFocus {
                hwnd,
                identity,
                lost: lost.clone(),
                trace,
                ready,
            })
            .ok()?;
        reply
            .recv_timeout(Duration::from_secs(2))
            .ok()?
            .then_some(lost)
    }

    pub(super) fn prompt(&self, hwnd: usize, identity: WindowIdentity, prompt: Prompt) -> bool {
        let (tx, rx) = channel();
        let _ = self.tx.send(UiCmd::Prompt {
            hwnd,
            identity,
            prompt,
            ready: tx,
        });
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
    }

    pub(super) fn retire_stack_cue(&self, cue: &super::stack_draw::Cue, deadline: Instant) -> bool {
        let (child, parent, token) = cue.binding();
        let (reply, done) = channel();
        self.tx
            .send(UiCmd::RetireStackCue {
                child,
                parent,
                token,
                deadline,
                reply,
            })
            .is_ok()
            && deadline
                .checked_duration_since(Instant::now())
                .is_some_and(|left| done.recv_timeout(left) == Ok(true))
    }

    pub(super) fn draw_stack_cue(
        &self,
        request: super::stack_draw::Request,
    ) -> Option<(u64, super::stack_draw::Cue)> {
        let deadline = request.deadline;
        let (reply, receive) = channel();
        self.tx.send(UiCmd::DrawStackCue { request, reply }).ok()?;
        let token = receive
            .recv_timeout(deadline.checked_duration_since(Instant::now())?)
            .ok()??;
        (Instant::now() < deadline).then_some(token)
    }

    pub(super) fn present_click(&self, watch: ReceiptWatch) -> Result<(), &'static str> {
        let (tx, rx) = channel();
        self.tx
            .send(UiCmd::PresentClick { watch, ready: tx })
            .map_err(|_| "outside_watch_request_missing")?;
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| "outside_watch_receipt_missing")?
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
            eprintln!("UNVERIFIED code=owned_window_cleanup_unconfirmed");
        }
    }
}

#[repr(C)]
struct InputInfo {
    size: u32,
    tick: u32,
}

pub(super) fn input_clock() -> u32 {
    unsafe { GetTickCount() }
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
