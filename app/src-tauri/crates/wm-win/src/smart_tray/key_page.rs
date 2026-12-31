//! 快捷键页仅处理适窗自己的三个输入框，无键盘监听。预设先填入草稿，用户保存才切换。
use super::{
    keys::{self, Profile, Shortcuts, PRESETS},
    rules,
    ui::text,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::Gdi::InvalidateRect,
    UI::{
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        WindowsAndMessaging::*,
    },
};

pub(super) const DISABLE: i32 = 308;
pub(super) const FIELDS: [i32; 3] = [310, 311, 312];
pub(super) const STATUS: i32 = 313;
pub(super) const NUMBERS: i32 = 314;
pub(super) const LETTERS: i32 = 315;
pub(super) const SAVE: i32 = 316;
pub(super) const BACK: i32 = 317;
pub(super) const SUMMARY: i32 = 4;
pub const OPEN: i32 = 209;
thread_local! {
    static PROBLEM: Cell<Option<&'static str>> = const { Cell::new(None) };
    static SAVED_DISABLED: Cell<bool> = const { Cell::new(false) };
    static PRESET:Cell<Option<i32>>=const{Cell::new(None)};
    static STALE: Cell<bool> = const { Cell::new(false) };
    static REG:RefCell<Option<Shortcuts>>=const{RefCell::new(None)};
}
pub(super) fn problem() -> Option<&'static str> {
    PROBLEM.get()
}
pub(super) fn saved_disabled() -> bool {
    SAVED_DISABLED.get()
}
pub(super) fn active() -> Option<Profile> {
    if problem().is_some() {
        return None;
    }
    REG.with_borrow(|s| s.as_ref()?.active())
}
pub fn available() -> bool {
    active().is_some()
}
pub fn action(id: i32, stamp: usize) -> Option<usize> {
    if problem().is_some() {
        return None;
    }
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
    keys::decode(&bytes).ok_or_else(invalid)
}

