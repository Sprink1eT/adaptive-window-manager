//! 关闭是显式状态。缺少字段、空串和文件损坏均不能成为关闭凭据。
use super::{parse, parse_slots, HotkeyCombo};
use serde::{Deserialize, Serialize};
use wm_core::hotkey::BindingTable;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Profile {
    pub trial: Option<HotkeyCombo>,
    pub add: HotkeyCombo,
    pub undo: HotkeyCombo,
}

impl Profile {
    pub fn slots(self) -> [Option<HotkeyCombo>; 3] {
        [self.trial, Some(self.add), Some(self.undo)]
    }

    pub fn offline_names(self) -> [String; 3] {
        self.slots()
            .map(|key| key.map(|k| k.to_config_string()).unwrap_or_default())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TwoKeys {
    version: u32,
    trial_disabled: bool,
    add: String,
    undo: String,
}

pub fn encode(p: Profile) -> Result<Vec<u8>, serde_json::Error> {
    if p.trial.is_some() {
        return serde_json::to_vec(&p.offline_names());
    }
    serde_json::to_vec(&TwoKeys {
        version: 2,
        trial_disabled: true,
        add: p.add.to_config_string(),
        undo: p.undo.to_config_string(),
    })
}

pub fn decode(bytes: &[u8]) -> Option<Profile> {
    if let Ok(old) = serde_json::from_slice::<[String; 3]>(bytes) {
        return parse(old.each_ref().map(String::as_str)).ok();
    }
    let two: TwoKeys = serde_json::from_slice(bytes).ok()?;
    (two.version == 2 && two.trial_disabled).then(|| parse_slots(None, &two.add, &two.undo).ok())?
}

pub(super) type ApplyResult = Result<(), (&'static str, String)>;

pub(super) fn replace(
    old: &BindingTable,
    profile: Profile,
    mut install: impl FnMut(&BindingTable) -> ApplyResult,
    save: impl FnOnce() -> Result<(), String>,
) -> ApplyResult {
    let selected: BindingTable = profile
        .slots()
        .into_iter()
        .flatten()
        .map(|c| (c.to_config_string(), c))
        .collect();

    let mut staged = old.clone();
    staged.extend(selected.clone());
    install(&staged)?;
    if let Err(e) = save() {
        install(old).map_err(|_| {
            (
                "restart_required",
                "保存失败，临时占键未完全释放，请重启适窗。".to_owned(),
            )
        })?;
        return Err(("failed", e));
    }
    install(&selected).map_err(|_| {
        (
            "restart_required",
            "旧组合未完全释放，快捷键已暂停。请重启适窗。".into(),
        )
    })
}

// 组合的系统编号可能在换位时保持不变。只有其本次职责生效之后的消息可以派发。
pub(super) struct Live {
    pub profile: Profile,
    since: [u64; 3],
}

impl Live {
    pub fn commit(profile: Profile, previous: Option<&Self>, now: u64) -> Self {
        let since = std::array::from_fn(|i| {
            previous
                .filter(|old| old.profile.slots()[i] == profile.slots()[i])
                .map_or(now, |old| old.since[i])
        });
        Self { profile, since }
    }
    pub fn action(&self, key: HotkeyCombo, queued: u32, now: u64) -> Option<usize> {
        let index = self.profile.slots().iter().position(|k| *k == Some(key))?;
        let age = (now as u32).wrapping_sub(queued);
        (u64::from(age) < now.checked_sub(self.since[index])?).then_some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persist_a_deliberate_choice_only() {
        let first = parse(super::super::PRESETS[0]).unwrap();
        let disabled = Profile {
            trial: None,
            ..first
        };
        for p in [first, disabled] {
            assert_eq!(decode(&encode(p).unwrap()), Some(p));
        }
        for bad in [
            r#"["","Ctrl+Alt+8","Ctrl+Alt+9"]"#,
            r#"[null,"Ctrl+Alt+8","Ctrl+Alt+9"]"#,
            r#"{"version":3,"trial_disabled":true,"add":"Ctrl+Alt+8","undo":"Ctrl+Alt+9"}"#,
            r#"{"version":2,"trial_disabled":false,"add":"Ctrl+Alt+8","undo":"Ctrl+Alt+9"}"#,
            r#"{"version":2,"trial_disabled":true,"add":"Ctrl+Alt+8","undo":"Alt+Control+8"}"#,
            r#"{"version":2,"trial_disabled":true,"add":"Ctrl+Alt+8","undo":"Ctrl+Alt+9","other":1}"#,
        ] {
            assert!(decode(bad.as_bytes()).is_none());
        }
    }
    #[test]
    fn release_trial_only_after_save_and_reject_incomplete_rollback() {
        let old = parse(super::super::PRESETS[0]).unwrap();
        let two = Profile { trial: None, ..old };
        let mut all = BindingTable::new();
        replace(
            &BindingTable::new(),
            old,
            |t| {
                all = t.clone();
                Ok(())
            },
            || Ok(()),
        )
        .unwrap();
        assert_eq!(all.len(), 3);
        let saved = std::cell::Cell::new(false);
        let mut registered = all.clone();
        replace(
            &all,
            two,
            |t| {
                if !saved.get() {
                    assert_eq!(t, &all);
                }
                registered = t.clone();
                Ok(())
            },
            || {
                saved.set(true);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(registered.len(), 2);
        assert!(registered.values().all(|c| Some(*c) != old.trial));
        let rejected = replace(
            &registered,
            old,
            |_| Err(("rejected", String::new())),
            || panic!(),
        );
        assert_eq!(rejected.unwrap_err().0, "rejected");
        for fail in [false, true] {
            let mut live = registered.clone();
            let result = replace(
                &registered,
                old,
                |t| {
                    if fail && t == &registered {
                        return Err(("rejected", String::new()));
                    }
                    live = t.clone();
                    Ok(())
                },
                || Err(String::new()),
            );
            assert_eq!(
                result.unwrap_err().0,
                if fail { "restart_required" } else { "failed" }
            );
            assert_eq!(live == registered, !fail);
        }
        let result = replace(
            &all,
            two,
            |t| {
                if t == &all {
                    Ok(())
                } else {
                    Err(("rejected", String::new()))
                }
            },
            || Ok(()),
        );
        assert_eq!(result.unwrap_err().0, "restart_required");
    }
    #[test]
    fn disabled_slot_cannot_shift_reactivate_or_replay() {
        let first = parse(super::super::PRESETS[0]).unwrap();
        let old = Live::commit(first, None, 100);
        let trial = first.trial.unwrap();
        let disabled = Live::commit(
            Profile {
                trial: None,
                ..first
            },
            Some(&old),
            120,
        );
        assert_eq!(disabled.action(trial, 121, 125), None);
        assert_eq!(disabled.action(first.add, 111, 125), Some(1));
        assert_eq!(disabled.action(first.undo, 111, 125), Some(2));
        let back = Live::commit(first, Some(&disabled), 150);
        assert_eq!(back.action(trial, 150, 151), None);
        assert_eq!(back.action(trial, 111, 151), None);
        assert_eq!(back.action(trial, 151, 152), Some(0));
        let swap = Live::commit(
            Profile {
                trial: Some(first.undo),
                undo: trial,
                ..first
            },
            Some(&back),
            (1 << 32) - 5,
        );
        assert_eq!(swap.action(first.undo, u32::MAX - 10, (1 << 32) + 5), None);
        assert_eq!(swap.action(first.undo, 2, (1 << 32) + 5), Some(0));
    }
}
