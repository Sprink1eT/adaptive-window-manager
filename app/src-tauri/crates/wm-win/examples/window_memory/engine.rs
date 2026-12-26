//! 消息线程只投递命令。匹配、文件和窗口操作都在一个工作线程内串行，撤销按窗口代次区分。
use super::{
    rules::{self, Layout},
    target::{self, current, foreground, Effect, Permit, Target},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Sender},
        Arc,
    },
    thread,
};
use wm_core::auto_fit_policy::{DisplayState, NewWindowOrigin};
use wm_win::{
    window_actions::monotonic_ms,
    window_observation::{
        ObservationConfig, ObservationEvent, ObservationSink, ObservedWindow,
        WindowObservationRuntime,
    },
    window_snapshot::WindowIdentity,
};

pub enum Notice {
    State(Vec<(String, String)>, bool),
    Confirm(String),
    Saved,
    Applied,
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
        let path = root.join("AdaptiveWM").join("approved-layouts-v1.json");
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
                    layouts,
                    active: HashMap::new(),
                    undo: HashMap::new(),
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
                    if let Err(e) = state.dispatch(event) {
                        (state.notify)(Notice::Problem(e));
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
    layouts: Vec<Layout>,
    active: HashMap<String, u64>,
    undo: HashMap<ObservedWindow, Undo>,
    generation: Arc<AtomicU64>,
    accepted: u64,
    watch: Option<WindowObservationRuntime>,
    tx: Sender<Message>,
    watched_pid: u32,
    notify: Box<dyn Fn(Notice)>,
    pending: Option<Target>,
}

impl State {
    fn report(&self) {
        let rows = self
            .layouts
            .iter()
            .map(|r| {
                let state = if self.active.contains_key(&r.key) {
                    "已启用"
                } else {
                    "已暂停"
                };
                (
                    r.key.clone(),
                    format!(
                        "{}     {}     {} × {}     {}%",
                        state,
                        r.name,
                        r.frame[2],
                        r.frame[3],
                        (r.dpi * 100 + 48) / 96
                    ),
                )
            })
            .collect();
        (self.notify)(Notice::State(rows, !self.active.is_empty()));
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
            Message::Select(raw) => {
                if self.pending.is_some() {
                    return Ok(());
                }
                let t = current(raw, &self.root, false)?;
                if foreground() != raw {
                    return Err("已切换窗口，请在想记住的窗口再试。");
                }
                let r = &t.layout;
                let replace = if self.layouts.iter().any(|l| l.key == r.key) {
                    "会替换这个应用之前记住的布局。"
                } else {
                    ""
                };
                let text=format!("为 {} 记住当前大小和位置？\n\n{} × {} 像素，系统缩放 {}%。{}\n只在同一显示条件下，自动调整这款应用同类的新主窗口。浏览器按整款应用匹配，无法区分网页或用户配置。\n\n程序名、应用标识、窗口类别和屏幕布局仅存在本机。应用可能自行记住调整结果。在新窗按 Ctrl + Shift + F9 可撤销。",r.name,r.frame[2],r.frame[3],(r.dpi*100+48)/96,replace);
                self.pending = Some(t);
                (self.notify)(Notice::Confirm(text));
            }
            Message::Confirm(yes) => {
                let Some(t) = self.pending.take() else {
                    return Ok(());
                };
                if !yes {
                    return Ok(());
                }
                if current(t.raw, &self.root, false)? != t {
                    return Err("确认时窗口已变化，未记住。");
                }
                self.start()?;
                let mut rows = self.layouts.clone();
                rows.retain(|r| r.key != t.layout.key);
                rows.push(t.layout.clone());
                rules::save(&self.path, &rows)?;
                self.layouts = rows;
                self.active.insert(t.layout.key, monotonic_ms());
                self.report();
                (self.notify)(Notice::Saved);
            }
            Message::Enable(yes) => {
                if yes {
                    if self.layouts.is_empty() {
                        return Err("请先选择一个应用。");
                    }
                    self.start()?;
                    let now = monotonic_ms();
                    self.active
                        .extend(self.layouts.iter().map(|l| (l.key.clone(), now)));
                } else {
                    self.active.clear();
                }
                self.report();
            }
            Message::Forget(key) => {
                self.active.remove(&key);
                let mut rows = self.layouts.clone();
                rows.retain(|r| r.key != key);
                let result = rules::save(&self.path, &rows);
                if result.is_ok() {
                    self.layouts = rows;
                }
                self.report();
                result?;
            }
            Message::Undo(raw) => return self.restore(raw),
            _ => {}
        }
        Ok(())
    }

