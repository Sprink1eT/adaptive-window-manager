//! 确认后只取一个前台目标。应用与撤销始终按该目标复核，绝不重选前台。
use super::comparison::{compare, Comparison, Sample};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::{thread::sleep, time::Duration};
use windows::core::{w, HSTRING};
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::*,
    },
};
use wm_win::{
    ensure_and_verify_pm_v2,
    monitor::MonitorInfo,
    process_privacy::{query_window_process_name, ProcessNameQuery},
    window_actions::{snapshot_has_trusted_dwm_frame, snapshot_monitor_info},
    window_observation::permits_window_trial,
    window_snapshot::{read_window_snapshot, WindowFrame, WindowSnapshot, WindowState},
    SingleInstanceGuard,
};

const CHANGED: &str = "窗口或屏幕已变化，请等窗口停稳后重新预览。";
const UNSUPPORTED: &str =
    "请选择普通、可调大小、未最大化的应用主窗口。会跳过隐私名单内的应用、提权窗口和无法核实的窗口。";
const UNVERIFIED: &str = "无法核实窗口身份、可见边框或显示器，已停止。";

pub fn explain(reason: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(reason), w!("适窗 · 单窗试用"), MB_OK);
    }
}

pub fn run() -> Result<(), &'static str> {
    if !ensure_and_verify_pm_v2().actual_level.is_pm_v2() {
        return Err(UNVERIFIED);
    }
    let _instance = SingleInstanceGuard::acquire()
        .map_err(|_| UNVERIFIED)?
        .ok_or("适窗已在运行。请先退出其他实例，避免重复调整。")?;
    let confirmed = unsafe {
        MessageBoxW(None,
            w!("点“确定”后，请在 5 秒内切到想试的普通窗口，保持静止。\n\n只在本机核对应用身份、隐私名单和窗口外框。不读标题或正文，不截图。\n\n预览不会改动窗口。点“应用建议”才会调整，原窗口未再变化时，关闭试用前可撤销。应用自身可能记住新尺寸。"),
            w!("适窗 · 单窗试用"), MB_OKCANCEL | MB_ICONINFORMATION)
    };
    if confirmed != IDOK {
        return Ok(());
    }
    sleep(Duration::from_secs(5));
    let hwnd = unsafe { GetForegroundWindow() };
    let _watch = Watch::start(hwnd)?;
    let (target, preview) = capture(hwnd)?;
    super::view::show(target, preview).map_err(|_| "无法打开试用界面。")
}

// 快照身份还不能识别同线程复用 HWND。只订阅这个目标线程的创建/销毁，
// 在拥有消息循环的线程上安装并释放。事件只使会话失效，不触发任何写入。
static WATCHED: AtomicUsize = AtomicUsize::new(0);
static LOST: AtomicBool = AtomicBool::new(false);
pub struct Watch(HWINEVENTHOOK);

unsafe extern "system" fn lifecycle(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object == 0 && child == 0 && hwnd.0 as usize == WATCHED.load(Ordering::Acquire) {
        LOST.store(true, Ordering::Release);
    }
}

impl Watch {
    pub fn start(hwnd: HWND) -> Result<Self, &'static str> {
        let mut pid = 0;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if hwnd.0.is_null() || pid == 0 || tid == 0 || pid == std::process::id() {
            return Err(UNSUPPORTED);
        }
        WATCHED.store(hwnd.0 as usize, Ordering::Release);
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_DESTROY,
                None,
                Some(lifecycle),
                pid,
                tid,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.0.is_null() {
            return Err(UNVERIFIED);
        }
        Ok(Self(hook))
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub handle: usize,
    pub snap: WindowSnapshot,
    pub screen: MonitorInfo,
    pub name: String,
    class: String,
    pub sample: Sample,
}

impl Target {
    pub fn same_window(&self, other: &Self) -> bool {
        self.handle == other.handle
            && self.snap.identity == other.snap.identity
            && self.screen == other.screen
            && self.name == other.name
            && self.class == other.class
    }

    pub fn current(&self) -> Option<Self> {
        let now = inspect(HWND(self.handle as _)).ok()?;
        self.same_window(&now).then_some(now)
    }
}

pub fn capture(hwnd: HWND) -> Result<(Target, Comparison), &'static str> {
    if unsafe { GetForegroundWindow() } != hwnd {
        return Err(CHANGED);
    }
    let first = inspect(hwnd)?;
    sleep(Duration::from_millis(160));
    let last = inspect(hwnd)?;
    if first != last || unsafe { GetForegroundWindow() } != hwnd {
        return Err(CHANGED);
    }
    let preview = compare(first.sample, last.sample).ok_or(CHANGED)?;
    Ok((first, preview))
}

fn inspect(hwnd: HWND) -> Result<Target, &'static str> {
    if LOST.load(Ordering::Acquire) || hwnd.0 as usize != WATCHED.load(Ordering::Acquire) {
        return Err(CHANGED);
    }
    let mut class = [0u16; 257];
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let class = unsafe {
        let tid = GetWindowThreadProcessId(hwnd, None);
        let n = GetClassNameW(hwnd, &mut class);
        if tid == 0
            || n <= 0
            || n >= 256
            || !IsWindowEnabled(hwnd).as_bool()
            || IsHungAppWindow(hwnd).as_bool()
            || GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 == 0
        {
            return Err(UNSUPPORTED);
        }
        GetGUIThreadInfo(tid, &mut gui).map_err(|_| UNVERIFIED)?;
        String::from_utf16(&class[..n as usize]).map_err(|_| UNVERIFIED)?
    };
    if class == "#32770"
        || (gui.flags.0
            & (GUI_INMOVESIZE | GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE).0)
            != 0
        || !gui.hwndCapture.0.is_null()
    {
        return Err(UNSUPPORTED);
    }
    let root = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(UNVERIFIED)?;
    let private = wm_store::read_preview_exclusions(&root)
        .map_err(|_| "无法核实适窗的隐私名单，本次跳过。")?;
    let snap = read_window_snapshot(hwnd).map_err(|_| UNVERIFIED)?;
    let WindowFrame::Current(frame) = snap.frame else {
        return Err(UNSUPPORTED);
    };
    if snap.state != WindowState::Normal
        || !snapshot_has_trusted_dwm_frame(&snap)
        || !permits_window_trial(&snap, &private)
    {
        return Err(UNSUPPORTED);
    }
    let ProcessNameQuery::Resolved {
        executable_name: name,
    } = query_window_process_name(hwnd, &snap.identity)
    else {
        return Err(UNVERIFIED);
    };
    let screen = snapshot_monitor_info(&snap).map_err(|_| UNVERIFIED)?;
    let dpi = screen
        .dpi
        .and_then(|d| u32::try_from(d).ok())
        .ok_or(UNVERIFIED)?;
    let sample = Sample {
        area: screen.work_area,
        frame: frame.visible,
        dpi,
    };
    if !super::comparison::inside(sample.area, sample.frame)
        && unsafe { GetSystemMetrics(SM_CMONITORS) } != 1
    {
        return Err("多屏下请选完整位于一块屏幕工作区内的窗口。");
    }
    if LOST.load(Ordering::Acquire) || read_window_snapshot(hwnd) != Ok(snap) {
        return Err(CHANGED);
    }
    Ok(Target {
        handle: hwnd.0 as usize,
        snap,
        screen,
        name,
        class,
        sample,
    })
}
