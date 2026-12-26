//! 临时诊断。目标来自本人选择的前台，仅在确认后对同一扇普通窗口询问一次。
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::*,
    },
};
use wm_core::{
    elevation::IntegrityLevel,
    frame_geometry::{outer_for_visible, Rect},
};
use wm_win::{
    elevation::self_process_privilege,
    process_privacy::PrivacyCheckVerdict,
    window_actions::check_snapshot_privacy,
    window_snapshot::{read_window_snapshot, WindowFrame},
};

// 直接使用主线的准入和建议代码。没有观察器、写入许可、撤销栈或授权文件。
#[allow(dead_code)]
#[path = "../../src/smart_tray/rules.rs"]
mod rules;
#[allow(dead_code)]
#[path = "../../src/smart_tray/target.rs"]
mod target;

const STALE: &str = "窗口、输入或显示状态发生了变化，本次不采用结果。";
const SKIP: &str = "无法核实普通主窗、权限或显示环境，本次跳过。";
const PRIVATE: &str = "隐私或保护窗口，已跳过。不展示尺寸，也不询问下限。";
const UNKNOWN: &str = "没有取得可核对的拖动下限，保持未知。";
const LIMIT: Duration = Duration::from_millis(250);

pub fn init() -> Result<(), &'static str> {
    wm_win::ensure_and_verify_pm_v2();
    let privilege = self_process_privilege().map_err(|_| SKIP)?;
    if !wm_win::current_thread_dpi_awareness().is_pm_v2()
        || privilege.integrity != IntegrityLevel::MEDIUM
        || privilege.ui_access
    {
        return Err("只在普通权限、按显示器识别缩放的环境中运行。");
    }
    Ok(())
}

fn input_tick() -> Result<u32, &'static str> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetLastInputInfo(&mut info) }
        .as_bool()
        .then_some(info.dwTime)
        .ok_or(STALE)
}

#[derive(PartialEq, Eq)]
pub struct Selection {
    target: target::Target,
    pub outer: Rect,
    pub visible: Rect,
    pub original: Rect,
    pub less: Rect,
}

fn sample(raw: usize) -> Result<Selection, &'static str> {
    if raw == 0 || target::foreground() != raw {
        return Err(STALE);
    }
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(SKIP)?;
    let hwnd = HWND(raw as _);
    let snap = read_window_snapshot(hwnd).map_err(|_| SKIP)?;
    match check_snapshot_privacy(&snap, &target::exclusions(&root)?) {
        PrivacyCheckVerdict::Allowed => (),
        PrivacyCheckVerdict::SkippedPrivacyApp => return Err(PRIVATE),
        _ => return Err(SKIP),
    }
    let mut affinity = 0;
    unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) }
        .map_err(|_| "无法核实窗口的显示保护状态，未展示尺寸、未询问下限。")?;
    if affinity != 0 {
        return Err(PRIVATE);
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    if style == 0 {
        return Err(SKIP);
    }
    if style & WS_CAPTION.0 != WS_CAPTION.0 {
        return Err("缺少标准标题栏样式，现有托盘会跳过。尚未询问尺寸下限。");
    }
    let target = target::current(raw, &root, true)?;
    if snap != target.snap || target::foreground() != raw {
        return Err(STALE);
    }
    let WindowFrame::Current(frame) = snap.frame else {
        return Err(SKIP);
    };
    let original = rules::suggest(&target.layout)?;
    let less = rules::suggest_trial(&target.layout, true)?;
    if target::foreground() != raw {
        return Err(STALE);
    }
    Ok(Selection {
        target,
        outer: frame.outer,
        visible: frame.visible,
        original,
        less,
    })
}

pub fn select() -> Result<Selection, &'static str> {
    stable(target::foreground())
}

pub(super) fn stable(raw: usize) -> Result<Selection, &'static str> {
    let tick = input_tick()?;
    let first = sample(raw)?;
    thread::sleep(Duration::from_millis(120));
    if first != sample(raw)? || tick != input_tick()? {
        return Err(STALE);
    }
    Ok(first)
}

pub struct Hints {
    pub baseline: [i32; 2],
    pub reply: [i32; 2],
    pub caution: [bool; 2],
}