    fn opened(&mut self, n: NewWindow) -> Result<(), &'static str> {
        let Some(&enabled) = self.active.get(&n.key) else {
            return Ok(());
        };
        let Some(runtime) = &self.watch else {
            return Ok(());
        };
        if self.pending.is_some()
            || self.undo.contains_key(&n.window)
            || !rules::fresh(enabled, n.appeared, n.observed, monotonic_ms())
        {
            return Ok(());
        }
        // 新建事件可能先于应用自己的首次排版和激活，等它安定后再比对发现时的外框。
        thread::sleep(std::time::Duration::from_millis(60));
        let raw = foreground();
        let Ok(original) = current(raw, &self.root, true) else {
            return Ok(());
        };
        if original.snap.identity != n.identity
            || original.layout.key != n.key
            || original.layout.frame != n.frame
            || original.layout.area != n.area
        {
            return Ok(());
        }
        let Some(saved) = self.layouts.iter().find(|l| l.fits(&original.layout)) else {
            return Ok(());
        };
        // 已经在打开时用上了喜欢的尺寸，就不会显示成功、制造记录或再次移动。
        let goal = saved.rect();
        let permit = Permit {
            runtime,
            instance: n.window,
            root: &self.root,
            generation: self.accepted,
            control: &self.generation,
            timing: Some((enabled, n.appeared, n.observed)),
        };
        let entry = self.undo.entry(n.window).or_insert(Undo {
            original,
            applied: None,
        });
        match permit.apply(&entry.original, goal) {
            Effect::Skipped => {
                self.undo.remove(&n.window);
            }
            Effect::Uncertain => {
                self.undo.remove(&n.window);
                return Err("无法核实最终位置，已停止。请检查该窗口。");
            }
            Effect::Pending(after) => {
                entry.applied = Some(*after);
                return Err("尚未确认最终位置。可在原窗口按 Ctrl + Shift + F9 核对并撤销。");
            }
            Effect::Changed(after) => {
                let exact = after.layout.rect() == goal;
                entry.applied = Some(*after);
                if !exact {
                    return Err("应用只接受了部分调整，可在该窗口按 Ctrl + Shift + F9 撤销。");
                }
                (self.notify)(Notice::Applied);
            }
        }
        Ok(())
    }

    fn restore(&mut self, raw: usize) -> Result<(), &'static str> {
        let Some(runtime) = &self.watch else {
            return Err("还没有可撤销的调整。");
        };
        let now = current(raw, &self.root, false)?;
        let Some((&instance, record)) = self
            .undo
            .iter_mut()
            .find(|(_, r)| r.original.snap.identity == now.snap.identity)
        else {
            return Err("当前窗口没有可撤销的调整。");
        };
        if record.applied.as_ref() != Some(&now) || foreground() != raw {
            return Err("窗口已变化或状态不明，未覆盖当前布局。");
        }
        let permit = Permit {
            runtime,
            instance,
            root: &self.root,
            generation: self.accepted,
            control: &self.generation,
            timing: None,
        };
        let goal = record.original.layout.rect();
        match permit.apply(&now, goal) {
            Effect::Changed(after) if *after == record.original => {
                self.undo.remove(&instance);
                (self.notify)(Notice::Undone);
                Ok(())
            }
            Effect::Skipped => Err("未执行撤销。请确认当前窗口未改变，再试一次。"),
            _ => {
                self.undo.remove(&instance);
                Err("未确认完全恢复，已停止。")
            }
        }
    }
}
