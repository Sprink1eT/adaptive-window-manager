//! 控件只创建一次。换屏时复用原 HWND、选择、输入草稿和滚动位置。
mod controls;
use super::*;
use crate::smart_tray::keys::ACTIONS;
use windows::{
    core::PCWSTR,
    Win32::UI::HiDpi::{
        AdjustWindowRectExForDpi, GetDpiForMonitor, GetDpiForSystem, GetDpiForWindow,
        MDT_EFFECTIVE_DPI,
    },
};

pub(super) const ROW: i32 = 40;
pub(super) const SIDE: i32 = 172;
const WIDTH: i32 = 748 + SIDE;
const HEIGHT: i32 = 624;
const FAILED: &str = "无法打开智能适配面板。";

#[derive(Clone, Copy)]
pub(super) struct View {
    pub scale: f64,
    pub cut: i32,
    pub editing: bool,
    pub section: i32,
}

thread_local! {
    static REFIT:Cell<bool>=const{Cell::new(false)};
    static VIEW:Cell<View>=const{Cell::new(View{scale:1.,cut:0,editing:false,section:HOME})};
    static FONTS:Cell<[HFONT;4]>=const{Cell::new([HFONT(std::ptr::null_mut());4])};
}

pub(super) fn view() -> View {
    VIEW.get()
}

pub(super) fn fonts() -> [HFONT; 4] {
    FONTS.get()
}

impl View {
    pub fn px(self, n: i32) -> i32 {
        (self.scale * n as f64).round() as i32
    }

    pub fn bounds(self, [x, y, w, h]: [i32; 4]) -> [i32; 4] {
        let r = |v| self.px(v);
        [r(x), r(y), r(x + w) - r(x), r(y + h) - r(y)]
    }

    // 工作区偏小时先少放一两行，尽量按系统字号显示，最后才整体缩小。
    fn fit(width: i32, height: i32, dpi: u32) -> Self {
        let max = (dpi as f64 / 96.).min(width as f64 / WIDTH as f64);
        let cut = [0, ROW, 2 * ROW]
            .into_iter()
            .find(|c| max * (HEIGHT - c) as f64 <= height as f64)
            .unwrap_or(2 * ROW);
        Self {
            scale: max.min(height as f64 / (HEIGHT - cut) as f64),
            cut,
            ..view()
        }
    }

    pub fn page(self) -> i32 {
        if self.editing {
            key_page::OPEN
        } else {
            self.section
        }
    }

    pub fn content(self, [x, y, w, h]: [i32; 4]) -> [i32; 4] {
        self.bounds([SIDE + x, y, w, h])
    }

    pub fn shows(self, id: i32, empty: bool) -> bool {
        match id {
            BRAND | TOGGLE | BADGE | TRAY | EXIT | HOME | APPS | groups::PAGE | key_page::OPEN => {
                true
            }
            300..=317 => self.editing,
            _ if self.editing => false,
            17..=21 | groups::SWITCH => self.section == groups::PAGE,
            _ if self.section == groups::PAGE => id == 1,
            1 | STATUS | 5 | RECENT_APP | RECENT_RESULT | COMPARISON | key_page::SUMMARY => true,
            EXCEPTIONS => self.section == HOME && BROAD.get() && ACTIVE.get(),
            HEADLINE | INTRO | ALL => self.section == HOME,
            EMPTY | GUIDE => self.section == APPS && empty,
            LIST | ITEM | REMOVE | USE_TRIAL | TRIAL_HINT | SELECTED_APP => {
                self.section == APPS && !empty
            }
            _ => self.section == APPS,
        }
    }

    // 内容只有一层白底。页内改用留白和分隔线，不给每个设置套一层容器。
    pub fn dividers(self) -> [Option<i32>; 3] {
        let d = self.cut;
        match self.page() {
            key_page::OPEN => [Some(220 - d / 4), Some(536 - d * 3 / 4), None],
            groups::PAGE => [None, Some(416 - d), None],
            _ => [
                (self.section == APPS).then_some(338 - d),
                Some(416 - d),
                Some(548 - d),
            ],
        }
    }

    pub fn illustration(self) -> [i32; 4] {
        self.content([368, 108, 348, 288 - self.cut])
    }