unsafe fn disabled(hwnd: HWND) -> bool {
    SendDlgItemMessageW(hwnd, DISABLE, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1
}
unsafe fn set_disabled(hwnd: HWND, off: bool) {
    SendDlgItemMessageW(
        hwnd,
        DISABLE,
        BM_SETCHECK,
        WPARAM(usize::from(off)),
        LPARAM(0),
    );
    if let Ok(field) = GetDlgItem(hwnd, FIELDS[0]) {
        let _ = EnableWindow(field, !off);
    }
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
    let off = disabled(hwnd);
    if fields
        .iter()
        .skip(usize::from(off))
        .any(|s| s.encode_utf16().count() >= 79)
    {
        return Err("快捷键输入太长。".into());
    }
    keys::parse_slots((!off).then_some(fields[0].as_str()), &fields[1], &fields[2])
}
unsafe fn fill(hwnd: HWND, profile: Profile) {
    set_disabled(hwnd, profile.trial.is_none());
    for (id, label) in FIELDS.into_iter().zip(keys::names(profile)) {
        text(hwnd, id, &label);
    }
}
pub(super) fn names() -> Option<[String; 3]> {
    active().map(|p| {
        let mut labels = keys::names(p);
        if p.trial.is_none() {
            labels[0] = "已关闭".into();
        }
        labels
    })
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
            if problem() == Some("restart_required") {
                "快捷键清理未完成，请重启适窗。可从托盘核对撤销。"
            } else {
                "快捷键尚未生效。请打开「快捷键」更换设置，自动调整暂不可用。"
            },
        );
    }
}
unsafe fn page(hwnd: HWND, editing: bool) {
    super::ui::switch_page(hwnd, editing);
    if let Ok(ctrl) = GetDlgItem(
        hwnd,
        if editing {
            if disabled(hwnd) {
                DISABLE
            } else {
                FIELDS[0]
            }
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
    let off = disabled(hwnd);
    let next = [NUMBERS, LETTERS]
        .into_iter()
        .zip(PRESETS)
        .find_map(|(id, preset)| {
            profile
                .filter(|p| {
                    Some(*p)
                        == keys::parse_slots((!off).then_some(preset[0]), preset[1], preset[2]).ok()
                })
                .map(|_| id)
        });
    if PRESET.replace(next) != next {
        for id in [NUMBERS, LETTERS] {
            if let Ok(ctrl) = GetDlgItem(hwnd, id) {
                let _ = InvalidateRect(ctrl, None, false);
            }
        }
    }
    if problem() == Some("restart_required") {
        text(hwnd, STATUS, "快捷键清理未完成，请重启适窗。");
    } else {
        text(hwnd, STATUS, draft_status(profile, active()));
    }
}

fn draft_status(draft: Option<Profile>, live: Option<Profile>) -> &'static str {
    match live {
        None => "快捷键尚未启用。返回时保留草稿，保存后生效。",
        Some(profile) if Some(profile) == draft => "当前组合已生效。",
        Some(_) => "更改尚未保存。返回会放弃更改。",
    }
}

pub unsafe fn setup(hwnd: HWND, hosted: bool) -> Option<&'static str> {
    PROBLEM.set(None);
    STALE.set(false);
    SAVED_DISABLED.set(false);
    // 无法读取时既不勾选停用，也不填试调键。用户必须明确选择。
    set_disabled(hwnd, false);
    let mut reg = Shortcuts::new(hwnd);
    let result = read().and_then(|p| {
        SAVED_DISABLED.set(p.trial.is_none());
        fill(hwnd, p);
        reg.apply(p, || Ok(()))
    });
    PROBLEM.set(result.as_ref().err().map(|(code, _)| *code));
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
    if problem() == Some("restart_required") {
        return Err(("restart_required", "快捷键清理未完成，请重启适窗。".into()));
    }
    let previous = active();
    let result = REG.with_borrow_mut(|r| {
        r.as_mut()
            .ok_or_else(|| ("unavailable", "快捷键尚未就绪。".to_owned()))?
            .apply(profile, || {
                let data = keys::encode(profile).map_err(|_| "快捷键无法编码。")?;
                rules::save_file(&path()?, &data)
                    .map_err(|_| "保存失败，请检查本机存储空间和权限。".into())
            })
    });
    match &result {
        Ok(()) if previous != Some(profile) => {
            SAVED_DISABLED.set(profile.trial.is_none());
            PROBLEM.set(None);
            super::ui::bindings_changed(false);
        }
        Err(("restart_required", _)) => {
            PROBLEM.set(Some("restart_required"));
            super::ui::bindings_changed(true);
        }
        _ => {}
    }
    super::ui::hotkeys_changed();
    summary(hwnd);
    super::ui::badge(hwnd);
    result
}

pub(super) unsafe fn apply_from_management(hwnd: HWND, profile: Profile) -> &'static str {
    let previous = active();
    let fields = inputs(hwnd);
    let dirty = previous != draft(hwnd).ok() || previous.is_none();
    let result = save(hwnd, profile);
    if result.is_ok() && active() != previous {
        // 保留未提交的另两键，但旧草稿不能在下次保存时意外重开试调。
        if profile.trial.is_none() {
            set_disabled(hwnd, true);
        }
        if dirty && (fields != keys::names(profile) || draft(hwnd).ok() != Some(profile)) {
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
        DISABLE => {
            set_disabled(hwnd, disabled(hwnd));
            edited(hwnd);
        }
        NUMBERS | LETTERS => {
            if let Ok(mut p) = keys::parse(PRESETS[usize::from(id == LETTERS)]) {
                if disabled(hwnd) {
                    p.trial = None;
                }
                STALE.set(false);
                if matches!(problem(), Some("invalid" | "failed")) && p.trial.is_some() {
                    let [_, add, undo] = keys::names(p);
                    text(hwnd, FIELDS[1], &add);
                    text(hwnd, FIELDS[2], &undo);
                    text(
                        hwnd,
                        STATUS,
                        "原设置无法核实。请亲自填写试调键或勾选停用，再保存。",
                    );
                } else {
                    fill(hwnd, p);
                    text(hwnd, STATUS, "已填入预设，点击「保存并启用」后切换。");
                }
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
                        "快捷键已保存。自动适配的授权范围不变。",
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