impl Selection {
    pub fn name(&self) -> &str {
        &self.target.layout.name
    }
    pub fn dpi(&self) -> i32 {
        self.target.layout.dpi
    }

    fn metrics(&self) -> Result<MINMAXINFO, &'static str> {
        let hwnd = HWND(self.target.raw as _);
        let dpi = self.dpi() as u32;
        unsafe {
            let ctx = GetWindowDpiAwarenessContext(hwnd);
            if GetAwarenessFromDpiAwarenessContext(ctx) != DPI_AWARENESS_PER_MONITOR_AWARE
                || GetDpiForWindow(hwnd) != dpi
            {
                return Err("当前外框可读，但应用与屏幕的缩放口径无法核实，未询问下限。");
            }
        }
        let pair = |x, y| unsafe {
            POINT {
                x: GetSystemMetricsForDpi(x, dpi),
                y: GetSystemMetricsForDpi(y, dpi),
            }
        };
        let seed = MINMAXINFO {
            ptMinTrackSize: pair(SM_CXMINTRACK, SM_CYMINTRACK),
            ptMaxTrackSize: pair(SM_CXMAXTRACK, SM_CYMAXTRACK),
            ptMaxSize: pair(SM_CXMAXIMIZED, SM_CYMAXIMIZED),
            ..Default::default()
        };
        if [seed.ptMinTrackSize, seed.ptMaxTrackSize, seed.ptMaxSize]
            .iter()
            .any(|p| p.x <= 0 || p.y <= 0)
        {
            return Err(UNKNOWN);
        }
        Ok(seed)
    }

    // 单次、主动、会触发目标程序的消息处理。诊断入口不得由云端或托盘静默调用。
    pub fn ask_once(self) -> Result<Hints, &'static str> {
        if stable(self.target.raw)? != self {
            return Err(STALE);
        }
        let tick = input_tick()?;
        let WindowFrame::Current(frame) = self.target.snap.frame else {
            return Err(STALE);
        };
        let m = frame.margins;
        if [m.left, m.right, m.top, m.bottom].iter().any(|n| *n < 0) {
            return Err(UNKNOWN);
        }
        let seed = self.metrics()?;
        let mut data = seed;
        let mut result = usize::MAX;
        let hwnd = HWND(self.target.raw as _);
        if sample(self.target.raw)? != self
            || input_tick()? != tick
            || target::foreground() != self.target.raw
        {
            return Err(STALE);
        }
        let start = Instant::now();
        // 系统消息由 Windows 跨进程封送。超时只限制本端等待，不能撤回对方已收到的消息。
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETMINMAXINFO,
                WPARAM(0),
                LPARAM(std::ptr::addr_of_mut!(data) as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                LIMIT.as_millis() as u32,
                Some(&mut result),
            )
        };
        if sent.0 == 0 || start.elapsed() > LIMIT || result != 0 {
            return Err(UNKNOWN);
        }
        // 已发消息后不再透出“未询问”的前置提示。
        if sample(self.target.raw).as_ref() != Ok(&self)
            || self.metrics() != Ok(seed)
            || input_tick() != Ok(tick)
            || target::foreground() != self.target.raw
        {
            return Err("已询问一次，随后无法确认窗口状态仍一致，未采用回复。");
        }
        let a = seed.ptMinTrackSize;
        let b = data.ptMinTrackSize;
        // 只考虑高于系统默认、与当前外框不矛盾的轴。判断建议时先补回不可见边。
        if b.x < a.x
            || b.y < a.y
            || b.x > self.outer.width
            || b.y > self.outer.height
            || data.ptMaxTrackSize.x < b.x
            || data.ptMaxTrackSize.y < b.y
        {
            return Err("回报和系统范围或当前外框不一致，未采用。");
        }
        let below = |r| -> Result<bool, &'static str> {
            let outer = outer_for_visible(r, m).map_err(|_| UNKNOWN)?;
            Ok((b.x > a.x && outer.width < b.x) || (b.y > a.y && outer.height < b.y))
        };
        Ok(Hints {
            baseline: [a.x, a.y],
            reply: [b.x, b.y],
            caution: [below(self.original)?, below(self.less)?],
        })
    }
}
