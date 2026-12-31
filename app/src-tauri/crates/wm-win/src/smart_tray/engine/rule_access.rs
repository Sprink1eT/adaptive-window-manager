//! 浏览、点名确认不占用授权代次。只有明确选定的执行请求才改变代次。
use super::{manage::visible_apps, rules, Controller, Instant, Message, Notice, Pick, State};
use crate::{
    smart_tray::rule_menu::{choices, Operation},
    tray_session::control::{Action, Request},
};

impl Controller {
    pub fn check_rule(&self, request: Request, pick: Pick) {
        let _ = self.tx.send(Message::CheckRule(request, pick));
    }

    pub fn apply_rule(&self, mut request: Request, pick: Pick) {
        request.generation = request.generation.wrapping_add(1);
        self.send(Message::ApplyRule(request, pick));
    }
}

impl State {
    fn available_rules(&self, request: &Request) -> Result<Vec<Pick>, &'static str> {
        self.check(request)?;
        if request.action != Action::Rules {
            return Err("conflict");
        }
        self.memory.ready().map_err(|_| "unavailable")?;
        let items = choices(
            &self.layouts,
            &self.scope,
            visible_apps(&self.root)?,
            |key| self.memory.excluded(key),
            |key| self.memory.skips(key),
        );
        self.check(request)?;
        Ok(items)
    }

    pub(super) fn offer_rules(&self, request: Request) {
        match self.available_rules(&request) {
            Ok(items) if items.is_empty() => request.finish("empty"),
            Ok(items) => (self.notify)(Notice::RuleMenu(request, items, Instant::now())),
            Err(code) => request.finish(code),
        }
    }

    fn validate_rule(&self, request: &Request, pick: &Pick) -> Result<(), &'static str> {
        if !self.available_rules(request)?.contains(pick)
            || (pick.operation == Operation::Enable && self.hotkey_failure)
        {
            return Err("conflict");
        }
        Ok(())
    }

    pub(super) fn prompt_rule(&self, request: Request, pick: Pick) -> Result<(), &'static str> {
        match self.validate_rule(&request, &pick) {
            Ok(()) => (self.notify)(Notice::RulePrompt(request, pick, Instant::now())),
            Err(code) => request.finish(code),
        }
        Ok(())
    }

    pub(super) fn finish_rule(&mut self, request: Request, pick: Pick) {
        let result = self.change_rule(&request, &pick);
        request.finish(result.unwrap_or_else(|code| code));
    }

    fn change_rule(
        &mut self,
        request: &Request,
        pick: &Pick,
    ) -> Result<&'static str, &'static str> {
        self.validate_rule(request, pick)?;
        let key = &pick.rule.key;
        let mut rows = self.layouts.clone();
        let row = rows
            .iter_mut()
            .find(|r| **r == pick.rule)
            .ok_or("conflict")?;
        match pick.operation {
            Operation::Enable => {
                self.memory.allow_rule(key).map_err(|_| "conflict")?;
                row.enabled = true;
                if !self.paused {
                    self.start().map_err(|_| "unavailable")?;
                }
                self.validate_rule(request, pick)?;
                // 不复用试调覆盖值。只有本轮显示并确认过的原规则可继续使用。
                let bytes = serde_json::to_vec(&rows).map_err(|_| "unavailable")?;
                let mut checked = Ok(());
                let written = rules::save_file_if(&self.path, &bytes, || {
                    checked = self.validate_rule(request, pick);
                    checked.is_ok()
                })
                .map_err(|_| "unavailable")?;
                checked?;
                if !written {
                    return Err("unavailable");
                }
                self.memory.confirmed(key);
                self.trials.reset(key);
                self.layouts = rows;
                self.refresh();
                return Ok("enabled");
            }
            Operation::Disable => row.enabled = false,
            Operation::Remove => rows.retain(|r| r != &pick.rule),
        }
        self.validate_rule(request, pick)?;
        if pick.operation == Operation::Remove {
            self.scope.remove(key);
        }
        if self.revoke(rows, key).is_err() {
            return Ok("session_only");
        }
        Ok(if pick.operation == Operation::Remove {
            "removed"
        } else {
            "disabled"
        })
    }
}

// 不调用 UI、不启动观察器。模拟权限文件变更和本地磁盘写入失败。
#[test]
fn paused_rule_requires_current_privacy_and_a_successful_save_to_enable() {
    use crate::tray_session::{channel, Mode};
    use std::{
        fs,
        sync::{atomic::AtomicBool, Arc},
    };
    let mut state = super::memory::test_state();
    state.end_global().unwrap();
    state.paused = true;
    let root = std::env::temp_dir().join(format!("awm-rules-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    state.root = root.clone();
    let path = root.join("rules.json");
    state.path = path.clone();
    let layout = rules::Layout {
        key: format!("app_{:032x}", 1),
        name: "Blank.exe".into(),
        class: "Blank".into(),
        monitor: "mon_0000000000000000".into(),
        dpi: 96,
        area: [0, 0, 1920, 1040],
        frame: [100, 100, 780, 530],
    };
    state
        .layouts
        .push(rules::Rule::approved(&layout, layout.rect()));
    let (reader, publisher) = channel(|| {});
    publisher.route.attach(state.generation.clone(), || true);
    publisher.publish(Some(Mode::Paused), true);
    let _reply = reader
        .request_rules(Arc::new(AtomicBool::new(true)))
        .unwrap();
    let request = publisher.route.take().unwrap();
    let disable = state.available_rules(&request).unwrap().remove(0);
    let legacy = wm_store::legacy_settings_path(&root);
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(&legacy, r#"{"local_only_apps":["Blank.exe"]}"#).unwrap();
    assert_eq!(state.change_rule(&request, &disable), Err("conflict"));
    fs::write(&legacy, "{").unwrap();
    assert_eq!(state.change_rule(&request, &disable), Err("unavailable"));
    fs::remove_file(legacy).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(state.change_rule(&request, &disable), Ok("session_only"));
    assert!(!state.layouts[0].enabled);
    let enable = state.available_rules(&request).unwrap().remove(0);
    assert_eq!(state.change_rule(&request, &enable), Err("unavailable"));
    assert!(!state.layouts[0].enabled);
    fs::remove_dir(&path).unwrap();
    state.hotkey_failure = true;
    assert_eq!(state.change_rule(&request, &enable), Err("conflict"));
    state.hotkey_failure = false;
    assert_eq!(state.change_rule(&request, &enable), Ok("enabled"));
    assert!(state.paused && state.watch.is_none() && state.active.is_empty());
    assert_eq!(rules::load(&path).unwrap(), state.layouts);
    let remove = state.available_rules(&request).unwrap().pop().unwrap();
    assert_eq!(state.change_rule(&request, &remove), Ok("removed"));
    assert!(!state.paused && state.layouts.is_empty());
    assert!(rules::load(&path).unwrap().is_empty());
    fs::remove_dir_all(root).unwrap();
}
