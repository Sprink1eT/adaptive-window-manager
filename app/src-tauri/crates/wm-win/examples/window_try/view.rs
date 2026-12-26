//! 只在自己的窗口绘制两个缩略图。预览数据随进程退出销毁。
use super::{
    comparison::Comparison,
    desktop::Target,
    trial::{ResultKind, Trial},
};
use std::sync::OnceLock;
use std::time::Instant;
use std::{
    cell::{Cell, RefCell},
    thread::{Builder, JoinHandle},
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};
use wm_core::frame_geometry::Rect;

static PREVIEW: OnceLock<Comparison> = OnceLock::new();
const INK: u32 = 0x193731;
const MUTED: u32 = 0x50645f;
const GREEN: u32 = 0x116953;

const ACTION: i32 = 100;
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Preview,
    Keep,
    Busy,
    Slow,
    Applied,
    Limited,
    UndoDeferred,
    Restored,
    Skipped,
    Incomplete,
    Negligible,
    Uncertain,
}
impl Phase {
    fn compact(self) -> bool {
        matches!(
            self,
            Self::Applied | Self::Limited | Self::UndoDeferred | Self::Restored
        )
    }
    fn label(self) -> &'static str {
        match self {
            Self::Preview => "应用建议",
            Self::Applied | Self::Limited => "撤销本次",
            Self::UndoDeferred => "重新核对并撤销",
            Self::Busy => "正在核对…",
            _ => "关闭",
        }
    }
    fn message(self) -> &'static str {
        match self {
            Self::Preview => "只比较外框，未检查内容。点右侧按钮才会调整，关闭前可撤销。",
            Self::Keep => "只比较了外框，未检查内容。本次建议保持原样。",
            Self::Busy => "正在核对窗口，请稍候。",
            Self::UndoDeferred => "窗口状态已变化，未撤销。状态恢复后可再试。",
            Self::Slow => "应用响应较慢，结果尚未确认。可以等待或退出。",
            Self::Applied => "已调整。关闭后将保留当前布局。",
            Self::Limited => "应用限制了调整幅度。可撤销这次变化。",
            Self::Restored => "已恢复原来的大小和位置。",
            Self::Incomplete => "未能完全恢复，已停止。可参照左图手动恢复。",
            Self::Skipped => "窗口已变化或未响应，本次未调整。请重新预览。",
            Self::Negligible => "与原窗口的差异在 2 像素以内，已停止调整。",
            Self::Uncertain => "无法确认结果，已停止。原外框见左图，请先核对窗口。",
        }
    }
}

type Job = JoinHandle<(Trial, ResultKind)>;
thread_local! {
    static SESSION: RefCell<Option<Trial>> = const { RefCell::new(None) };
    static WORK: RefCell<Option<Job>> = const { RefCell::new(None) };
    static PHASE: Cell<Phase> = const { Cell::new(Phase::Preview) };
    static STARTED: Cell<Option<Instant>> = const { Cell::new(None) };
    static SMALL: Cell<bool> = const { Cell::new(false) };
}
pub fn show(target: Target, data: Comparison) -> Result<(), ()> {
    let area = data.sample.area;
    let scaled = |n| n * data.sample.dpi as i32 / 96;
    let width = scaled(940).min(area.width);
    let height = scaled(540).min(area.height);
    let title = HSTRING::from(format!("适窗   /   {}   ·   单窗试用", target.name));
    if !data.actionable() {
        PHASE.set(Phase::Keep);
    }
    SESSION.replace(Some(Trial::new(target)));
    PREVIEW.set(data).map_err(|_| ())?;
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).map_err(|_| ())?.0);
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(|_| ())?,
            lpszClassName: w!("AdaptiveWM.WindowTry"),
            style: CS_HREDRAW | CS_VREDRAW,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(());
        }
        let own_window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            &title,
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
            None,
            None,
            instance,
            None,
        )
        .map_err(|_| ())?;
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            &HSTRING::from(PHASE.get().label()),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            0,
            0,
            1,
            1,
            own_window,
            HMENU(ACTION as usize as _),
            instance,
            None,
        )
        .map_err(|_| ())?;
        layout_button(own_window);
        let _ = ShowWindow(own_window, SW_SHOWNORMAL);
        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                -1 => return Err(()),
                0 => return Ok(()),
                _ => {
                    if IsDialogMessageW(own_window, &msg).as_bool() {
                        continue;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

unsafe fn layout_button(hwnd: HWND) {
    let Ok(button) = GetDlgItem(hwnd, ACTION) else {
        return;
    };
    let mut bounds = RECT::default();
    if GetClientRect(hwnd, &mut bounds).is_err() {
        return;
    }
    let Some(c) = canvas(HDC::default(), bounds) else {
        return;
    };
    let r = if SMALL.get() {
        c.rect(442, 15, 158, 42)
    } else {
        c.rect(690, 419, 190, 43)
    };
    let _ = MoveWindow(
        button,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        true,
    );
}

unsafe fn panel_area(hwnd: HWND) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let screen = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if !GetMonitorInfoW(screen, &mut info).as_bool() {
        return None;
    }
    let r = info.rcWork;
    Some(Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    })
}

