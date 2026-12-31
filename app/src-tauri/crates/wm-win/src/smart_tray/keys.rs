//! 主键区预设。组合解析和系统重绑复用适窗现有实现，配置只影响智能托盘。
use wm_core::hotkey::{HotkeyCombo, MOD_WIN};
pub type Profile = [HotkeyCombo; 3];
pub const PRESETS: [[&str; 3]; 2] = [
    ["Ctrl+Alt+7", "Ctrl+Alt+8", "Ctrl+Alt+9"],
    ["Ctrl+Alt+Shift+J", "Ctrl+Alt+Shift+K", "Ctrl+Alt+Shift+L"],
];
pub const ACTIONS: [&str; 3] = ["试调当前窗", "添加应用", "撤销本窗"];

pub fn parse(input: [&str; 3]) -> Result<Profile, String> {
    let mut keys = Vec::new();
    for (i, s) in input.iter().enumerate() {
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
        if let Some(j) = keys.iter().position(|c| *c == combo) {
            return Err(format!("{}和{}不能都用 {combo}。", ACTIONS[j], ACTIONS[i]));
        }
        keys.push(combo);
    }
    Ok([keys[0], keys[1], keys[2]])
}

pub fn names(profile: Profile) -> [String; 3] {
    profile.map(|c| c.to_config_string())
}

// 注册编号跟着组合走。撤销和试调换位时，队列中的旧消息仍能通过编号和组合校验。
#[cfg(any(windows, test))]
struct LiveProfile {
    keys: Profile,
    since: [u64; 3],
}

#[cfg(any(windows, test))]
impl LiveProfile {
    fn committed(previous: Option<&Self>, keys: Profile, now: u64) -> Self {
        let since = std::array::from_fn(|i| match previous {
            Some(old) if old.keys[i] == keys[i] => old.since[i],
            _ => now,
        });
        Self { keys, since }
    }

    fn action(&self, combo: HotkeyCombo, queued: u32, now: u64) -> Option<usize> {
        let i = self.keys.iter().position(|&key| key == combo)?;
        // GetMessageTime 只有启动毫秒数的低 32 位。比较经过时间，同一时刻无法排序则跳过。
        let age = (now as u32).wrapping_sub(queued);
        (u64::from(age) < now.checked_sub(self.since[i])?).then_some(i)
    }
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
    type ApplyResult = Result<(), (&'static str, String)>;
    pub struct Shortcuts {
        engine: HotkeyEngine<Backend>,
        live: Option<LiveProfile>,
    }
    impl Shortcuts {
        pub fn new(hwnd: HWND) -> Self {
            Self {
                engine: HotkeyEngine::new(Backend(hwnd)),
                live: None,
            }
        }
        pub fn active(&self) -> Option<Profile> {
            self.live.as_ref().map(|p| p.keys)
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
            let selected: BindingTable = profile
                .into_iter()
                .map(|c| (c.to_config_string(), c))
                .collect();
            let old = self.engine.active_registered().clone();
            let mut staged = old.clone();
            staged.extend(selected.clone());
            self.install(&staged)?;
            if let Err(e) = save() {
                self.install(&old).map_err(|_| {
                    (
                        "restart_required",
                        "保存失败，临时占键未完全释放，请重启适窗。".to_owned(),
                    )
                })?;
                return Err(("failed", e));
            }
            self.live = Some(LiveProfile::committed(
                self.live.as_ref(),
                profile,
                crate::monitor::monotonic_ms(),
            ));
            self.install(&selected).map_err(|_| {
                (
                    "restart_required",
                    "新设置已生效，但旧组合未完全释放。请重启适窗。".into(),
                )
            })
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
    fn queued_undo_cannot_turn_into_trial_after_swap() {
        let keys = parse(PRESETS[0]).unwrap();
        let old = LiveProfile::committed(None, keys, 90);
        let undo = keys[2];
        // 保存失败未提交，或重复保存原配置，仍按原职责处理。
        assert_eq!(old.action(undo, 100, 120), Some(2));
        let same = LiveProfile::committed(Some(&old), keys, 110);
        assert_eq!(same.action(undo, 100, 120), Some(2));
        let swapped = [undo, keys[1], keys[0]];
        let live = LiveProfile::committed(Some(&old), swapped, 110);
        assert_eq!(live.action(undo, 100, 120), None);
        assert_eq!(live.action(undo, 110, 120), None);
        assert_eq!(live.action(undo, 115, 120), Some(0));
        assert_eq!(live.action(keys[1], 100, 120), Some(1));
        let back = LiveProfile::committed(Some(&live), keys, 118);
        assert_eq!(back.action(undo, 115, 120), None);
    }

    #[test]
    fn message_time_wrap_does_not_revive_queued_actions() {
        let keys = parse(PRESETS[0]).unwrap();
        let wrap = 1_u64 << 32;
        let live = LiveProfile::committed(None, keys, wrap - 10);
        assert_eq!(live.action(keys[0], u32::MAX - 20, wrap + 5), None);
        assert_eq!(live.action(keys[0], u32::MAX, wrap + 5), Some(0));
        assert_eq!(live.action(keys[0], 2, wrap + 5), Some(0));
        assert_eq!(live.action(keys[0], 2, wrap * 2 + 5), Some(0));
    }

    #[test]
    fn compact_defaults_and_custom_round_trip() {
        for p in PRESETS {
            let profile = parse(p).unwrap();
            assert!(profile.iter().all(|k| k.is_compact_75_safe()));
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
