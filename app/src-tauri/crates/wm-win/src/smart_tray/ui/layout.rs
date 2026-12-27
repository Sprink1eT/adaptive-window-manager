//! 控件只创建一次。换屏时复用原 HWND、选择、输入草稿和滚动位置。
use super::*;
use crate::smart_tray::keys::ACTIONS;
use windows::{
    core::PCWSTR,
    Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow},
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

    pub fn origin(self, id: i32) -> [i32; 2] {
        let mut origin = [0, 0];
        if id != 0 {
            self.controls(|_, ctrl, _, bounds| {
                if ctrl == id {
                    origin = [self.px(bounds[0]), self.px(bounds[1])];
                }
            });
        }
        origin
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
            BRAND | TOGGLE | BADGE | TRAY | EXIT | HOME | APPS | key_page::OPEN => true,
            300..=317 => self.editing,
            _ if self.editing => false,
            1 | STATUS | 5 | RECENT_APP | RECENT_RESULT | COMPARISON | key_page::SUMMARY => true,
            HEADLINE | INTRO | ALL => self.section == HOME,
            EMPTY | GUIDE => self.section == APPS && empty,
            LIST | ITEM | REMOVE | USE_TRIAL | TRIAL_HINT | SELECTED_APP => {
                self.section == APPS && !empty
            }
            _ => self.section == APPS,
        }
    }

    pub fn cards(self) -> [[i32; 4]; 3] {
        let d = self.cut;
        if self.editing {
            [
                [20, 82, 708, 140 - d / 4],
                [20, 234 - d / 4, 708, 230 - d / 2],
                [20, 476 - d * 3 / 4, 708, 68],
            ]
        } else if self.section == HOME {
            [[20, 94, 708, 340 - d], [0; 4], [20, 446 - d, 708, 118]]
        } else {
            [
                [20, 94, 708, 256 - d],
                [20, 362 - d, 708, 72],
                [20, 446 - d, 708, 118],
            ]
        }
    }

    pub fn field(self, i: i32) -> [i32; 4] {
        [204, 278 - self.cut / 4 + i * (58 - self.cut / 8), 504, 40]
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
        201 - self.cut / 2
    }

    fn controls(self, mut visit: impl FnMut(Kind, i32, &str, [i32; 4])) {
        use key_page as key;
        use Kind::*;
        let d = self.cut;
        let center = self.empty_center();
        visit(Label, BRAND, "适窗", [55, 12, 100, 44]);
        visit(Button, HOME, "智能适配", [10, 84, 152, 48]);
        visit(Button, APPS, "应用管理", [10, 135, 152, 48]);
        visit(Button, key::OPEN, "快捷键", [10, 186, 152, 48]);
        visit(Label, BADGE, "正在读取", [16, 422 - d, 140, 34]);
        visit(Button, TOGGLE, "暂停全部", [10, 463 - d, 152, 40]);
        visit(Button, TRAY, "收起到托盘", [10, 523 - d, 152, 40]);
        visit(Button, EXIT, "退出", [10, 566 - d, 152, 40]);

        let mut visit =
            |kind, id, label, [x, y, w, h]: [i32; 4]| visit(kind, id, label, [x + SIDE, y, w, h]);
        visit(Label, 1, "智能适配", [24, 14, 350, 40]);
        visit(Label, HEADLINE, "自动调整新窗口", [44, 346 - d, 444, 34]);
        visit(Paragraph, INTRO, "", [44, 383 - d, 450, 46]);
        visit(Button, ALL, "开启智能适配…", [508, 353 - d, 200, 54]);
        visit(Paragraph, STATUS, "正在读取应用列表…", [26, 56, 696, 38]);
        visit(Label, COUNT, "", [126, 104, 144, 40]);
        visit(Button, ADD, "添加应用…", [574, 104, 138, 40]);
        visit(Label, 3, "单独授权", [40, 104, 76, 40]);
        visit(List, LIST, "", [36, 150, 676, 120 - d]);
        visit(
            Centered,
            EMPTY,
            "还没有添加应用",
            [136, center + 19, 476, 30],
        );
        visit(
            Centered,
            GUIDE,
            "为常用应用单独确认尺寸后，适窗会优先遵守这项设置。",
            [60, center + 49, 628, 24],
        );
        visit(Button, USE_TRIAL, "用这次试调…", [36, 277 - d, 144, 38]);
        visit(Label, SELECTED_APP, "", [192, 277 - d, 312, 38]);
        visit(Button, ITEM, "停用所选", [516, 277 - d, 108, 38]);
        visit(Button, REMOVE, "移除", [632, 277 - d, 80, 38]);
        visit(Label, TRIAL_HINT, "", [40, 316 - d, 668, 24]);
        visit(Check, LESS_RESIZE, "试调时少改宽高", [32, 366 - d, 264, 36]);
        visit(
            Check,
            CHECK_MINIMUM,
            "缩小前向应用核对尺寸下限",
            [322, 366 - d, 390, 36],
        );
        visit(
            Label,
            SCOPE,
            "仅影响本次试调与单独授权。两项都选时，试调可重算。智能适配其他应用时，缩小前始终核对。",
            [40, 403 - d, 668, 24],
        );
        visit(Label, 5, "最近自动开窗", [68, 454 - d, 110, 30]);
        visit(Label, RECENT_APP, "", [186, 454 - d, 522, 30]);
        visit(Label, RECENT_RESULT, "", [40, 484 - d, 668, 26]);
        visit(Paragraph, COMPARISON, "", [40, 511 - d, 668, 46]);
        visit(Paragraph, key::SUMMARY, "", [24, 573 - d, 502, 40]);

        visit(Label, 300, "快捷键", [24, 14, 260, 40]);
        visit(Button, key::BACK, "返回", [566, 14, 162, 40]);
        visit(
            Label,
            301,
            "选择一套预设，或直接编辑组合名称。保存后立即生效。",
            [26, 55, 696, 24],
        );
        visit(Label, 306, "选择预设", [40, 91, 260, 32]);
        visit(
            Button,
            key::NUMBERS,
            "数字行    Ctrl + Alt + 7 / 8 / 9",
            [36, 126, 332, 80 - d / 4],
        );
        visit(
            Button,
            key::LETTERS,
            "字母区    Ctrl + Alt + Shift + J / K / L",
            [380, 126, 332, 80 - d / 4],
        );
        visit(Label, 307, "自定义组合", [40, 242 - d / 4, 260, 32]);
        for (i, id) in key::FIELDS.into_iter().enumerate() {
            let [_, y, _, h] = self.field(i as i32);
            visit(Label, 302 + i as i32, ACTIONS[i], [44, y, 150, h]);
            visit(Edit, id, "", self.edit(i as i32));
        }
        visit(
            Paragraph,
            305,
            concat!(
                "键入组合名称，如 Ctrl+Alt+7。至少用两个修饰键，数字取键盘上方一排。\r\n",
                "保存时检查全局占用。若与应用内快捷键或 AltGr 输入冲突，请换一套组合。"
            ),
            [40, 488 - d * 3 / 4, 668, 46],
        );
        visit(Paragraph, key::STATUS, "", [24, 561 - d * 3 / 4, 524, 42]);
        visit(
            Button,
            key::SAVE,
            "保存并启用",
            [562, 556 - d * 3 / 4, 166, 44],
        );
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
    let new = [(14, 400), (22, 600), (16, 600), (13, 400)].map(|(size, weight)| {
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
            3 | EMPTY | 306 | 307 | RECENT_RESULT | BRAND => lead,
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

unsafe fn frame(dpi: u32, suggested: Option<RECT>) -> Result<(View, [i32; 4]), &'static str> {
    let monitor = MonitorFromRect(&suggested.unwrap_or_default(), MONITOR_DEFAULTTOPRIMARY);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return Err(FAILED);
    }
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

pub(super) unsafe fn create(instance: HINSTANCE, class: PCWSTR) -> Result<HWND, &'static str> {
    let (v, [x, y, w, h]) = frame(GetDpiForSystem(), None)?;
    VIEW.set(v);
    paint::theme();
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        class,
        w!("适窗   ·   智能适配"),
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
    place(hwnd, Some(instance))?;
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
    if let Ok((v, [x, y, w, h])) = frame(dpi, Some(rect)) {
        VIEW.set(v);
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
        let _ = place(hwnd, None);
        redraw(hwnd);
    }
}

pub(super) unsafe fn settings(hwnd: HWND, event: u32, w: WPARAM) {
    paint::theme();
    if event == WM_DISPLAYCHANGE || (event == WM_SETTINGCHANGE && w.0 == SPI_SETWORKAREA.0 as usize)
    {
        REFIT.set(true);
        if !IsIconic(hwnd).as_bool() {
            restored(hwnd);
            return;
        }
    }
    redraw(hwnd);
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
    let active = ACTIVE.get();
    let saved = ROWS.with_borrow(|rows| rows.iter().any(|r| r.enabled));
    let state = if !key_page::available() {
        "快捷键未就绪"
    } else if !active && can_pause() {
        "已暂停"
    } else if all {
        "智能适配中"
    } else if saved {
        "仅应用列表"
    } else {
        "仅手动试调"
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
    let (headline, caption) = if all && !active {
        ("智能适配已暂停", "恢复后，只会处理新打开的窗口。")
    } else if all {
        (
            "正在照看新窗口",
            "本次运行有效。已添加的应用优先按单独授权处理。",
        )
    } else {
        (
            "自动调整新窗口",
            "一次同意，本次运行内自动调整合格新窗口的大小和位置。",
        )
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
        if section() == APPS {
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

pub(super) unsafe fn navigate(hwnd: HWND, section: i32) {
    VIEW.set(View {
        section,
        editing: false,
        ..view()
    });
    show_rows(hwnd);
}

pub(in crate::smart_tray) unsafe fn switch_page(hwnd: HWND, editing: bool) {
    VIEW.set(View { editing, ..view() });
    show_rows(hwnd);
}

#[cfg(test)]
mod tests;
