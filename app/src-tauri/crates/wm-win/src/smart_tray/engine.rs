//! 消息线程只投递命令。匹配、文件和窗口操作都在一个工作线程内串行，撤销按窗口代次区分。
use super::{
    recent::{Opening, Recent},
    rules::{self, Rule},
    target::{self, current, foreground, Target},
};
use crate::{
    window_actions::monotonic_ms,
    window_observation::{
        ObservationConfig, ObservationEvent, ObservationSink, ObservedWindow,
        WindowObservationRuntime,
    },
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
};
use wm_core::auto_fit_policy::{DisplayState, NewWindowOrigin};

/// 主动试调只有一个明确的完成通知。自动判断不借用这条通道。
pub enum Trial {
    Kept,
    Adjusted(String),
}

pub enum Notice {
    State(Vec<(String, String, bool)>, bool),
    Automatic(Weak<Opening>),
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
    New(NewWindow),
    Gone(ObservedWindow),
    Choices,
    Choose(Option<usize>),
    Toggle(String, bool),
    CheckMinimum(bool),
    Fit { raw: usize, less_resize: bool },
    Select(usize),
    Confirm(bool),
    Undo(usize),
    Enable(bool),
    Forget(String),
    Stop,
}

struct Sink(Sender<Message>);
impl ObservationSink for Sink {
    fn on_observation(&self, event: &ObservationEvent) {
        match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key: Some(key),
                display_state: DisplayState::Normal,
                origin: NewWindowOrigin::NewlyAppeared,
                rect: Some(rect),
                work_area: Some(area),
                appeared_at_ms,
                observed_at_ms,
                ..
            } => {
                let _ = self.0.send(Message::New(NewWindow {
                    window: *window,
                    identity: *identity,
                    key: key.as_str().to_owned(),
                    frame: rules::coords(*rect),
                    area: rules::coords(*area),
                    appeared: *appeared_at_ms,
                    observed: *observed_at_ms,
                }));
            }
            ObservationEvent::WindowDestroyed { window } => {
                let _ = self.0.send(Message::Gone(*window));
            }
            _ => {}
        }
    }
}