unsafe fn update(hwnd: HWND, phase: Phase) {
    PHASE.set(phase);
    // 只缩小适窗自己的预览面板，让出视线。这里不触碰目标应用。
    if phase != Phase::Busy && phase.compact() != SMALL.get() {
        if let Some(area) = panel_area(hwnd) {
            let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96);
            let scaled = |n| n * dpi as i32 / 96;
            let width = scaled(if phase.compact() { 640 } else { 940 }).min(area.width);
            let height = scaled(if phase.compact() { 124 } else { 540 }).min(area.height);
            SMALL.set(phase.compact());
            if MoveWindow(
                hwnd,
                area.x + (area.width - width) / 2,
                area.y + (area.height - height) / if phase.compact() { 1 } else { 2 },
                width,
                height,
                true,
            )
            .is_err()
            {
                SMALL.set(!phase.compact());
            }
        }
    }
    if let Ok(button) = GetDlgItem(hwnd, ACTION) {
        let _ = SetWindowTextW(button, &HSTRING::from(phase.label()));
        let _ = EnableWindow(button, phase != Phase::Busy);
        layout_button(hwnd);
    }
    let _ = InvalidateRect(hwnd, None, false);
}

// 持续处理消息，避免目标应用响应慢时卡住适窗或丢掉窗口销毁通知。
unsafe fn act(hwnd: HWND) {
    if GetForegroundWindow() != hwnd || PHASE.get() == Phase::Busy {
        return;
    }
    if !matches!(
        PHASE.get(),
        Phase::Preview | Phase::Applied | Phase::Limited | Phase::UndoDeferred
    ) {
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        return;
    }
    let Some(data) = PREVIEW.get() else {
        return;
    };
    let Some(mut trial) = SESSION.with_borrow(Clone::clone) else {
        return;
    };
    let foreground = hwnd.0 as usize;
    if SetTimer(hwnd, 1, 60, None) == 0 {
        return;
    }
    let previous = PHASE.get();
    STARTED.set(Some(Instant::now()));
    update(hwnd, Phase::Busy);
    match Builder::new().spawn(move || {
        let result = trial.perform(data, foreground);
        (trial, result)
    }) {
        Ok(job) => {
            WORK.replace(Some(job));
        }
        Err(_) => {
            let _ = KillTimer(hwnd, 1);
            update(hwnd, previous);
            MessageBoxW(hwnd, w!("无法启动调整，本次没有改动。"), w!("适窗"), MB_OK);
        }
    }
}

