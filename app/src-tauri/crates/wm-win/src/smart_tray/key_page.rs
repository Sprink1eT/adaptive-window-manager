//! 快捷键页仅处理适窗自己的三个输入框，无键盘监听。预设先填入草稿，用户保存才切换。
use super::{
    keys::{self, Profile, Shortcuts, PRESETS},
    rules,
    ui::text,
    TrayProfile,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::InvalidateRect,
    UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
};

pub(super) const FIELDS: [i32; 3] = [310, 311, 312];
pub(super) const STATUS: i32 = 313;
pub(super) const NUMBERS: i32 = 314;
pub(super) const LETTERS: i32 = 315;
pub(super) const SAVE: i32 = 316;
pub(super) const BACK: i32 = 317;
pub(super) const SUMMARY: i32 = 4;
pub const OPEN: i32 = 209;
thread_local! {
    static TRAY_PROFILE: Cell<Option<TrayProfile>> = const { Cell::new(None) };
    static PRESET:Cell<Option<i32>>=const{Cell::new(None)};
    static STALE: Cell<bool> = const { Cell::new(false) };
    static REG:RefCell<Option<Shortcuts>>=const{RefCell::new(None)};
}
pub(super) fn active() -> Option<Profile> {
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
    TRAY_PROFILE.take();
}
fn path() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .zip(TRAY_PROFILE.get())
        .ok_or("无法找到本地快捷键设置目录。")
        .and_then(|(root, profile)| profile.hotkeys(&root))
        .map_err(String::from)
}
fn read() -> Result<Profile, (&'static str, String)> {
    let path = path().map_err(|e| ("failed", e))?;
    let failed = |_| {
        (
            "failed",
            "无法读取快捷键设置，请检查本机存储空间和权限。".to_owned(),
        )
    };
    if !path.try_exists().map_err(failed)? {
        return keys::parse(PRESETS[0]).map_err(|e| ("invalid", e));
    }
    let invalid = || {
        (
            "invalid",
            "快捷键配置无效，请重新选择预设并保存。".to_owned(),
        )
    };
    if path.metadata().map_err(failed)?.len() > 4096 {
        return Err(invalid());
    }
    let bytes = std::fs::read(path).map_err(failed)?;
    let saved: [String; 3] = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    keys::parse(saved.each_ref().map(String::as_str)).map_err(|e| ("invalid", e))
}

unsafe fn inputs(hwnd: HWND) -> [String; 3] {
    FIELDS.map(|id| {
        let mut buf = [0; 80];
        let n = GetDlgItemTextW(hwnd, id, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n])
    })
}
unsafe fn draft(hwnd: HWND) -> Result<Profile, String> {
    let fields = inputs(hwnd);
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
pub(super) fn names() -> Option<[String; 3]> {
    active().map(keys::names)
}
unsafe fn summary(hwnd: HWND) {
    if let Some([fit, add, undo]) = names() {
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
    super::ui::switch_page(hwnd, editing);
    if let Ok(ctrl) = GetDlgItem(
        hwnd,
        if editing {
            FIELDS[0]
        } else {
            super::ui::section()
        },
    ) {
        let _ = SetFocus(ctrl);
    }
}
pub(super) fn selected(id: i32) -> bool {
    PRESET.get() == Some(id)
}

// 只比对这三个输入框的草稿。切换预设或自行输入都不会注册快捷键。
pub(super) unsafe fn edited(hwnd: HWND) {
    let profile = draft(hwnd).ok();
    let next = [NUMBERS, LETTERS]
        .into_iter()
        .zip(PRESETS)
        .find_map(|(id, preset)| {
            profile
                .filter(|p| Some(*p) == keys::parse(preset).ok())
                .map(|_| id)
        });
    if PRESET.replace(next) != next {
        for id in [NUMBERS, LETTERS] {
            if let Ok(ctrl) = GetDlgItem(hwnd, id) {
                let _ = InvalidateRect(ctrl, None, false);
            }
        }
    }
    text(hwnd, STATUS, draft_status(profile, active()));
}

fn draft_status(draft: Option<Profile>, live: Option<Profile>) -> &'static str {
    match live {
        None => "快捷键尚未启用。返回时保留草稿，保存后生效。",
        Some(profile) if Some(profile) == draft => "当前组合已生效。",
        Some(_) => "更改尚未保存。返回会放弃更改。",
    }
}

pub unsafe fn setup(hwnd: HWND, hosted: bool, profile: TrayProfile) -> Option<&'static str> {
    TRAY_PROFILE.set(Some(profile));
    let mut reg = Shortcuts::new(hwnd);
    let result = read().and_then(|p| {
        fill(hwnd, p);
        reg.apply(p, || Ok(()))
    });
    REG.replace(Some(reg));
    summary(hwnd);
    if hosted {
        // 保留具体错误供手动找回或管理窗失败时查看，隐藏的编辑页不接管焦点。
        super::ui::switch_page(hwnd, result.is_err());
    } else {
        page(hwnd, result.is_err());
    }
    if let Err((kind, e)) = result {
        text(hwnd, STATUS, &e);
        return Some(kind);
    }
    None
}

