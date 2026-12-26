//! 快捷键页仅处理适窗自己的三个输入框，无键盘监听。预设先填入草稿，用户保存才切换。
use super::{
    keys::{self, Profile, Shortcuts, ACTIONS, PRESETS},
    rules,
    ui::text,
};
use std::{cell::RefCell, path::PathBuf};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::HWND,
        Graphics::Gdi::HFONT,
        UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
    },
};

const FIELDS: [i32; 3] = [310, 311, 312];
pub(super) const STATUS: i32 = 313;
const NUMBERS: i32 = 314;
const LETTERS: i32 = 315;
const SAVE: i32 = 316;
const BACK: i32 = 317;
const SUMMARY: i32 = 4;
pub const OPEN: i32 = 209;
thread_local! {
    static REG:RefCell<Option<Shortcuts>>=const{RefCell::new(None)};
}
fn active() -> Option<Profile> {
    REG.with_borrow(|s| s.as_ref()?.active())
}
pub fn available() -> bool {
    active().is_some()
}
pub fn action(id: i32, stamp: usize) -> Option<usize> {
    REG.with_borrow(|s| s.as_ref()?.action(id, stamp))
}
pub fn stop() {
    REG.take();
}
fn path() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("AdaptiveWM").join("tray-hotkeys-v1.json"))
        .ok_or_else(|| "无法找到本地快捷键设置目录。".into())
}
fn read() -> Result<Profile, String> {
    let path = path()?;
    if !path.try_exists().map_err(|_| "无法读取快捷键设置。")? {
        return keys::parse(PRESETS[0]);
    }
    let error = "无法读取快捷键设置，请重新选择预设并保存。";
    if path.metadata().map_err(|_| error)?.len() > 4096 {
        return Err(error.into());
    }
    let saved: [String; 3] =
        serde_json::from_slice(&std::fs::read(path).map_err(|_| error)?).map_err(|_| error)?;
    keys::parse(saved.each_ref().map(String::as_str))
}

unsafe fn draft(hwnd: HWND) -> Result<Profile, String> {
    let fields = FIELDS.map(|id| {
        let mut buf = [0; 80];
        let n = GetDlgItemTextW(hwnd, id, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n])
    });
    if fields.iter().any(|s| s.encode_utf16().count() >= 79) {
        return Err("快捷键输入太长。".into());
    }
    keys::parse(fields.each_ref().map(String::as_str))
}
unsafe fn fill(hwnd: HWND, profile: Profile) {
    for (id, label) in FIELDS.into_iter().zip(keys::names(profile)) {
        text(hwnd, id, &label);
    }
}
unsafe fn summary(hwnd: HWND) {
    if let Some(profile) = active() {
        let [fit, add, undo] = keys::names(profile);
        text(
            hwnd,
            SUMMARY,
            &format!("试调   {fit}      添加   {add}      撤销   {undo}"),
        );
    } else {
        text(
            hwnd,
            SUMMARY,
            "快捷键尚未生效。请打开「快捷键」更换设置，自动调整暂不可用。",
        );
    }
}
unsafe fn page(hwnd: HWND, editing: bool) {
    let visibility = |id, on| {
        if let Ok(ctrl) = GetDlgItem(hwnd, id) {
            let _ = ShowWindow(ctrl, if on { SW_SHOW } else { SW_HIDE });
        }
    };
    for id in (1..=super::ui::RECENT_RESULT).chain(201..=OPEN) {
        visibility(id, !editing);
    }
    visibility(super::ui::LESS_RESIZE, !editing);
    visibility(super::ui::CHECK_MINIMUM, !editing);
    for id in 300..=BACK {
        visibility(id, editing);
    }
    if let Ok(ctrl) = GetDlgItem(hwnd, if editing { FIELDS[0] } else { OPEN }) {
        let _ = SetFocus(ctrl);
    }
}
pub unsafe fn setup(
    hwnd: HWND,
    body: HFONT,
    heading: HFONT,
    child: impl Fn(PCWSTR, &str, i32, [i32; 4], WINDOW_STYLE, HFONT) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let button = |s: &str, id, b| child(w!("BUTTON"), s, id, b, WS_TABSTOP, body);
    let label = |s: &str, id, b| child(w!("STATIC"), s, id, b, WINDOW_STYLE(0x80), body);
    button("快捷键…", OPEN, [364, 20, 108, 36])?;
    child(
        w!("STATIC"),
        "快捷键",
        300,
        [26, 20, 290, 40],
        WINDOW_STYLE(0x80),
        heading,
    )?;
    button("返回应用管理", BACK, [458, 20, 154, 36])?;
    label(
        "选一套预设，或直接编辑下方的文字。保存后立即生效。",
        301,
        [28, 70, 580, 26],
    )?;
    button(
        "数字行    Ctrl + Alt + 7 / 8 / 9",
        NUMBERS,
        [28, 107, 278, 40],
    )?;
    button(
        "字母区    Ctrl + Alt + Shift + J / K / L",
        LETTERS,
        [316, 107, 296, 40],
    )?;
    for (i, id) in FIELDS.into_iter().enumerate() {
        let y = 168 + 46 * i as i32;
        label(ACTIONS[i], 302 + i as i32, [30, y + 5, 150, 27])?;
        child(
            w!("EDIT"),
            "",
            id,
            [170, y, 442, 33],
            WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            body,
        )?;
    }
    label("请键入组合名称，如 Ctrl+Alt+7。数字取键盘上方一排。\n可检查全局占用。与应用内部快捷键或 AltGr 输入冲突时，请换另一套。",305,[28,315,584,54])?;
    label("", STATUS, [28, 380, 584, 50])?;
    button("保存并启用", SAVE, [450, 432, 162, 38])?;
    let mut reg = Shortcuts::new(hwnd);
    let result = read().and_then(|p| {
        fill(hwnd, p);
        reg.apply(p, || Ok(()))
    });
    REG.replace(Some(reg));
    summary(hwnd);
    page(hwnd, result.is_err());
    if let Err(e) = result {
        text(hwnd, STATUS, &e);
    }
    Ok(())
}

pub unsafe fn command(hwnd: HWND, id: i32) {
    match id {
        OPEN => {
            if let Some(p) = active() {
                fill(hwnd, p);
                text(hwnd, STATUS, "当前已生效。返回应用管理会放弃未保存的更改。");
            }
            page(hwnd, true);
        }
        BACK => page(hwnd, false),
        NUMBERS | LETTERS => {
            if let Ok(p) = keys::parse(PRESETS[usize::from(id == LETTERS)]) {
                fill(hwnd, p);
                text(hwnd, STATUS, "已填入预设，点击「保存并启用」后切换。");
            }
        }
        SAVE => {
            let result = draft(hwnd).and_then(|p| {
                REG.with_borrow_mut(|r| {
                    r.as_mut().ok_or("快捷键尚未就绪。")?.apply(p, || {
                        let data =
                            serde_json::to_vec(&keys::names(p)).map_err(|_| "快捷键无法编码。")?;
                        rules::save_file(&path()?, &data)
                            .map_err(|_| "保存失败，请检查本机存储空间和权限。".into())
                    })
                })
            });
            summary(hwnd);
            match result {
                Ok(()) => {
                    page(hwnd, false);
                    text(
                        hwnd,
                        super::ui::STATUS,
                        "快捷键已保存。切换到普通窗口后即可试调，无需先添加应用。",
                    );
                }
                Err(e) => text(hwnd, STATUS, &e),
            }
        }
        _ => {}
    }
}
