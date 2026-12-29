//! 本次运行中用户单独授予的权限。不把观察到的应用加进规则或例外。
use super::rules::{coords, suggest, suggest_trial, Layout, Rule};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    hash::BuildHasher,
};
use wm_core::frame_geometry::Rect;

/// 首页和托盘菜单绑定已核实的应用键和这次判断的版本。程序名只用于展示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exception {
    pub(super) key: String,
    pub name: String,
    pub restore: bool,
    revision: u64,
}

#[derive(Default)]
pub(super) struct Scope {
    pub approved: bool,
    since: Option<u64>,
    removed: HashSet<String>,
    skipped: BTreeMap<String, String>,
    restored: HashMap<String, u64>,
    latest: Option<(String, String)>,
    revision: u64,
    // 同名检测只留本进程的随机指纹和已脱敏的应用键，不保留程序名历史。
    known: HashMap<u64, Option<String>>,
}

fn safe_name(name: &str) -> bool {
    let unsafe_symbol = |c: char| {
        c.is_control()
            || matches!(c, '/' | '\\' | ':' | '…' | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    name.trim() == name
        && !name.is_empty()
        && name.chars().count() <= 24
        && !crate::is_shared_app_host(name)
        && !name.chars().any(unsafe_symbol)
}

impl Scope {
    // 暂停针对尚在的授权范围。停用的规则仍在列表里，恢复时仍需用户确认。
    pub fn effective_pause(&self, paused: bool, rules: &[Rule]) -> bool {
        paused && (self.approved || !rules.is_empty())
    }

    pub fn refresh(&mut self, paused: bool, now: u64) {
        self.since = (self.approved && !paused).then_some(now);
        self.restored.clear();
        self.judged(None);
    }

    pub fn remove(&mut self, key: &str) {
        // 用户刚刚移除的授权不能因重新开启或恢复而变成默认放行。
        self.removed.insert(key.to_owned());
        self.skipped.remove(key);
    }

    pub fn start(&self, key: &str, rules: &[Rule]) -> Option<u64> {
        let since = self.since?;
        // 只按身份判定优先级，不用 matches。停用或窗口类型不符也必须走原有边界。
        (!self.skipped.contains_key(key)
            && !self.removed.contains(key)
            && !rules.iter().any(|r| r.key == key))
        .then_some(self.restored.get(key).copied().unwrap_or(since).max(since))
    }

    // 单独规则、错误或身份不明的结果也会替换面板最近一条，旧菜单必须同时失效。
    pub fn judged(&mut self, latest: Option<(&str, &str)>) {
        self.revision = self.revision.wrapping_add(1);
        self.latest = None;
        let Some((key, name)) = latest else { return };
        if !self.observing() || key.is_empty() || !safe_name(name) {
            return;
        }
        let fingerprint = self.known.hasher().hash_one(name.to_lowercase());
        let identity = self
            .known
            .entry(fingerprint)
            .or_insert_with(|| Some(key.into()));
        if identity.as_deref() != Some(key) {
            *identity = None;
            return;
        }
        self.latest = Some((key.into(), name.into()));
    }

    // 也允许单独授权产生的回执。全局判断或规则中已知的同名冲突不能带入菜单。
    pub(super) fn undo_name(&self, key: &str, name: &str, rules: &[Rule]) -> bool {
        let lower = name.to_lowercase();
        let tag = self.known.hasher().hash_one(&lower);
        safe_name(name)
            && !key.is_empty()
            && self
                .known
                .get(&tag)
                .is_none_or(|k| k.as_deref() == Some(key))
            && !rules.iter().any(|r| {
                if r.key == key {
                    r.name != name
                } else {
                    r.name.to_lowercase() == lower
                }
            })
    }

    pub fn actions(&self, rules: &[Rule], public: impl Fn(&str) -> bool) -> Vec<Exception> {
        if !self.observing() {
            return vec![];
        }
        let visible = |key: &str, name: &str| {
            let lower = name.to_lowercase();
            let tag = self.known.hasher().hash_one(&lower);
            self.known.get(&tag).and_then(Option::as_deref) == Some(key)
                && !self.removed.contains(key)
                && !rules
                    .iter()
                    .any(|r| r.key == key || r.name.to_lowercase() == lower)
                && public(name)
        };
        let mut out = vec![];
        let mut add = |key: &String, name: &String, restore| {
            if visible(key, name) {
                out.push(Exception {
                    key: key.clone(),
                    name: name.clone(),
                    restore,
                    revision: self.revision,
                });
            }
        };
        if let Some((key, name)) = &self.latest {
            if !self.skipped.contains_key(key) {
                add(key, name, false);
            }
        }
        for (key, name) in &self.skipped {
            add(key, name, true);
        }
        out.sort_by(|a, b| (a.restore, &a.name).cmp(&(b.restore, &b.name)));
        out
    }

    pub(super) fn summary(
        &self,
        rules: &[Rule],
        public: impl Fn(&str) -> bool,
        persistent: Option<&[Exception]>,
    ) -> crate::tray_session::ExceptionActions {
        let temporary = self.observing().then(|| self.actions(rules, public));
        fn kinds(items: &[Exception]) -> impl Iterator<Item = bool> + '_ {
            items.iter().map(|action| action.restore)
        }
        crate::tray_session::ExceptionActions::summarize(
            temporary.as_deref().map(kinds),
            persistent.map(kinds),
        )
    }

    // 磁盘只存稳定键。恢复必须从当前窗口重新取得名称，不能使用旧规则或历史结果代替。
    pub(super) fn exclusions(
        &self,
        rules: &[Rule],
        verified: &[&Layout],
        public: impl Fn(&str) -> bool,
        excluded: impl Fn(&str) -> bool,
    ) -> Vec<Exception> {
        let mut out = vec![];
        let mut seen = HashSet::new();
        for layout in verified {
            let key = &layout.key;
            let name = &layout.name;
            // Layout::valid 已有键格式检查，持久化只接受小写。
            if !layout.valid()
                || key.bytes().any(|b| b.is_ascii_uppercase())
                || !safe_name(name)
                || !public(name)
                || !seen.insert(key)
            {
                continue;
            }
            let restore = excluded(key);
            if !restore
                && (!self.observing()
                    || self.removed.contains(key)
                    || self
                        .latest
                        .as_ref()
                        .is_none_or(|(k, n)| k != key || n != name))
            {
                continue;
            }
            let lower = name.to_lowercase();
            let tag = self.known.hasher().hash_one(&lower);
            if self
                .known
                .get(&tag)
                .is_some_and(|k| k.as_ref() != Some(key))
                || verified.iter().any(|w| {
                    if &w.key == key {
                        &w.name != name
                    } else {
                        w.name.to_lowercase() == lower
                    }
                })
                || rules.iter().any(|r| {
                    if &r.key == key {
                        !restore || &r.name != name
                    } else {
                        r.name.to_lowercase() == lower
                    }
                })
            {
                continue;
            }
            out.push(Exception {
                key: key.clone(),
                name: name.clone(),
                restore,
                revision: self.revision,
            });
        }
        out.sort_by(|a, b| (a.restore, &a.name).cmp(&(b.restore, &b.name)));
        out
    }

    /// 菜单展开时和执行时各取一次隐私名单。恢复只放行决定之后新出现的窗口。
    pub fn choose(
        &mut self,
        action: Exception,
        rules: &[Rule],
        public: impl Fn(&str) -> bool,
        now: u64,
    ) -> bool {
        if !self.actions(rules, public).contains(&action) {
            return false;
        }
        self.apply_verified(action, now);
        true
    }

    pub(super) fn apply_verified(&mut self, action: Exception, now: u64) {
        if action.restore {
            self.skipped.remove(&action.key);
            self.restored.insert(action.key, now);
        } else {
            self.skipped.insert(action.key, action.name);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn observing(&self) -> bool {
        self.since.is_some()
    }
}

// 只采用超过内核改善门槛的建议。优先保留宽高，单轴最多缩小五分之一，
// 总面积最多减少四分之一。极小工具窗若要放大超过三倍也留给用户试调。
fn moderate(before: Rect, goal: Rect) -> bool {
    let within =
        |a: i32, b: i32| i64::from(b) * 5 >= i64::from(a) * 4 && i64::from(b) <= i64::from(a) * 3;
    let area = |r: Rect| i128::from(r.width) * i128::from(r.height);
    within(before.width, goal.width)
        && within(before.height, goal.height)
        && area(goal) * 4 >= area(before) * 3
}

pub(super) fn proposal(before: &Layout) -> Result<Rect, &'static str> {
    let start = before.rect();
    let goal = suggest_trial(before, true)?;
    if start == goal {
        return Ok(start);
    }
    if !moderate(start, goal) {
        return Err("保留原样  ·  这次要改动的尺寸较多");
    }
    let proposed = Layout {
        frame: coords(goal),
        ..before.clone()
    };
    if suggest(&proposed)? != goal || suggest_trial(&proposed, true)? != goal {
        return Err("保留原样  ·  还不能确定合适的尺寸和位置");
    }
    Ok(goal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Layout {
        Layout {
            key: format!("app_{}", "1".repeat(32)),
            name: "sample.exe".into(),
            class: "Main".into(),
            monitor: format!("mon_{}", "0".repeat(16)),
            dpi: 96,
            area: [0, 0, 1920, 1080],
            frame: [100, 100, 480, 320],
        }
    }

    #[test]
    fn durable_add_is_recent_global_only_and_rechecks_identity_and_revision() {
        let app = sample();
        let mut scope = Scope {
            approved: true,
            ..Default::default()
        };
        let menu = |s: &Scope, rules: &[Rule]| s.exclusions(rules, &[&app], |_| true, |_| false);
        scope.refresh(false, 1);
        assert!(menu(&scope, &[]).is_empty());
        scope.judged(Some((&app.key, &app.name)));
        let action = menu(&scope, &[]).pop().unwrap();
        assert!(!action.restore);
        let mut rule = Rule::approved(&app, app.rect());
        rule.enabled = false;
        assert!(menu(&scope, &[rule]).is_empty());
        scope.judged(Some((&app.key, &app.name)));
        assert!(!menu(&scope, &[]).contains(&action));
        scope.refresh(true, 2);
        assert!(menu(&scope, &[]).is_empty());
    }

    #[test]
    fn durable_restore_rechecks_windows_even_without_an_observer_and_keeps_temporary_skip() {
        let app = sample();
        let mut other = app.clone();
        other.key = format!("app_{}", "2".repeat(32));
        other.name.make_ascii_uppercase();
        let mut scope = Scope::default();
        let stored = |key: &str| key == app.key;
        let menu = |s: &Scope, windows: &[&Layout]| s.exclusions(&[], windows, |_| true, stored);
        assert!(menu(&scope, &[]).is_empty());
        assert!(menu(&scope, &[&other]).is_empty());
        assert!(menu(&scope, &[&app, &other]).is_empty());
        assert!(scope.exclusions(&[], &[&app], |_| false, stored).is_empty());
        assert_eq!(menu(&scope, &[&app, &app]).len(), 1);
        scope.approved = true;
        scope.refresh(false, 1);
        scope.judged(Some((&app.key, &app.name)));
        let temporary = scope.actions(&[], |_| true).pop().unwrap();
        scope.apply_verified(temporary, 2);
        scope.refresh(true, 3);
        let rule = Rule::approved(&app, app.rect());
        let actions = scope.exclusions(&[rule], &[&app], |_| true, stored);
        assert_eq!(actions.len(), 1);
        assert!(actions[0].restore);
        scope.refresh(false, 4);
        assert_eq!(scope.start(&app.key, &[]), None);
    }

    #[test]
    fn summary_tracks_visible_menu_actions_without_changing_the_original_choice() {
        let app = sample();
        let mut s = Scope::default();
        let read = |scope: &Scope, available: bool, stored: bool| {
            let menu = scope.exclusions(&[], &[&app], |_| true, |_| stored);
            serde_json::to_value(scope.summary(&[], |_| true, available.then_some(&menu))).unwrap()
        };
        let pair = |t: &str, p: &str| serde_json::json!({"temporary":t,"persistent":p});
        assert_eq!(read(&s, true, true), pair("inactive", "restore"));
        s.approved = true;
        s.refresh(false, 1);
        assert_eq!(read(&s, true, false), pair("none", "none"));
        s.judged(Some((&app.key, &app.name)));
        let choice = s.actions(&[], |_| true).pop().unwrap();
        assert_eq!(read(&s, true, false), pair("add", "add"));
        assert_eq!(read(&s, false, false), pair("add", "unavailable"));
        assert!(s.choose(choice, &[], |_| true, 2));
        assert_eq!(read(&s, true, false), pair("restore", "add"));
        s.judged(Some(("other", "other.exe")));
        assert_eq!(read(&s, true, false), pair("both", "none"));
        let hidden = s.summary(&[], |_| false, Some(&[]));
        assert_eq!(serde_json::to_value(hidden).unwrap(), pair("none", "none"));
        s.refresh(true, 3);
        assert_eq!(read(&s, true, false), pair("inactive", "none"));
    }

    #[test]
    fn pause_expires_only_after_the_last_scope_is_gone() {
        let mut s = Scope::default();
        let l = sample();
        let mut rule = Rule::approved(&l, l.rect());
        s.approved = true;
        assert!(s.effective_pause(true, &[]));
        s.approved = false;
        let paused = s.effective_pause(true, &[]);
        assert!(!paused);
        s.refresh(paused, 1);
        assert!(!s.observing());
        assert!(!s.effective_pause(paused, std::slice::from_ref(&rule)));
        for enabled in [true, false] {
            rule.enabled = enabled;
            assert!(s.effective_pause(true, std::slice::from_ref(&rule)));
        }
        s.remove(&l.key);
        assert!(!s.effective_pause(true, &[]));
        s.approved = true;
        assert!(s.effective_pause(true, &[]));
        s.refresh(false, 2);
        assert_eq!(s.start(&l.key, &[]), None);
    }

    #[test]
    fn approvals_are_explicit_and_never_cover_disabled_changed_or_forgotten_rules() {
        let layout = sample();
        let key = &layout.key;
        let mut scope = Scope::default();
        scope.refresh(false, 1);
        assert_eq!(scope.start(key, &[]), None);
        scope.approved = true;
        scope.refresh(false, 10);
        assert_eq!(scope.start(key, &[]), Some(10));
        assert!(scope.observing());
        let mut rule = Rule::approved(&layout, layout.rect());
        rule.enabled = false;
        assert_eq!(scope.start(key, &[rule.clone()]), None);
        rule.enabled = true;
        rule.name = "a different program".into();
        assert_eq!(scope.start(key, &[rule]), None);
        scope.refresh(true, 20);
        assert_eq!(scope.start(key, &[]), None);
        scope.remove(key);
        scope.refresh(false, 30);
        assert_eq!(scope.start(key, &[]), None);
        assert_eq!(scope.start("other", &[]), Some(30));
        scope.approved = false;
        scope.refresh(false, 40);
        assert_eq!(scope.start("other", &[]), None);
    }

    #[test]
    fn skip_is_explicit_and_only_restores_future_openings_of_the_same_app() {
        let mut s = Scope {
            approved: true,
            ..Default::default()
        };
        s.refresh(false, 10);
        s.judged(Some(("alpha", "app.exe")));
        let first = s.actions(&[], |_| true).pop().unwrap();
        assert!(!first.restore);
        assert_eq!(s.start("alpha", &[]), Some(10));
        assert!(s.choose(first.clone(), &[], |_| true, 20));
        assert_eq!(s.start("alpha", &[]), None);
        let stale = s.actions(&[], |_| true).pop().unwrap();
        s.judged(Some(("beta", "second.exe")));
        assert!(!s.choose(stale, &[], |_| true, 30));
        let mut actions = s.actions(&[], |_| true);
        assert_eq!(actions.len(), 2);
        let restore = actions.pop().unwrap();
        assert!(restore.restore);
        assert_eq!(restore.name, "app.exe");
        assert!(!s.choose(restore.clone(), &[], |_| false, 40));
        assert!(s.choose(restore, &[], |_| true, 50));
        assert!(!s.choose(first, &[], |_| true, 60));
        let enabled = s.start("alpha", &[]).unwrap();
        assert!(!super::super::rules::fresh(enabled, 50, 52, 53));
        assert!(super::super::rules::fresh(enabled, 51, 52, 53));
        assert_eq!(s.start("beta", &[]), Some(10));
    }

    #[test]
    fn private_ambiguous_and_individually_managed_apps_are_not_offered() {
        let mut s = Scope {
            approved: true,
            ..Default::default()
        };
        s.refresh(false, 1);
        let t = sample();
        for name in [
            "a/b.exe",
            "foo\u{202e}.exe",
            "太长的名字不能裁掉最后几个字符再让用户猜哪个应用.exe",
            "wwahost.exe",
        ] {
            s.judged(Some((&t.key, name)));
            assert!(s.actions(&[], |_| true).is_empty());
        }
        s.judged(Some((&t.key, &t.name)));
        assert!(s.actions(&[], |_| false).is_empty());
        let skip = s.actions(&[], |_| true).pop().unwrap();
        let mut rule = Rule::approved(&t, t.rect());
        rule.enabled = false;
        assert!(!s.choose(skip.clone(), std::slice::from_ref(&rule), |_| true, 2));
        assert!(s.choose(skip, &[], |_| true, 3));
        let restore = s.actions(&[], |_| true).pop().unwrap();
        rule.key = "other".into();
        assert!(!s.choose(restore.clone(), &[rule], |_| true, 4));
        s.refresh(true, 5);
        assert!(s.actions(&[], |_| true).is_empty());
        s.refresh(false, 6);
        assert_eq!(s.start(&t.key, &[]), None);
        assert!(!s.choose(restore, &[], |_| true, 7));
        s.judged(Some(("other", "SAMPLE.EXE")));
        assert!(s.actions(&[], |_| true).is_empty());
        s.remove(&t.key);
        assert_eq!(s.start(&t.key, &[]), None);
    }

    #[test]
    fn small_work_area() {
        let t = Layout {
            frame: [352, 182, 320, 240],
            area: [0, 0, 1024, 720],
            ..sample()
        };
        let next = proposal(&t).unwrap();
        assert!(next.width > 320 && next.height > 240);
    }

    #[test]
    fn ordinary_small_windows_can_grow_once_and_large_changes_wait() {
        let t = sample();
        let next = proposal(&t).unwrap();
        assert!(next.width > t.frame[2] && next.height > t.frame[3]);
        let after = Layout {
            frame: coords(next),
            ..t
        };
        assert_eq!(proposal(&after), Ok(next));
        let rect = |width, height| Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        assert!(moderate(rect(1000, 800), rect(850, 760)));
        assert!(!moderate(rect(1000, 800), rect(799, 800)));
        assert!(!moderate(rect(1000, 800), rect(800, 640)));
        assert!(!moderate(rect(100, 200), rect(301, 200)));
    }
}