    pub fn field(self, i: i32) -> [i32; 4] {
        [204, 278 - self.cut / 4 + i * (58 - self.cut / 8), 512, 40]
    }

    fn edit(self, i: i32) -> [i32; 4] {
        let [x, y, w, _] = self.field(i);
        [x + 14, y + 10, w - 28, 23]
    }

    fn padding(self, x: i32, y: i32) -> Option<i32> {
        if !self.editing {
            return None;
        }
        let contains = |[l, t, w, h]: [i32; 4]| (l..l + w).contains(&x) && (t..t + h).contains(&y);
        key_page::FIELDS
            .into_iter()
            .enumerate()
            .find_map(|(i, id)| {
                let i = i as i32;
                (contains(self.content(self.field(i))) && !contains(self.content(self.edit(i))))
                    .then_some(id)
            })
    }

    pub fn empty_center(self) -> i32 {
        202 - self.cut / 2
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Label,
    Paragraph,
    Centered,
    List,
    Button,
    Check,
    Edit,
}

impl Kind {
    fn native(self) -> (PCWSTR, WINDOW_STYLE) {
        // SS_NOPREFIX 保留程序名中的 &。单行用 SS_CENTERIMAGE 和 SS_ENDELLIPSIS。
        match self {
            Self::Label => (w!("STATIC"), WINDOW_STYLE(0x4280)),
            Self::Centered => (w!("STATIC"), WINDOW_STYLE(0x4281)),
            Self::Paragraph => (w!("STATIC"), WINDOW_STYLE(0x80)),
            Self::Button => (w!("BUTTON"), WS_TABSTOP),
            Self::Check => (
                w!("BUTTON"),
                WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            ),
            Self::Edit => (w!("EDIT"), WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32)),
            Self::List => (
                w!("LISTBOX"),
                WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE((LBS_NOINTEGRALHEIGHT | LBS_NOTIFY) as u32),
            ),
        }
    }
}

unsafe fn set_fonts(v: View) -> [HFONT; 4] {
    let new = [(14, 400), (24, 600), (16, 600), (13, 400)].map(|(size, weight)| {
        CreateFontW(
            -v.px(size),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0.into(),
            0,
            0,
            CLEARTYPE_QUALITY.0.into(),
            0,
            w!("Microsoft YaHei UI"),
        )
    });
    FONTS.replace(new)
}

unsafe fn delete(fonts: [HFONT; 4]) {
    for font in fonts {
        if !font.is_invalid() {
            let _ = DeleteObject(font);
        }
    }
}

pub(super) unsafe fn release() {
    delete(FONTS.take());
}

unsafe fn place(hwnd: HWND, new: Option<HINSTANCE>) -> Result<(), &'static str> {
    let v = view();
    let old = set_fonts(v);
    let [body, title, lead, small] = fonts();
    let mut failed = false;
    v.controls(|kind, id, label, bounds| {
        let [x, y, w, mut h] = v.bounds(bounds);
        if id == LIST {
            h = v.px(ROW) * (3 - v.cut / ROW);
        }
        let ctrl = if let Some(instance) = new {
            let (class, style) = kind.native();
            let Ok(child) = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(label),
                WS_CHILD | style,
                x,
                y,
                w,
                h,
                hwnd,
                HMENU(id as usize as _),
                instance,
                None,
            ) else {
                failed = true;
                return;
            };
            if (matches!(kind, Kind::Button | Kind::Check | Kind::Edit | Kind::List)
                || paint::outer(id))
                && !paint::hook(child)
            {
                failed = true;
            }
            child
        } else if let Ok(child) = GetDlgItem(hwnd, id) {
            let _ = SetWindowPos(child, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
            child
        } else {
            return;
        };
        let face = match id {
            1 | 300 => title,
            3 | 20 | groups::STATUS_ID | EMPTY | 306 | 307 | RECENT_RESULT | BRAND => lead,
            HEADLINE => title,
            COMPARISON | key_page::SUMMARY | TRIAL_HINT | SCOPE | GUIDE | COUNT | 305 => small,
            _ => body,
        };
        SendMessageW(ctrl, WM_SETFONT, WPARAM(face.0 as usize), LPARAM(0));
        if id == LIST {
            SendMessageW(
                ctrl,
                LB_SETITEMHEIGHT,
                WPARAM(0),
                LPARAM(v.px(ROW) as isize),
            );
        }
    });
    delete(old);
    if failed {
        Err(FAILED)
    } else {
        Ok(())
    }
}