unsafe fn finish(hwnd: HWND) {
    if !WORK.with_borrow(|slot| slot.as_ref().is_some_and(JoinHandle::is_finished)) {
        // 跨进程操作无法安全强停，继续接收结果，但允许用户知情退出。
        if PHASE.get() == Phase::Busy
            && STARTED
                .get()
                .is_some_and(|t| t.elapsed() >= super::trial::WAIT_LIMIT)
        {
            update(hwnd, Phase::Slow);
        }
        return;
    }
    let _ = KillTimer(hwnd, 1);
    let Some(job) = WORK.take() else {
        return;
    };
    let Ok((trial, result)) = job.join() else {
        update(hwnd, Phase::Uncertain);
        return;
    };
    let undoing = SESSION.with_borrow(|s| s.as_ref().is_some_and(|t| t.applied.is_some()));
    SESSION.replace(Some(trial));
    let phase = match result {
        ResultKind::Refused if undoing => Phase::UndoDeferred,
        ResultKind::Applied { .. } | ResultKind::Unchanged if undoing => Phase::Incomplete,
        ResultKind::Applied { exact: true } => Phase::Applied,
        ResultKind::Applied { exact: false } => Phase::Limited,
        ResultKind::Restored => Phase::Restored,
        ResultKind::Negligible => Phase::Negligible,
        ResultKind::Uncertain => Phase::Uncertain,
        _ => Phase::Skipped,
    };
    update(hwnd, phase);
}

