//! 主键区预设。组合解析和系统重绑复用适窗现有实现，配置只影响智能托盘。
use wm_core::hotkey::{HotkeyCombo, MOD_WIN};
mod profile;
pub use profile::Profile;
#[cfg(windows)]
pub use profile::{decode, encode};
pub const PRESETS: [[&str; 3]; 2] = [
    ["Ctrl+Alt+7", "Ctrl+Alt+8", "Ctrl+Alt+9"],
    ["Ctrl+Alt+Shift+J", "Ctrl+Alt+Shift+K", "Ctrl+Alt+Shift+L"],
];
pub const ACTIONS: [&str; 3] = ["试调当前窗", "添加应用", "撤销本窗"];

pub fn parse(input: [&str; 3]) -> Result<Profile, String> {
    parse_slots(Some(input[0]), input[1], input[2])
}
pub fn parse_slots(trial: Option<&str>, add: &str, undo: &str) -> Result<Profile, String> {
    let mut keys = [None; 3];
    for (i, slot) in [trial, Some(add), Some(undo)].into_iter().enumerate() {
        let Some(s) = slot else { continue };
        let combo = HotkeyCombo::parse_persistent(s)
            .map_err(|_| format!("{}的写法有误，请按 Ctrl+Alt+7 这样的格式填写。", ACTIONS[i]))?;
        // 避免用单修饰键截走常用编辑操作。Windows 键、系统导航和调试器保留的 F12 不提供。
        if combo.modifiers().count_ones() < 2
            || combo.modifiers() & MOD_WIN != 0
            || !(combo.is_compact_75_safe() || (0x70..=0x7a).contains(&combo.vk()))
        {
            return Err(format!(
                "{}需使用至少两个修饰键（Ctrl、Alt、Shift）和一个字母、数字、常用标点或 F1–F11。",
                ACTIONS[i]
            ));
        }
        if let Some(j) = keys.iter().position(|c| *c == Some(combo)) {
            return Err(format!("{}和{}不能都用 {combo}。", ACTIONS[j], ACTIONS[i]));
        }
        keys[i] = Some(combo);
    }
    let [trial, Some(add), Some(undo)] = keys else {
        return Err("请填写添加和撤销的组合。".into());
    };
    Ok(Profile { trial, add, undo })
}

pub fn names(profile: Profile) -> [String; 3] {
    profile.offline_names()
}

#[cfg(windows)]
pub use native::Shortcuts;

#[cfg(windows)]
mod native {
    use super::*;
    use crate::hotkey::{HotkeyBackend, HotkeyEngine, HotkeyLogEntry, HotkeyLogger, RebindOutcome};
    use windows::Win32::{
        Foundation::HWND,
        UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS},
    };
    use wm_core::hotkey::BindingTable;
    struct Backend(HWND);
    impl HotkeyBackend for Backend {
        fn register(&mut self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
            unsafe {
                RegisterHotKey(self.0, id, HOT_KEY_MODIFIERS(modifiers), vk)
                    .map_err(crate::win32_error_code)
            }
        }
        fn unregister(&mut self, id: i32) -> Result<(), u32> {
            unsafe { UnregisterHotKey(self.0, id).map_err(crate::win32_error_code) }
        }
    }
    struct Quiet;
    impl HotkeyLogger for Quiet {
        fn record_hotkey_event(&self, _: &HotkeyLogEntry) {}
    }
    // 面板沿用原生解释，管理页只接收稳定结果码，不能按本地化错误文案猜测是否回滚。
    use profile::ApplyResult;
    pub struct Shortcuts {
        engine: HotkeyEngine<Backend>,
        live: Option<profile::Live>,
    }
    impl Shortcuts {
        pub fn new(hwnd: HWND) -> Self {
            Self {
                engine: HotkeyEngine::new(Backend(hwnd)),
                live: None,
            }
        }
        pub fn active(&self) -> Option<Profile> {
            self.live.as_ref().map(|live| live.profile)
        }
        pub fn action(&self, id: i32, stamp: usize) -> Option<usize> {
            let (_, combo) = self.engine.handle_hotkey_id(id, &Quiet)?;
            if stamp & 15 != combo.modifiers() as usize
                || (stamp >> 16) & 0xffff != combo.vk() as usize
            {
                return None;
            }
            let queued = unsafe { windows::Win32::UI::WindowsAndMessaging::GetMessageTime() };
            self.live
                .as_ref()?
                .action(combo, queued as u32, crate::monitor::monotonic_ms())
        }
        // 以组合本身作系统注册键。先增后减，换位无需解注册，失败时旧撤销键一直可用。
        pub fn apply(
            &mut self,
            profile: Profile,
            save: impl FnOnce() -> Result<(), String>,
        ) -> ApplyResult {
            if self.active() == Some(profile) {
                return Ok(());
            }
            let old = self.engine.active_registered().clone();
            let result = profile::replace(&old, profile, |table| self.install(table), save);
            match &result {
                Ok(()) => {
                    self.live = Some(profile::Live::commit(
                        profile,
                        self.live.as_ref(),
                        crate::monitor::monotonic_ms(),
                    ))
                }
                Err(("restart_required", _)) => self.live = None,
                _ => {}
            }
            result
        }
        fn install(&mut self, table: &BindingTable) -> ApplyResult {
            match self
                .engine
                .rebind_atomic(table, &Quiet)
                .map_err(|e| ("invalid", e.to_string()))?
            {
                RebindOutcome::Applied { .. } => Ok(()),
                RebindOutcome::RolledBack { failed_combo, .. } => Err((
                    "rejected",
                    format!("{failed_combo} 已被占用或系统拒绝注册。请换一个组合。"),
                )),
                RebindOutcome::RollbackFailed { .. } => Err((
                    "restart_required",
                    "系统未能完全释放临时组合，请重启适窗。".into(),
                )),
            }
        }
    }
    impl Drop for Shortcuts {
        fn drop(&mut self) {
            self.engine.unregister_all(&Quiet);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_defaults_and_custom_round_trip() {
        for p in PRESETS {
            let profile = parse(p).unwrap();
            assert!(profile
                .slots()
                .iter()
                .flatten()
                .all(|k| k.is_compact_75_safe()));
            assert_eq!(names(profile), p);
        }
        let old = ["Ctrl+Shift+F7", "Ctrl+Shift+F8", "Ctrl+Shift+F9"];
        assert_eq!(names(parse(old).unwrap()), old);
        let swapped = ["Alt+Ctrl+9", "ctrl+alt+8", "Ctrl+Alt+7"];
        assert_eq!(names(parse(swapped).unwrap())[0], "Ctrl+Alt+9");
    }
    #[test]
    fn reject_duplicates_even_with_aliases_and_reserved_shortcuts() {
        for key in [
            "Alt+Control+8",
            "Ctrl+C",
            "Win+L",
            "Win+Ctrl+Left",
            "Ctrl+Alt+Delete",
            "Ctrl+Shift+F12",
            "Ctrl+Alt",
            "",
        ] {
            assert!(parse([key, "Ctrl+Alt+8", "Ctrl+Alt+9"]).is_err(), "{key}");
        }
    }
}