fn style() -> WINDOW_STYLE {
    WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN
}

unsafe fn frame(target: Option<(u32, RECT)>) -> Result<(View, [i32; 4]), &'static str> {
    let (window_dpi, suggested) = target.unzip();
    let monitor = MonitorFromRect(&suggested.unwrap_or_default(), MONITOR_DEFAULTTOPRIMARY);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return Err(FAILED);
    }
    // 非客户区和内容必须采用同一个目标屏幕的缩放，系统登录值可能已经过时。
    let dpi = input::dpi(
        window_dpi,
        || {
            let (mut x, mut y) = (0, 0);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).ok()?;
            Some((x, y))
        },
        || GetDpiForSystem(),
    );
    let area = info.rcWork;
    let mut edge = RECT::default();
    AdjustWindowRectExForDpi(&mut edge, style(), false, WINDOW_EX_STYLE::default(), dpi)
        .map_err(|_| FAILED)?;
    let (dw, dh) = (edge.right - edge.left, edge.bottom - edge.top);
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let v = View::fit(width - dw - 16, height - dh - 16, dpi);
    if v.scale < 0.5 {
        return Err("屏幕工作区过小。");
    }
    let (w, h) = (v.px(WIDTH) + dw, v.px(HEIGHT - v.cut) + dh);
    let (x, y) = match suggested {
        None => (area.left + (width - w) / 2, area.top + (height - h) / 2),
        Some(r) => (
            r.left.clamp(area.left, area.right - w),
            r.top.clamp(area.top, area.bottom - h),
        ),
    };
    Ok((v, [x, y, w, h]))
}

pub(super) unsafe fn create(
    instance: HINSTANCE,
    class: PCWSTR,
    profile: TrayProfile,
) -> Result<HWND, &'static str> {
    let (v, [x, y, w, h]) = frame(None)?;
    VIEW.set(v);
    paint::theme();
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        class,
        &HSTRING::from(profile.title("适窗   ·   智能适配")),
        style(),
        x,
        y,
        w,
        h,
        None,
        None,
        instance,
        None,
    )
    .map_err(|_| FAILED)?;
    paint::backdrop(hwnd);
    if let Err(reason) = place(hwnd, Some(instance)) {
        // 尚未交给消息循环，先销毁引用新字体的控件，字体由会话守卫释放。
        let _ = DestroyWindow(hwnd);
        return Err(reason);
    }
    Ok(hwnd)
}

pub(super) unsafe fn focus_field(hwnd: HWND, point: LPARAM) {
    if let Some(id) = view().padding(point.0 as i16 as i32, (point.0 >> 16) as i16 as i32) {
        if let Ok(edit) = GetDlgItem(hwnd, id) {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(edit);
        }
    }
}

pub(super) unsafe fn resize(hwnd: HWND, dpi: u32, rect: RECT) {
    if IsIconic(hwnd).as_bool() {
        REFIT.set(true);
        return;
    }
    if let Ok((v, [x, y, w, h])) = frame(Some((dpi, rect))) {
        VIEW.set(v);
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
        let _ = place(hwnd, None);
        redraw(hwnd);
    }
}

pub(super) unsafe fn settings(hwnd: HWND, event: u32, w: WPARAM) {
    paint::theme();
    let theme_changed = matches!(
        event,
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE
    );
    if theme_changed {
        paint::backdrop(hwnd);
    }
    if event == WM_DISPLAYCHANGE || (event == WM_SETTINGCHANGE && w.0 == SPI_SETWORKAREA.0 as usize)
    {
        REFIT.set(true);
        if !IsIconic(hwnd).as_bool() {
            restored(hwnd);
            if !theme_changed {
                return;
            }
        }
    }
    if theme_changed {
        // 原生 EDIT 的背景和非客户区也要刷新，包括同时调整工作区的设置消息。
        let _ = RedrawWindow(
            hwnd,
            None,
            None,
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE | RDW_FRAME,
        );
    } else {
        redraw(hwnd);
    }
}

