//! 控件只创建一次。换屏时复用原 HWND、选择、输入草稿和滚动位置。
use super::*;
use crate::smart_tray::keys::ACTIONS;
use windows::{
    core::PCWSTR,
    Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow},
};

pub(super) const ROW: i32 = 40;
const WIDTH: i32 = 748;
const HEIGHT: i32 = 624;
const FAILED: &str = "无法打开智能适配面板。";

#[derive(Clone, Copy)]
pub(super) struct View {
    pub scale: f64,
    pub cut: i32,
    pub editing: bool,
}

thread_local! {
    static REFIT:Cell<bool>=const{Cell::new(false)};
    static VIEW:Cell<View>=const{Cell::new(View{scale:1.,cut:0,editing:false})};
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

    pub fn offset(self, id: i32) -> (i32, i32) {
        let mut x = 0;
        if id != 0 {
            self.controls(|_, ctrl, _, bounds| {
                if ctrl == id {
                    x = bounds[0];
                }
            });
        }
        (self.px(x), self.px(WIDTH))
    }

    pub fn cards(self) -> [[i32; 4]; 3] {
        let d = self.cut;
        if self.editing {
            [
                [20, 82, 708, 140 - d / 4],
                [20, 234 - d / 4, 708, 230 - d / 2],
                [20, 476 - d * 3 / 4, 708, 68],
            ]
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
                (contains(self.bounds(self.field(i))) && !contains(self.bounds(self.edit(i))))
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
        visit(Label, 1, "新窗口智能适配", [56, 14, 170, 40]);
        visit(Label, BADGE, "正在读取", [232, 18, 128, 32]);
        visit(Button, TOGGLE, "暂停全部", [496, 14, 116, 40]);
        visit(Button, key::OPEN, "快捷键…", [616, 14, 112, 40]);
        visit(Paragraph, STATUS, "正在读取应用列表…", [26, 56, 696, 38]);
        visit(Label, COUNT, "", [126, 104, 144, 40]);
        visit(Button, ADD, "添加应用…", [574, 104, 138, 40]);
        visit(Label, 3, "应用管理", [40, 104, 76, 40]);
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
            "打开常用软件，点「添加应用」选择它。确认后只处理这款应用的新窗口。",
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
            "两项仅本次运行有效。试调和自动缩小都可核对下限。两项都选时，试调可按下限重算。",
            [40, 403 - d, 668, 24],
        );
        visit(Label, 5, "最近自动开窗", [68, 454 - d, 110, 30]);
        visit(Label, RECENT_APP, "", [186, 454 - d, 522, 30]);
        visit(Label, RECENT_RESULT, "", [40, 484 - d, 668, 26]);
        visit(Paragraph, COMPARISON, "", [40, 511 - d, 668, 46]);
        visit(Paragraph, key::SUMMARY, "", [24, 573 - d, 502, 40]);
        visit(Button, TRAY, "收起到托盘", [530, 574 - d, 122, 38]);
        visit(Button, EXIT, "退出", [656, 574 - d, 72, 38]);

        visit(Label, 300, "快捷键", [56, 14, 260, 40]);
        visit(Button, key::BACK, "返回应用管理", [566, 14, 162, 40]);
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
            3 | EMPTY | 306 | 307 | RECENT_RESULT => lead,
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

pub(in crate::smart_tray) unsafe fn badge(hwnd: HWND) {
    let state = ROWS.with_borrow(|rows| {
        let count = rows.iter().filter(|r| r.enabled).count();
        if !key_page::available() {
            "快捷键未就绪".into()
        } else if rows.is_empty() {
            "待添加".into()
        } else if !ACTIVE.get() {
            "已暂停".into()
        } else if count == 0 {
            "全部停用".into()
        } else {
            format!("{count} 款已启用")
        }
    });
    text(hwnd, BADGE, &state);
}

unsafe fn visible(hwnd: HWND, id: i32, on: bool) {
    if let Ok(ctrl) = GetDlgItem(hwnd, id) {
        let _ = ShowWindow(ctrl, if on { SW_SHOW } else { SW_HIDE });
    }
}

pub(super) unsafe fn show_rows(hwnd: HWND) {
    let count = ROWS.with_borrow(Vec::len);
    let empty = count == 0;
    text(hwnd, COUNT, &format!("共 {count} 款"));
    let main = !view().editing;
    for id in [EMPTY, GUIDE] {
        visible(hwnd, id, main && empty);
    }
    for id in [LIST, USE_TRIAL, ITEM, REMOVE, TRIAL_HINT, SELECTED_APP] {
        visible(hwnd, id, main && !empty);
    }
    badge(hwnd);
    redraw(hwnd);
}

pub(in crate::smart_tray) unsafe fn switch_page(hwnd: HWND, editing: bool) {
    VIEW.set(View { editing, ..view() });
    view().controls(|_, id, _, _| {
        if !matches!(
            id,
            EMPTY | GUIDE | LIST | USE_TRIAL | ITEM | REMOVE | TRIAL_HINT | SELECTED_APP
        ) {
            visible(hwnd, id, (id >= 300) == editing);
        }
    });
    show_rows(hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_key_page_padding_transfers_focus_to_its_own_editor() {
        let mut v = view();
        assert_eq!(v.padding(300, 341), None);
        v.editing = true;
        assert_eq!(v.padding(300, 341), Some(311));
        assert_eq!(v.padding(300, 350), None);
        assert_eq!(v.padding(300, 381), None);
        let v = View {
            scale: 1.25,
            cut: 80,
            ..v
        };
        for i in 0..3 {
            let [x, y, _, _] = v.bounds(v.field(i));
            assert_eq!(v.padding(x + 5, y + 8), Some(310 + i));
        }
    }

    #[test]
    fn controls_fit_both_pages_without_covering_their_neighbours() {
        // 可用客户区已扣除工作区边缘和标题栏。覆盖三种行数及非整数缩放。
        for (width, height, dpi) in [
            (1920, 989, 96),
            (1350, 650, 144),
            (780, 511, 120),
            (2540, 1288, 192),
            (1900, 992, 168),
            (1600, 890, 144),
            (1000, 600, 96),
        ] {
            let mut v = View::fit(width, height, dpi);
            let (w, h) = (v.px(WIDTH), v.px(HEIGHT - v.cut));
            assert!(w <= width && h <= height);
            for (editing, empty) in [(true, false), (false, false), (false, true)] {
                v.editing = editing;
                let mut seen = Vec::new();
                v.controls(|_, id, _, bounds| {
                    if editing != (id >= 300)
                        || (!empty && matches!(id, EMPTY | GUIDE))
                        || (empty
                            && matches!(
                                id,
                                LIST | ITEM | REMOVE | USE_TRIAL | TRIAL_HINT | SELECTED_APP
                            ))
                    {
                        return;
                    }
                    let [x, y, cw, ch] = v.bounds(bounds);
                    let ch = if id == LIST {
                        v.px(ROW) * (3 - v.cut / ROW)
                    } else {
                        ch
                    };
                    assert!(
                        x >= 0 && y >= 0 && x + cw <= w && y + ch <= h,
                        "{id} 超出客户区"
                    );
                    for &(other, left, top, right, bottom) in &seen {
                        assert!(
                            id != other
                                && (x >= right || y >= bottom || left >= x + cw || top >= y + ch),
                            "缩放 {dpi} 时，{id} 与 {other} 重叠"
                        );
                    }
                    seen.push((id, x, y, x + cw, y + ch));
                });
            }
        }
    }
}
