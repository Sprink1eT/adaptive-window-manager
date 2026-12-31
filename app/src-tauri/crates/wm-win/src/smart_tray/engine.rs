//! 消息线程只投递命令。匹配、文件和窗口操作都在一个工作线程内串行，撤销按窗口代次区分。
use super::{
    menu::undo::{Offer, Selection},
    recent::{Opening, Recent, UndoTicket},
    resume::{Changes, Consent},
    rule_menu::Pick,
    rules::{self, Rule},
    scope::{Exception, Scope},
    target::{self, current, foreground, Target},
    trials::{Choice, Trials},
};
use crate::{
    window_actions::monotonic_ms,
    window_observation::{ObservationConfig, ObservedWindow, WindowObservationRuntime},
    window_snapshot::WindowIdentity,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Sender},
        Arc, Weak,
    },
    thread,
    time::Instant,
};

pub(super) mod observe;
mod rule_access;

/// 主动试调只有一个明确的完成通知。自动判断不借用这条通道。
pub enum Trial {
    Kept,
    Adjusted(String),
}

pub type Row = super::menu::Row<ObservedWindow>;

pub enum Notice {
    Loaded,
    LoginChanged,
    Menu(Instant, u64, Vec<Exception>, Option<Offer>),
    TrayUndo(&'static str),
    ManagementUndo(crate::tray_session::control::Request, Offer),
    RuleMenu(crate::tray_session::control::Request, Vec<Pick>, Instant),
    RulePrompt(crate::tray_session::control::Request, Pick, Instant),
    ManagementMenu(
        crate::tray_session::control::Request,
        Vec<Exception>,
        Instant,
    ),
    ScopeSeen(u64),
    ExceptionStatus(&'static str),
    State(Vec<Row>, bool, bool, bool, u64, Option<bool>),
    TrialQuestion(String),
    TrialStatus(&'static str),
    Automatic(Weak<Opening>),
    HintWithdrawn,
    Choices(Vec<String>),
    Confirm(String),
    Saved,
    FitDone(Result<Trial, &'static str>),
    UndoFailed(&'static str),
    Undone,
    Problem(&'static str),
    Stopped,
}

struct NewWindow {
    window: ObservedWindow,
    identity: WindowIdentity,
    key: String,
    frame: [i32; 4],
    area: [i32; 4],
    appeared: u64,
    observed: u64,
}

enum Message {
    Menu(Instant, u64, bool),
    UndoLast(UndoTicket, Option<Selection>),
    ManagementUndo(crate::tray_session::control::Request, UndoTicket, Selection),
    Exception(Exception),
    New(NewWindow),
    Gone(ObservedWindow),
    CheckHint(observe::Check),
    Choices,
    Choose(Option<usize>),
    Toggle(String, bool),
    Options(bool, bool),
    UseTrial(String, Choice<ObservedWindow>),
    Touched(ObservedWindow),
    Fit(usize),
    Select(usize),
    Confirm(bool),
    Undo(usize),
    CheckRule(crate::tray_session::control::Request, Pick),
    ApplyRule(crate::tray_session::control::Request, Pick),
    Manage(crate::tray_session::control::Request, Option<Exception>),
    SyncScope,
    BindingsChanged(bool),
    Pause,
    Resume(Consent),
    All(bool),
    Forget(String),
    Stop,
}

pub struct Controller {
    changes: Changes,
    tx: Sender<Message>,
    generation: Arc<AtomicU64>,
}
impl Controller {
    pub fn new(
        watched_pid: u32,
        hosted: bool,
        hotkeys: bool,
        notify: impl Fn(Notice) + Send + 'static,
    ) -> Result<(Self, thread::JoinHandle<()>), &'static str> {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("无法定位本地设置。")?;
        let path = root.join("AdaptiveWM").join("smart-apps-v1.json");
        let (tx, rx) = mpsc::channel();
        let control = Self {
            changes: Changes::default(),
            tx: tx.clone(),
            generation: Arc::new(AtomicU64::new(0)),
        };
        let generation = control.generation.clone();
        let worker = thread::Builder::new()
            .spawn(move || {
                let layouts = match rules::load(&path) {
                    Ok(rows) => rows,
                    Err(msg) => {
                        notify(Notice::Problem(msg));
                        notify(Notice::Stopped);
                        return;
                    }
                };
                let memory = memory::Memory::load(&root, hosted, &layouts);
                let mut state = State {
                    memory,
                    root,
                    path,
                    paused: !layouts.is_empty(),
                    hotkey_failure: false,
                    scope: Scope::default(),
                    trials: Trials::new(),
                    choices: Vec::new(),
                    layouts,
                    active: HashMap::new(),
                    undo: HashMap::new(),
                    recent: Recent::default(),
                    generation,
                    watch: None,
                    tx,
                    watched_pid,
                    notify: Box::new(notify),
                    pending: None,
                    accepted: 0,
                };
                state.load_permissions(hotkeys);
                (state.notify)(Notice::Loaded);
                while let Ok(event) = rx.recv() {
                    if matches!(event, Message::Stop) {
                        break;
                    }
                    let opening = match &event {
                        Message::New(n) => Some(n.window),
                        _ => None,
                    };
                    if let Err(e) = state.dispatch_and_sync(event) {
                        if let Some(window) = opening {
                            state.report_automatic(Err(e.into()), None, None, window);
                        } else {
                            (state.notify)(Notice::Problem(e));
                        }
                    }
                    // 撤销仍要用同一观察器核对窗口代次。最后一项撤销清退后即退订。
                    if state.active.is_empty() && !state.scope.observing() && state.undo.is_empty()
                    {
                        drop(state.watch.take());
                    }
                }
                drop(state.watch.take());
                (state.notify)(Notice::Stopped);
            })
            .map_err(|_| "无法启动适窗工作线程。")?;
        Ok((control, worker))
    }
    fn send(&self, msg: Message) {
        // 排队中的事件不能越过取消、暂停或重新授权。
        let sequence = self
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        if msg.changes_scope() {
            self.changes.invalidate(sequence);
        }
        let _ = self.tx.send(msg);
    }
    pub fn menu(&self, at: Instant, tray: bool) {
        // 只读菜单不变更授权代次，也不打断正在执行的操作。
        let _ = self.tx.send(Message::Menu(at, self.generation(), tray));
    }
    pub fn exception(&self, choice: Exception) {
        self.send(Message::Exception(choice));
    }
    pub fn choices(&self) {
        self.send(Message::Choices);
    }
    pub fn choose(&self, index: Option<usize>) {
        self.send(Message::Choose(index));
    }
    pub fn toggle(&self, key: String, enabled: bool) {
        self.send(Message::Toggle(key, enabled));
    }
    pub fn fit(&self, raw: usize) {
        self.send(Message::Fit(raw));
    }
    pub fn options(&self, less: bool, check: bool) {
        self.send(Message::Options(less, check));
    }
    pub fn use_trial(&self, key: String, choice: Choice<ObservedWindow>) {
        self.send(Message::UseTrial(key, choice));
    }
    pub fn select(&self, raw: usize) {
        self.send(Message::Select(raw));
    }
    pub fn confirm(&self, yes: bool) {
        self.send(Message::Confirm(yes));
    }
    pub fn undo(&self, raw: usize) {
        self.send(Message::Undo(raw));
    }
    pub fn all(&self, yes: bool) {
        self.send(Message::All(yes));
    }
    pub fn forget(&self, key: String) {
        self.send(Message::Forget(key));
    }
    pub fn stop(&self) {
        self.send(Message::Stop);
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Undo {
    original: Target,
    applied: Option<Target>,
    opening: Weak<Opening>,
}

enum Pending {
    Add(Box<Target>),
    Trial(String, ObservedWindow, u64),
}

struct State {
    memory: memory::Memory,
    root: PathBuf,
    path: PathBuf,
    layouts: Vec<Rule>,
    paused: bool,
    hotkey_failure: bool,
    scope: Scope,
    trials: Trials<ObservedWindow>,
    choices: Vec<Target>,
    active: HashMap<String, u64>,
    undo: HashMap<ObservedWindow, Undo>,
    recent: Recent,
    generation: Arc<AtomicU64>,
    accepted: u64,
    watch: Option<WindowObservationRuntime>,
    tx: Sender<Message>,
    watched_pid: u32,
    notify: Box<dyn Fn(Notice)>,
    pending: Option<Pending>,
}

fn public_apps(root: &std::path::Path) -> impl Fn(&str) -> bool {
    let allowed = manage::visible_apps(root);
    move |name| allowed.as_ref().is_ok_and(|check| check(name))
}

impl State {
    fn report_automatic(
        &mut self,
        status: Result<(String, Option<crate::tray_session::UnchangedReason>), String>,
        details: Option<(&str, String)>,
        general_key: Option<&str>,
        window: ObservedWindow,
    ) {
        self.scope
            .judged(general_key.zip(details.as_ref().map(|(name, _)| *name)));
        let record = self.undo.get_mut(&window);
        let completed = status.is_ok();
        let (text, reason) = status.unwrap_or_else(|error| (error, None));
        let outcome = crate::tray_session::AutomaticOutcome::evaluated(
            completed,
            record.as_ref().map(|r| r.applied.is_some()),
            reason,
        );
        let latest = self.recent.replace(outcome, text, details);
        // 回执跟随这一笔撤销，不按名称找窗口，也不强留已被替换的历史结果。
        if let Some(record) = record {
            record.opening = latest.clone();
        }
        (self.notify)(Notice::Automatic(latest));
    }

    fn trial_size(&self, choice: Choice<ObservedWindow>) -> Option<[i32; 2]> {
        let Choice::Offer(id) = choice else {
            return None;
        };
        let [_, _, w, h] = self.undo.get(&id)?.applied.as_ref()?.layout.frame;
        Some([w, h])
    }

    fn report(&self, reset: bool) {
        let rows = self
            .layouts
            .iter()
            .map(|r| {
                let blocked = self.memory.skips(&r.key);
                let button = self.trials.button(r, self.paused || blocked);
                Row {
                    key: r.key.clone(),
                    approved_size: self.trials.approved(&r.key).map_or(r.size, |t| t.rule.size),
                    enabled: r.enabled && !blocked,
                    button,
                    name: r.name.clone(),
                    trial_size: self.trial_size(button.choice),
                }
            })
            .collect();
        (self.notify)(Notice::State(
            rows,
            !self.paused,
            self.scope.approved,
            reset,
            self.accepted,
            self.memory.status(self.paused),
        ));
    }

    fn select(&mut self, t: Target) -> Result<(), &'static str> {
        if self.pending.is_some() {
            return Err("请先完成当前确认。");
        }
        let r = &t.layout;
        let goal = rules::suggest(r)?;
        let current = if goal == r.rect() {
            "暂时保留原样"
        } else if (goal.width, goal.height) == (r.frame[2], r.frame[3]) {
            "只需调整位置"
        } else {
            "建议试试新的尺寸"
        };
        let status = if self.paused {
            "全局暂停中，恢复后才会生效。"
        } else {
            ""
        };
        let text=format!(
            "为 {} 开启新窗口智能适配？\n\n当前 {} × {}，{}。这扇窗不会移动。\n\n\
            允许适窗为同类新窗口重新判断位置，只有再次建议 {} × {} 且显示条件相同时才自动改到该尺寸。其他建议留在面板。{}\n\n\
            只看外框，无法确认内部内容。浏览器不区分网页或账号。授权只存本机，替换该应用原授权。应用可能记住结果。可用“撤销本窗”快捷键恢复。",
            r.name,r.frame[2],r.frame[3],current,goal.width,goal.height,status);
        self.pending = Some(Pending::Add(Box::new(t)));
        (self.notify)(Notice::Confirm(text));
        Ok(())
    }

    fn replace(&mut self, rows: Vec<Rule>, key: &str) -> Result<(), &'static str> {
        self.memory.allow_rule(key)?;
        if !self.paused && rows.iter().any(|r| r.enabled) {
            self.start()?;
        }
        rules::save(&self.path, &rows)?;
        self.memory.confirmed(key);
        self.trials.reset(key);
        self.layouts = rows;
        self.refresh();
        Ok(())
    }

    // 收回授权先在本次会话生效。即使磁盘只读，后续事件和全局恢复也不能重新启用它。
    fn revoke(&mut self, rows: Vec<Rule>, key: &str) -> Result<(), &'static str> {
        self.trials.reset(key);
        self.layouts = rows;
        self.refresh();
        rules::save(&self.path, &self.layouts)
            .map_err(|_| "本次已停用，但未保存到磁盘。重启后请先核对应用列表，再恢复适配。")
    }
    fn refresh(&mut self) {
        self.paused = self.scope.effective_pause(self.paused, &self.layouts);
        self.recent.clear();
        self.active.clear();
        let now = monotonic_ms();
        self.scope.refresh(self.paused, now);
        if !self.paused {
            self.active.extend(
                self.layouts
                    .iter()
                    .filter(|r| r.enabled && !self.memory.skips(&r.key))
                    .map(|r| (r.key.clone(), now)),
            );
        }
        self.report(true);
    }
    fn start(&mut self) -> Result<(), &'static str> {
        if self.watch.is_none() {
            let mut config = ObservationConfig::for_process(self.watched_pid);
            config.local_only_apps = target::exclusions(&self.root)?;
            self.watch = Some(
                WindowObservationRuntime::new(
                    config,
                    Arc::new(observe::Sink {
                        tx: self.tx.clone(),
                        withdrawn: AtomicU64::new(0),
                    }),
                )
                .map_err(|_| "无法启动新窗口观察，未启用。")?,
            );
        }
        Ok(())
    }
    fn dispatch(&mut self, msg: Message) -> Result<(), &'static str> {
        match msg {
            Message::CheckRule(r, p) => return self.prompt_rule(r, p),
            Message::New(n) => return self.opened(n),
            Message::Manage(request, choice) => return self.manage(request, choice),
            Message::SyncScope => {
                self.report(false);
                return Ok(());
            }
            Message::Menu(at, asked, tray) => {
                if asked == self.accepted && self.pending.is_none() {
                    let actions = self.scope.actions(&self.layouts, public_apps(&self.root));
                    let undo = if tray { self.undo_offer() } else { None };
                    (self.notify)(Notice::Menu(at, asked, actions, undo));
                }
                return Ok(());
            }
            Message::Gone(w) => {
                self.remove_undo(w);
                return Ok(());
            }
            Message::CheckHint(check) => {
                self.check_hint(check);
                return Ok(());
            }
            Message::Touched(w) => {
                self.withdraw_hint(w);
                self.discard_sample(w);
                return Ok(());
            }
            _ => self.accepted = self.accepted.wrapping_add(1),
        }
        match msg {
            Message::Exception(action) => {
                let restore = action.restore;
                let public = public_apps(&self.root);
                let changed = self.pending.is_none()
                    && !self.paused
                    && self.generation.load(Ordering::Acquire) == self.accepted
                    && self
                        .scope
                        .choose(action, &self.layouts, public, monotonic_ms());
                (self.notify)(Notice::ExceptionStatus(if !changed {
                    "最近结果或设置已变化，请重新打开菜单。"
                } else if restore {
                    "已恢复。从这款应用的下一个新窗口开始判断。"
                } else {
                    "本次运行将跳过这款应用的新窗口。可在首页或托盘恢复。"
                }));
            }
            Message::Choices => {
                self.choices = target::choices(&self.root);
                if self.choices.is_empty() {
                    return Err("没有找到可添加的普通主窗口。请先打开应用并退出最大化。");
                }
                (self.notify)(Notice::Choices(
                    self.choices
                        .iter()
                        .map(|t| {
                            format!(
                                "{}    {} × {}",
                                t.layout.name, t.layout.frame[2], t.layout.frame[3]
                            )
                        })
                        .collect(),
                ));
            }
            Message::Choose(index) => {
                let choices = std::mem::take(&mut self.choices);
                if let Some(t) = index.and_then(|i| choices.into_iter().nth(i)) {
                    if current(t.raw, &self.root, false)? != t {
                        return Err("选择的窗口已变化，请重新添加。");
                    }
                    self.select(t)?;
                }
            }
            Message::Select(raw) => {
                let t = current(raw, &self.root, false)?;
                if foreground() != raw {
                    return Err("已切换窗口，请在想添加的窗口再试。");
                }
                self.select(t)?;
            }
            Message::Confirm(yes) => {
                let t = match self.pending.take() {
                    Some(Pending::Add(t)) => *t,
                    Some(Pending::Trial(key, id, asked)) => {
                        self.confirm_trial(&key, id, asked, yes);
                        return Ok(());
                    }
                    None => return Ok(()),
                };
                if !yes {
                    return Ok(());
                }
                if current(t.raw, &self.root, false)? != t {
                    return Err("确认时窗口已变化，未授权。");
                }
                let mut rows = self.layouts.clone();
                rows.retain(|r| r.key != t.layout.key);
                rows.push(Rule::approved(&t.layout, rules::suggest(&t.layout)?));
                self.replace(rows, &t.layout.key)?;
                (self.notify)(Notice::Saved);
            }
            Message::ApplyRule(r, p) => self.finish_rule(r, p),
            Message::All(yes) => self.change_global(yes)?,
            Message::BindingsChanged(failed) => self.bindings_changed(failed)?,
            Message::Pause => self.pause_all()?,
            Message::Resume(consent) => self.resume(consent)?,
            Message::Toggle(key, enabled) => {
                let mut rows = self.layouts.clone();
                if let Some(row) = rows.iter_mut().find(|r| r.key == key) {
                    row.enabled = enabled;
                    if enabled {
                        self.replace(rows, &key)?;
                    } else {
                        self.revoke(rows, &key)?;
                    }
                }
            }
            Message::Forget(key) => {
                self.scope.remove(&key);
                let mut rows = self.layouts.clone();
                rows.retain(|r| r.key != key);
                self.revoke(rows, &key)?;
            }
            Message::UseTrial(key, choice) => self.request_trial(key, choice),
            Message::Fit(raw) => {
                let result = self.fit(raw);
                (self.notify)(Notice::FitDone(result));
            }
            Message::Options(less, check) => {
                if self.trials.options(less, check) {
                    self.refresh();
                } else {
                    self.report(false);
                }
            }
            Message::ManagementUndo(request, ticket, selection) => {
                self.apply_management_undo(request, ticket, selection)
            }
            Message::UndoLast(ticket, selection) => {
                let status = match self.undo_last(ticket, selection) {
                    Ok(()) => "已撤销上次自动调整。",
                    Err(msg) => msg,
                };
                (self.notify)(Notice::TrayUndo(status));
            }
            Message::Undo(raw) => {
                if let Err(msg) = self.restore(raw) {
                    (self.notify)(Notice::UndoFailed(msg))
                }
            }
            _ => {}
        }
        Ok(())
    }
}

mod adjust;
mod confirm;
mod manage;
mod memory;
mod resume;
mod tray_undo;