unsafe fn save(hwnd: HWND, profile: Profile) -> Result<(), (&'static str, String)> {
    let result = REG.with_borrow_mut(|r| {
        r.as_mut()
            .ok_or_else(|| ("unavailable", "快捷键尚未就绪。".to_owned()))?
            .apply(profile, || {
                let data =
                    serde_json::to_vec(&keys::names(profile)).map_err(|_| "快捷键无法编码。")?;
                rules::save_file(&path()?, &data)
                    .map_err(|_| "保存失败，请检查本机存储空间和权限。".into())
            })
    });
    // 落盘后释放旧键也可能失败，始终发布实际生效值。
    super::ui::hotkeys_changed();
    summary(hwnd);
    super::ui::badge(hwnd);
    result
}

pub(super) unsafe fn apply_from_management(hwnd: HWND, profile: Profile) -> &'static str {
    let previous = active();
    let fields = inputs(hwnd);
    let dirty = fields != previous.map(keys::names).unwrap_or_default();
    let result = save(hwnd, profile);
    if active() != previous {
        if dirty && fields != keys::names(profile) {
            STALE.set(true);
            text(
                hwnd,
                STATUS,
                "当前组合已更新，未覆盖这里的草稿。请核对后保存。",
            );
        } else {
            STALE.set(false);
            fill(hwnd, profile);
            edited(hwnd);
        }
    }
    result.err().map_or("settled", |(outcome, _)| outcome)
}

pub unsafe fn command(hwnd: HWND, id: i32) {
    match id {
        OPEN => {
            if let Some(p) = active() {
                STALE.set(false);
                fill(hwnd, p);
                text(hwnd, STATUS, "当前已生效。返回会放弃未保存的更改。");
            }
            page(hwnd, true);
        }
        BACK => page(hwnd, false),
        NUMBERS | LETTERS => {
            if let Ok(p) = keys::parse(PRESETS[usize::from(id == LETTERS)]) {
                STALE.set(false);
                fill(hwnd, p);
                text(hwnd, STATUS, "已填入预设，点击「保存并启用」后切换。");
            }
        }
        SAVE => {
            if STALE.replace(false) {
                text(
                    hwnd,
                    STATUS,
                    "快捷键已在管理页更改。再次保存将用此草稿覆盖当前组合。",
                );
                return;
            }
            let result = draft(hwnd).and_then(|p| save(hwnd, p).map_err(|(_, e)| e));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_returning_to_live_shortcuts_discards_the_draft() {
        let first = keys::parse(PRESETS[0]).ok();
        let second = keys::parse(PRESETS[1]).ok();
        assert!(draft_status(None, None).contains("保留草稿"));
        assert!(draft_status(first, None).contains("保留草稿"));
        assert!(draft_status(second, first).contains("放弃"));
        assert!(draft_status(first, first).contains("已生效"));
    }
}