// 最小化时的矩形可能在屏幕外，恢复后再取实际工作区。先消费标记，避免 SetWindowPos 的 WM_SIZE 重入。
pub(super) unsafe fn restored(hwnd: HWND) {
    if REFIT.replace(false) {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_ok() {
            resize(hwnd, GetDpiForWindow(hwnd), r);
        }
    }
}

unsafe fn redraw(hwnd: HWND) {
    let _ = RedrawWindow(hwnd, None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
}

pub(in crate::smart_tray) fn section() -> i32 {
    view().section
}

pub(in crate::smart_tray) unsafe fn badge(hwnd: HWND) {
    let all = BROAD.get();
    let current = mode();
    let saved = ROWS.with_borrow(|rows| rows.iter().any(|r| r.enabled));
    let state = match current {
        _ if !key_page::available() => "快捷键未就绪",
        Mode::Paused => "已暂停",
        Mode::Global => "智能适配中",
        Mode::Listed => "仅应用列表",
        Mode::Manual | Mode::Disabled => "仅手动试调",
    };
    text(hwnd, BADGE, state);
    text(
        hwnd,
        ALL,
        if !all {
            "开启智能适配…"
        } else if saved {
            "仅用应用列表"
        } else {
            "关闭智能适配"
        },
    );
    let (headline, caption) = match current {
        Mode::Paused if REMEMBERED.get() => (
            "智能适配已暂停",
            "重启适窗后仍暂停。确认恢复后才会处理新窗口。",
        ),
        Mode::Paused if !all => (
            "应用列表已暂停",
            "可在侧栏恢复列表适配。\r\n开启全局适配也会恢复已启用的应用。",
        ),
        Mode::Paused => ("智能适配已暂停", "恢复后，只会处理新打开的窗口。"),
        Mode::Global if REMEMBERED.get() => (
            "正在照看新窗口",
            "重启适窗后继续。暂停状态也会保留。\r\n始终跳过的应用不受影响。",
        ),
        Mode::Global => (
            "正在照看新窗口",
            "本次运行有效，随时可暂停或撤销。\r\n已添加的应用优先按单独授权处理。",
        ),
        Mode::Listed => (
            "仅适配列表中的应用",
            "开启后，适窗也会判断其他新窗口。\r\n已停用的应用仍会跳过。",
        ),
        Mode::Manual | Mode::Disabled => (
            "自动调整新窗口",
            "只在有把握时调整，已打开的窗口不动。\r\n仅本次运行有效，随时可暂停或撤销。",
        ),
    };
    text(hwnd, HEADLINE, headline);
    text(hwnd, INTRO, caption);
}

pub(super) unsafe fn show_rows(hwnd: HWND) {
    let count = ROWS.with_borrow(Vec::len);
    text(hwnd, COUNT, &format!("共 {count} 款"));
    text(
        hwnd,
        1,
        if section() == groups::PAGE {
            "窗口编组"
        } else if section() == APPS {
            "应用管理"
        } else {
            "智能适配"
        },
    );
    let v = view();
    v.controls(|_, id, _, _| {
        if let Ok(ctrl) = GetDlgItem(hwnd, id) {
            let on = v.shows(id, count == 0);
            if (GetWindowLongW(ctrl, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0) != on {
                let _ = ShowWindow(ctrl, if on { SW_SHOW } else { SW_HIDE });
            }
        }
    });
    badge(hwnd);
    redraw(hwnd);
}

pub(super) fn intro() -> &'static str {
    if section() == APPS {
        "只需为有特殊要求的应用单独设置。"
    } else {
        "目前仅手动试调。开启智能适配后，适窗才会自动判断新窗口。"
    }
}

pub(super) unsafe fn navigate(hwnd: HWND, section: i32) {
    // 切页只替换本面板的默认引导，保留试调、撤销与错误回执。
    let mut buffer = [0u16; 64];
    let n = GetDlgItemTextW(hwnd, STATUS, &mut buffer) as usize;
    let idle = buffer[..n].iter().copied().eq(intro().encode_utf16());

    VIEW.set(View {
        section,
        editing: false,
        ..view()
    });
    if idle {
        text(hwnd, STATUS, intro());
    }
    show_rows(hwnd);
}

pub(in crate::smart_tray) unsafe fn switch_page(hwnd: HWND, editing: bool) {
    VIEW.set(View { editing, ..view() });
    show_rows(hwnd);
}

#[cfg(test)]
mod tests;