pub struct Controller {
    tx: Sender<Message>,
    generation: Arc<AtomicU64>,
}
impl Controller {
    pub fn new(
        watched_pid: u32,
        notify: impl Fn(Notice) + Send + 'static,
    ) -> Result<Self, &'static str> {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("无法定位本地设置。")?;
        let path = root.join("AdaptiveWM").join("smart-apps-v1.json");
        let (tx, rx) = mpsc::channel();
        let control = Self {
            tx: tx.clone(),
            generation: Arc::new(AtomicU64::new(0)),
        };
        let generation = control.generation.clone();
        thread::Builder::new()
            .spawn(move || {
                let layouts = match rules::load(&path) {
                    Ok(rows) => rows,
                    Err(msg) => {
                        notify(Notice::Problem(msg));
                        notify(Notice::Stopped);
                        return;
                    }
                };
                let mut state = State {
                    root,
                    path,
                    paused: !layouts.is_empty(),
                    check_minimum: false,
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
                state.report();
                while let Ok(event) = rx.recv() {
                    if matches!(event, Message::Stop) {
                        break;
                    }
                    let automatic = matches!(event, Message::New(_));
                    if let Err(e) = state.dispatch(event) {
                        if automatic {
                            state.report_automatic(e.into(), None);
                        } else {
                            (state.notify)(Notice::Problem(e));
                        }
                    }
                    // 撤销仍要用同一观察器核对窗口代次。最后一项撤销清退后即退订。
                    if state.active.is_empty() && state.undo.is_empty() {
                        drop(state.watch.take());
                    }
                }
                drop(state.watch.take());
                (state.notify)(Notice::Stopped);
            })
            .map_err(|_| "无法启动适窗工作线程。")?;
        Ok(control)
    }
    fn send(&self, msg: Message) {
        // 排队中的事件不能越过取消、暂停或重新授权。
        self.generation.fetch_add(1, Ordering::AcqRel);
        let _ = self.tx.send(msg);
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
    pub fn fit(&self, raw: usize, less_resize: bool) {
        self.send(Message::Fit { raw, less_resize });
    }
    pub fn check_minimum(&self, enabled: bool) {
        // 和暂停一样，开关变化立即使在途操作失效，排队动作不能沿用旧选择。
        self.send(Message::CheckMinimum(enabled));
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
    pub fn enable(&self, yes: bool) {
        self.send(Message::Enable(yes));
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
}

struct State {
    root: PathBuf,
    path: PathBuf,
    layouts: Vec<Rule>,
    paused: bool,
    check_minimum: bool,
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
    pending: Option<Target>,
}

impl State {
    fn report_automatic(&mut self, status: String, details: Option<(&str, String)>) {
        let latest = self.recent.replace(status, details);
        (self.notify)(Notice::Automatic(latest));
    }

    fn report(&self) {
        let rows = self
            .layouts
            .iter()
            .map(|r| {
                let state = if !r.enabled {
                    "已停用"
                } else if self.paused {
                    "待恢复"
                } else {
                    "智能适配"
                };
                (
                    r.key.clone(),
                    format!(
                        "{state}       {}       已认可 {} × {}",
                        r.name, r.size[0], r.size[1]
                    ),
                    r.enabled,
                )
            })
            .collect();
        (self.notify)(Notice::State(rows, !self.paused));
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
        self.pending = Some(t);
        (self.notify)(Notice::Confirm(text));
        Ok(())
    }

    fn replace(&mut self, rows: Vec<Rule>) -> Result<(), &'static str> {
        if !self.paused && rows.iter().any(|r| r.enabled) {
            self.start()?;
        }
        rules::save(&self.path, &rows)?;
        self.layouts = rows;
        self.refresh();
        Ok(())
    }

    // 收回授权先在本次会话生效。即使磁盘只读，后续事件和全局恢复也不能重新启用它。
    fn revoke(&mut self, rows: Vec<Rule>) -> Result<(), &'static str> {
        self.layouts = rows;
        self.refresh();
        rules::save(&self.path, &self.layouts)
            .map_err(|_| "本次已停用，但未保存到磁盘。重启后请先核对应用列表，再恢复适配。")
    }
    fn refresh(&mut self) {
        self.recent.clear();
        self.active.clear();
        if !self.paused {
            let now = monotonic_ms();
            self.active.extend(
                self.layouts
                    .iter()
                    .filter(|r| r.enabled)
                    .map(|r| (r.key.clone(), now)),
            );
        }
        self.report();
    }
    fn start(&mut self) -> Result<(), &'static str> {
        if self.watch.is_none() {
            let mut config = ObservationConfig::for_process(self.watched_pid);
            config.local_only_apps = target::exclusions(&self.root)?;
            self.watch = Some(
                WindowObservationRuntime::new(config, Arc::new(Sink(self.tx.clone())))
                    .map_err(|_| "无法启动新窗口观察，未启用。")?,
            );
        }
        Ok(())
    }
    fn dispatch(&mut self, msg: Message) -> Result<(), &'static str> {
        match msg {
            Message::New(n) => return self.opened(n),
            Message::Gone(w) => {
                self.undo.remove(&w);
                return Ok(());
            }
            _ => self.accepted = self.accepted.wrapping_add(1),
        }
        match msg {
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
                let Some(t) = self.pending.take() else {
                    return Ok(());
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
                self.replace(rows)?;
                (self.notify)(Notice::Saved);
            }
            Message::Enable(yes) => {
                if yes && self.layouts.iter().any(|r| r.enabled) {
                    self.start()?;
                }
                self.paused = !yes;
                self.refresh();
            }
            Message::Toggle(key, enabled) => {
                let mut rows = self.layouts.clone();
                if let Some(row) = rows.iter_mut().find(|r| r.key == key) {
                    row.enabled = enabled;
                    if enabled {
                        self.replace(rows)?;
                    } else {
                        self.revoke(rows)?;
                    }
                }
            }
            Message::Forget(key) => {
                let mut rows = self.layouts.clone();
                rows.retain(|r| r.key != key);
                self.revoke(rows)?;
            }
            Message::Fit { raw, less_resize } => {
                let result = self.fit(raw, less_resize);
                (self.notify)(Notice::FitDone(result));
            }
            Message::CheckMinimum(enabled) => self.check_minimum = enabled,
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