unsafe extern "system" fn window_proc(hwnd: HWND, event: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match event {
        WM_COMMAND
            if w.0 == ACTION as usize
                && l.0 != 0
                && GetDlgItem(hwnd, ACTION).is_ok_and(|b| b.0 as isize == l.0) =>
        {
            act(hwnd);
            LRESULT(0)
        }
        WM_TIMER if w.0 == 1 => {
            finish(hwnd);
            LRESULT(0)
        }
        WM_SIZE => {
            layout_button(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            if PHASE.get() == Phase::Busy {
                return LRESULT(0);
            }
            if PHASE.get() == Phase::Slow
                && (MessageBoxW(
                    hwnd,
                    w!("窗口请求可能仍在处理。现在退出后无法核实结果或撤销。确定退出吗？"),
                    w!("适窗"),
                    MB_YESNO | MB_DEFBUTTON2,
                ) != IDYES
                    || PHASE.get() != Phase::Slow)
            {
                return LRESULT(0);
            }
            if matches!(
                PHASE.get(),
                Phase::Applied | Phase::Limited | Phase::UndoDeferred
            ) && MessageBoxW(
                hwnd,
                w!("关闭后将保留当前布局，不能再从这里撤销。确定关闭吗？"),
                w!("适窗"),
                MB_YESNO | MB_DEFBUTTON2,
            ) != IDYES
            {
                return LRESULT(0);
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut bounds = RECT::default();
            if !dc.0.is_null() && GetClientRect(hwnd, &mut bounds).is_ok() {
                if let Some(data) = PREVIEW.get() {
                    draw(dc, bounds, data);
                }
            }
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, event, w, l),
    }
}

fn rgb(value: u32) -> COLORREF {
    COLORREF(value.swap_bytes() >> 8)
}

fn block(dc: HDC, rect: RECT, color: u32, radius: i32) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    unsafe {
        let brush = CreateSolidBrush(rgb(color));
        if brush.0.is_null() {
            return;
        }
        if radius == 0 {
            FillRect(dc, &rect, brush);
        } else {
            let region =
                CreateRoundRectRgn(rect.left, rect.top, rect.right, rect.bottom, radius, radius);
            if !region.0.is_null() {
                let _ = FillRgn(dc, region, brush);
                let _ = DeleteObject(region);
            }
        }
        let _ = DeleteObject(brush);
    }
}

// 绘制坐标以 920 × 490 设计区域为基准，窗口与工作区则按实测比例映射。
struct Canvas {
    dc: HDC,
    scale: f64,
    x: i32,
    y: i32,
}

impl Canvas {
    fn px(&self, n: i32) -> i32 {
        (f64::from(n) * self.scale).round() as i32
    }
    fn rect(&self, x: i32, y: i32, width: i32, height: i32) -> RECT {
        RECT {
            left: self.x + self.px(x),
            top: self.y + self.px(y),
            right: self.x + self.px(x + width),
            bottom: self.y + self.px(y + height),
        }
    }

    fn label(&self, mut rect: RECT, text: &str, size: i32, color: u32) {
        let mut chars: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let font = CreateFontW(
                -self.px(size),
                0,
                0,
                0,
                if size >= 18 { 600 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET.0.into(),
                0,
                0,
                CLEARTYPE_QUALITY.0.into(),
                0,
                w!("Microsoft YaHei UI"),
            );
            if font.0.is_null() {
                return;
            }
            let old = SelectObject(self.dc, font);
            SetTextColor(self.dc, rgb(color));
            DrawTextW(
                self.dc,
                &mut chars,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(self.dc, old);
            let _ = DeleteObject(font);
        }
    }

    fn panel(&self, data: &Comparison, x: i32, frame: Rect, title: &str, accent: u32) {
        self.label(self.rect(x, 88, 414, 34), title, 18, accent);
        let space = self.rect(x, 128, 414, 232);
        block(self.dc, space, 0xeaf0ed, self.px(15));
        let (left, top, right, bottom) = data.bounds();
        let ratio = ((f64::from(space.right - space.left) - 2.0) / (right - left))
            .min((f64::from(space.bottom - space.top) - 2.0) / (bottom - top));
        let project = |r: Rect| {
            let ox = f64::from(space.left + space.right) / 2.0
                + (f64::from(r.x) - (left + right) / 2.0) * ratio;
            let oy = f64::from(space.top + space.bottom) / 2.0
                + (f64::from(r.y) - (top + bottom) / 2.0) * ratio;
            RECT {
                left: ox.round() as i32,
                top: oy.round() as i32,
                right: (ox + f64::from(r.width) * ratio).round() as i32,
                bottom: (oy + f64::from(r.height) * ratio).round() as i32,
            }
        };
        let desktop = project(data.sample.area);
        block(self.dc, desktop, 0xd1e3dd, self.px(10));
        let window = project(frame);
        block(self.dc, window, accent, self.px(9));
        let border = self.px(2).max(1);
        // 只标示外框和标题栏，不画无法核实的侧栏或内容。
        let inner = RECT {
            left: window.left + border,
            top: window.top + self.px(12),
            right: window.right - border,
            bottom: window.bottom - border,
        };
        block(self.dc, inner, 0xffffff, self.px(5));
        self.label(self.rect(x, 365, 414, 36), &data.dimensions(frame), 15, INK);
    }
}

fn canvas(dc: HDC, bounds: RECT) -> Option<Canvas> {
    let (width, height) = if SMALL.get() {
        (620., 72.)
    } else {
        (920., 490.)
    };
    let scale = (f64::from(bounds.right) / width).min(f64::from(bounds.bottom) / height);
    (scale > 0.).then_some(Canvas {
        dc,
        scale,
        x: (bounds.right - (width * scale) as i32) / 2,
        y: (bounds.bottom - (height * scale) as i32) / 2,
    })
}

fn draw(dc: HDC, bounds: RECT, data: &Comparison) {
    let Some(c) = canvas(dc, bounds) else {
        return;
    };
    block(dc, bounds, 0xfafcfb, 0);
    unsafe {
        SetBkMode(dc, TRANSPARENT);
    }
    let phase = PHASE.get();
    if SMALL.get() {
        c.label(c.rect(15, 0, 417, 72), phase.message(), 16, GREEN);
        return;
    }
    let area = data.sample.area;
    let title = if matches!(
        phase,
        Phase::Uncertain | Phase::Negligible | Phase::Skipped | Phase::Incomplete
    ) {
        "本次试用已结束"
    } else if data.actionable() {
        data.headline
    } else {
        "建议保持原样"
    };
    c.label(c.rect(32, 15, 856, 45), title, 26, INK);
    c.label(
        c.rect(32, 57, 856, 28),
        &format!(
            "工作区 {} × {} px     /     缩放 {}%     /     仅在本机比较窗口外框",
            area.width,
            area.height,
            (data.sample.dpi * 100 + 48) / 96
        ),
        15,
        MUTED,
    );
    c.panel(data, 32, data.sample.frame, "原来的窗口", 0x516984);
    if data.actionable() {
        c.panel(data, 474, data.suggested, "适窗的视觉参考", GREEN);
    } else {
        c.panel(data, 474, data.sample.frame, "建议保持原样", GREEN);
    }
    block(dc, c.rect(32, 414, 856, 53), 0xe4f3ec, c.px(14));
    c.label(c.rect(48, 414, 630, 53), phase.message(), 16, GREEN);
}
