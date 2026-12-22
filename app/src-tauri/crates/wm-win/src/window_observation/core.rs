//! 观察状态机：种子基线、出现归类、手动周期与几何来源判定（纯状态逻辑，
//! 平台调用全走 `ObservationApi` 后端面，Fake 替身可全覆盖分支）。
//!
//! 不变量：`active` 以原始句柄数值为键（仅 crate 内流转，不进公开类型）；
//! 同一槽位销毁后代次只增不减；任何一门未通过都登记该实例（防重复通知
//! 改判）但绝不产出新窗/手动完成事件。
use std::collections::{HashMap, HashSet};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::{NewWindowOrigin, WaitInteractionState, WindowId};
use wm_core::frame_geometry::Rect;

use super::fit_write_mark::FitWriteMark;
use super::types::{ObservationApi, ObservationEvent, ObservationSkipReason, WinEventKind};
use super::{AppKey, ObservationConfig, ObservedWindow};
use crate::window_snapshot::{SnapshotError, WindowIdentity};

/// 对象自身（`OBJID_WINDOW`）与子对象自身（`CHILDID_SELF`）的系统常量值。
/// 不启用 `Win32_UI_Accessibility` 时本地命名，避免为两个常量开 feature。
const OBJID_WINDOW: i32 = 0;
const CHILDID_SELF: i32 = 0;

/// 跟踪中的窗口实例（内部态；公开引用只经 `ObservedWindow` 出去）。
#[derive(Clone)]
pub(super) struct TrackedWindow {
    pub(super) window_id: WindowId,
    pub(super) token: u64,
    pub(super) generation: u64,
    pub(super) identity: Option<WindowIdentity>,
    pub(super) app_key: Option<AppKey>,
    pub(super) known_existing: bool,
    pub(super) announced_new: bool,
    pub(super) hidden: bool,
    pub(super) launch_wait: Option<super::launch::LaunchWait>,
    pub(super) hidden_create_at: Option<u64>,
    pub(super) move_started_at_ms: u64,
    pub(super) in_move_size: bool,
    pub(super) move_tainted_programmatic: bool,
    pub(super) move_start_rect: Option<Rect>,
    pub(super) manual: Option<Box<super::manual_sample::SampleCycle>>,
    pub(super) last_rect: Option<Rect>,
    pub(super) programmatic_until_ms: u64,
    pub(super) fit_write_marks: Vec<FitWriteMark>,
    pub(super) wait_tracking: bool,
    pub(super) wait_baseline_tick: Option<u32>,
    pub(super) wait_movesize_seen: bool,
}

/// 观察核心：单线程状态机（运行时只在消息线程调用，Fake 测试同理）。
pub struct ObservationCore<A: ObservationApi> {
    pub(super) config: ObservationConfig,
    /// `pub(super)` 仅为同模块树内测试替身注入/调参留通道，不对外公开。
    pub(super) api: A,
    pub(super) active: HashMap<usize, TrackedWindow>,
    pub(super) generation_by_slot: HashMap<usize, u64>,
    unverified_baseline: HashSet<usize>,
    pub(super) next_serial: u64,
    pub(super) seeded: bool,
    pub(super) learning_session: Option<super::ManualPreferenceSession>,
    pub(super) started_at_ms: u64,
    pub(super) timer_needed: bool,
}

impl<A: ObservationApi> ObservationCore<A> {
    /// 新建核心（尚未种子；运行时在装钩子后、泵消息前调用 `seed_baseline`）。
    pub fn new(config: ObservationConfig, api: A) -> Self {
        let started_at_ms = api.tick_ms();
        Self {
            config,
            api,
            active: HashMap::new(),
            generation_by_slot: HashMap::new(),
            unverified_baseline: HashSet::new(),
            next_serial: 1,
            seeded: false,
            learning_session: None,
            started_at_ms,
            timer_needed: false,
        }
    }

    /// 种子基线：枚举当前顶层窗口登记为已有窗，失败者记入未核实基线（永不追认新窗）。
    /// 必须在钩子生效后、首批事件处理前调用，以关闭「装钩到枚举」窗口的竞态。
    pub fn seed_baseline(&mut self) {
        if self.seeded {
            return;
        }
        self.seeded = true;
        for hwnd in self.api.top_level_windows() {
            let raw = raw_hwnd(hwnd);
            if self.active.contains_key(&raw) {
                continue;
            }
            if !self.matches_watched_pid(hwnd) {
                continue;
            }
            match self.api.snapshot(hwnd) {
                Ok(snapshot) => {
                    let rect = super::gate::rect_visible(&snapshot);
                    self.insert_tracked(hwnd, Some(snapshot.identity), None, true, false, rect);
                    if !self.api.is_visible(hwnd) {
                        if let Some(tracked) = self.active.get_mut(&raw) {
                            tracked.hidden = true;
                        }
                    }
                }
                Err(_) => {
                    self.unverified_baseline.insert(raw);
                    self.note_slot_generation(raw);
                }
            }
        }
    }

    /// 原始钩子回调入口：只认窗口对象自身通知，其余（子对象、非窗口对象）忽略。
    pub fn handle_raw_event(
        &mut self,
        event_id: u32,
        hwnd: HWND,
        object_id: i32,
        child_id: i32,
    ) -> Vec<ObservationEvent> {
        if hwnd.0.is_null() || object_id != OBJID_WINDOW || child_id != CHILDID_SELF {
            return Vec::new();
        }
        self.handle_win_event(WinEventKind::from_event_id(event_id), hwnd)
    }

    pub(super) fn dispatch_timed(
        &mut self,
        event: u32,
        hwnd: HWND,
        object: i32,
        child: i32,
        stamp: u32,
    ) -> (Vec<ObservationEvent>, Option<super::PendingManualSample>) {
        if hwnd.0.is_null() || object != OBJID_WINDOW || child != CHILDID_SELF {
            return (Vec::new(), None);
        }
        let kind = WinEventKind::from_event_id(event);
        let mut sample = None;
        self.arm_learning(hwnd, kind);
        let enabled = self.sampling_enabled(hwnd);
        let output = enabled.then_some(&mut sample);
        let events = self.dispatch(kind, hwnd, Some(stamp), output);
        let pending = if enabled {
            self.update_session(hwnd, kind, &events, sample)
        } else {
            None
        };
        (events, pending)
    }

    /// 归一事件入口（运行时与测试共用同一状态机）。
    pub fn handle_win_event(&mut self, kind: WinEventKind, hwnd: HWND) -> Vec<ObservationEvent> {
        self.dispatch(kind, hwnd, None, None)
    }

    pub(super) fn dispatch(
        &mut self,
        kind: WinEventKind,
        hwnd: HWND,
        stamp: Option<u32>,
        sample: Option<&mut Option<super::ManualSample>>,
    ) -> Vec<ObservationEvent> {
        if hwnd.0.is_null() {
            return Vec::new();
        }
        if kind != WinEventKind::Destroyed && !self.matches_watched_pid_loose(hwnd) {
            self.reset_sampling(hwnd);
            return Vec::new();
        }
        if sample.is_none() || matches!(kind, WinEventKind::Hidden | WinEventKind::Shown) {
            self.cancel_sample(hwnd);
        }
        let now_ms = self.api.tick_ms();
        match kind {
            WinEventKind::Created => self.on_created(hwnd, now_ms, stamp),
            WinEventKind::Destroyed => self.on_destroyed(hwnd),
            WinEventKind::Shown => self.on_shown(hwnd, now_ms),
            WinEventKind::Hidden => self.on_hidden(hwnd),
            WinEventKind::LocationChanged => self.on_location_changed(hwnd, now_ms),
            WinEventKind::MoveSizeStart => {
                self.on_move_size_start(hwnd, now_ms, stamp, sample.is_some())
            }
            WinEventKind::MoveSizeEnd => self.on_move_size_end(hwnd, now_ms, sample),
            WinEventKind::Reordered | WinEventKind::Other => Vec::new(),
        }
    }

    pub(super) fn mark_if_idle(
        &mut self,
        window: &ObservedWindow,
        cancelled: Arc<AtomicBool>,
    ) -> bool {
        if cancelled.load(Ordering::Acquire)
            || self.wait_interaction_state(window) != WaitInteractionState::NoInteraction
        {
            return false;
        }
        let now_ms = self.api.tick_ms();
        for tracked in self.active.values_mut() {
            if tracked.window_id == window.window_id && tracked.generation == window.generation {
                tracked.hidden_create_at = None;
                tracked.launch_wait = None;
                tracked.fit_write_marks.retain(|mark| {
                    mark.active() && (mark.overlaps_move || mark.until_ms >= now_ms)
                });
                tracked.fit_write_marks.push(FitWriteMark {
                    cancelled,
                    until_ms: now_ms.saturating_add(self.config.programmatic_suppress_ms),
                    overlaps_move: tracked.in_move_size,
                });
                return true;
            }
        }
        false
    }

    /// 自写保护：本进程即将程序性写入该窗时先登记（返回是否找到实例）。
    /// 监督期内几何变化归 `Programmatic`，且与手动周期重叠时整轮手动作废。
    pub fn mark_programmatic_write(&mut self, window: &ObservedWindow) -> bool {
        let now_ms = self.api.tick_ms();
        let until = now_ms.saturating_add(self.config.programmatic_suppress_ms);
        for tracked in self.active.values_mut() {
            if tracked.window_id == window.window_id && tracked.generation == window.generation {
                apply_programmatic_mark(tracked, until);
                return true;
            }
        }
        false
    }

    /// 按已核实身份登记自写保护（撤销/写入路径不持有观察序列号时用，
    /// #168 返修）：与按窗口引用同一语义，找不到实例返回 `false`。
    pub fn mark_programmatic_write_by_identity(&mut self, identity: &WindowIdentity) -> bool {
        let now_ms = self.api.tick_ms();
        let until = now_ms.saturating_add(self.config.programmatic_suppress_ms);
        for tracked in self.active.values_mut() {
            if tracked.identity == Some(*identity) {
                apply_programmatic_mark(tracked, until);
                return true;
            }
        }
        false
    }

    /// 等待期交互复核：发现期基线后输入时间戳推进或出现 MOVESIZESTART 即 `Observed`；
    /// 基线/现值不可得、实例不认识一律 `Unknown`（失败关闭，由上层跳过写入）。
    pub fn wait_interaction_state(&self, window: &ObservedWindow) -> WaitInteractionState {
        let tracked = match self.find(window) {
            Some(tracked) => tracked,
            None => return WaitInteractionState::Unknown,
        };
        if !tracked.wait_tracking {
            return WaitInteractionState::Unknown;
        }
        if tracked.wait_movesize_seen {
            return WaitInteractionState::Observed;
        }
        let (Some(baseline), Some(current)) =
            (tracked.wait_baseline_tick, self.api.last_input_tick())
        else {
            return WaitInteractionState::Unknown;
        };
        if current != baseline {
            WaitInteractionState::Observed
        } else {
            WaitInteractionState::NoInteraction
        }
    }

    /// 清理一个实例的登记（上层确认关闭后调用；销毁事件已自动清理时为空操作）。
    pub fn forget(&mut self, window: &ObservedWindow) {
        self.active.retain(|_, tracked| {
            tracked.window_id != window.window_id || tracked.generation != window.generation
        });
    }

    fn find(&self, window: &ObservedWindow) -> Option<&TrackedWindow> {
        self.active.values().find(|tracked| {
            tracked.window_id == window.window_id && tracked.generation == window.generation
        })
    }

    pub(super) fn tracked_cloned(&self, hwnd: HWND) -> Option<TrackedWindow> {
        self.active.get(&raw_hwnd(hwnd)).cloned()
    }

    fn matches_watched_pid(&self, hwnd: HWND) -> bool {
        self.config.watched_process_id == 0
            || self.api.owner_pid(hwnd) == self.config.watched_process_id
    }

    /// 宽松过滤：取不到 PID 时放行让快照裁决（刚销毁的窗口 PID 常已不可得）。
    fn matches_watched_pid_loose(&self, hwnd: HWND) -> bool {
        if self.config.watched_process_id == 0 {
            return true;
        }
        let pid = self.api.owner_pid(hwnd);
        pid == 0 || pid == self.config.watched_process_id
    }

    fn on_created(
        &mut self,
        hwnd: HWND,
        now_ms: u64,
        created: Option<u32>,
    ) -> Vec<ObservationEvent> {
        let initial_input_tick = self.api.last_input_tick();
        let raw = raw_hwnd(hwnd);
        if let Some(tracked) = self.tracked_cloned(hwnd) {
            return self.on_created_tracked(hwnd, tracked, now_ms, initial_input_tick, created);
        }
        if self.unverified_baseline.contains(&raw) {
            return vec![skipped(None, ObservationSkipReason::ExistingAtStartup)];
        }
        self.attempt_new_window(hwnd, now_ms, initial_input_tick, created)
    }

    /// 已登记槽位又收到 CREATE：先复核身份，漂移即「销毁被漏收、同槽重建」，
    /// 退役旧实例并按新窗尝试；未漂移则按既有/重复通知跳过。
    fn on_created_tracked(
        &mut self,
        hwnd: HWND,
        tracked: TrackedWindow,
        now_ms: u64,
        initial_input_tick: Option<u32>,
        created: Option<u32>,
    ) -> Vec<ObservationEvent> {
        if let Some(current) = self.active.get_mut(&raw_hwnd(hwnd)) {
            current.manual = None;
            current.hidden_create_at = None;
            current.launch_wait = None;
            current.wait_tracking = false;
        }
        match self.api.snapshot(hwnd) {
            Ok(snapshot)
                if tracked
                    .identity
                    .is_some_and(|identity| identity != snapshot.identity) =>
            {
                self.active.remove(&raw_hwnd(hwnd));
                let mut events = vec![ObservationEvent::WindowDestroyed {
                    window: tracked.observed(),
                }];
                events.extend(self.attempt_new_window(hwnd, now_ms, initial_input_tick, created));
                events
            }
            Ok(_) => {
                let reason = if tracked.announced_new {
                    ObservationSkipReason::DuplicateEvent
                } else {
                    ObservationSkipReason::ExistingAtStartup
                };
                vec![skipped(Some(tracked.observed()), reason)]
            }
            Err(SnapshotError::WindowGone) => {
                vec![skipped(
                    Some(tracked.observed()),
                    ObservationSkipReason::InvalidWindow,
                )]
            }
            Err(_) => vec![skipped(
                Some(tracked.observed()),
                ObservationSkipReason::IdentityUnverifiable,
            )],
        }
    }

    fn on_shown(&mut self, hwnd: HWND, _now_ms: u64) -> Vec<ObservationEvent> {
        let raw = raw_hwnd(hwnd);
        if let Some(tracked) = self.tracked_cloned(hwnd) {
            if let Some(appeared_at_ms) = tracked.hidden_create_at {
                return self.first_show(hwnd, tracked, appeared_at_ms);
            }
            let reason = if tracked.hidden {
                if let Some(current) = self.active.get_mut(&raw) {
                    current.hidden = false;
                }
                ObservationSkipReason::ReshownExistingWindow
            } else if tracked.known_existing && !tracked.announced_new {
                ObservationSkipReason::ExistingAtStartup
            } else {
                ObservationSkipReason::DuplicateEvent
            };
            return vec![skipped(Some(tracked.observed()), reason)];
        }
        if self.unverified_baseline.contains(&raw) {
            return vec![skipped(None, ObservationSkipReason::ExistingAtStartup)];
        }
        // 未见 CREATE 的 SHOW 无法证明刚出现（可能建于钩子生效前）：登记为已有窗并跳过。
        match self.api.snapshot(hwnd) {
            Ok(snapshot) => {
                let rect = super::gate::rect_visible(&snapshot);
                let window =
                    self.insert_tracked(hwnd, Some(snapshot.identity), None, true, false, rect);
                vec![skipped(Some(window), ObservationSkipReason::UnknownOrigin)]
            }
            Err(error) => vec![skipped(None, super::gate::map_snapshot_error(&error))],
        }
    }

    /// 第一次 SHOW 无条件消费资格，失败后不再追认。
    pub(super) fn first_show(
        &mut self,
        hwnd: HWND,
        tracked: TrackedWindow,
        appeared_at_ms: u64,
    ) -> Vec<ObservationEvent> {
        let raw = raw_hwnd(hwnd);
        if let Some(current) = self.active.get_mut(&raw) {
            current.hidden_create_at = None;
            current.launch_wait = None;
            current.hidden = false;
        }
        if self.wait_interaction_state(&tracked.observed()) != WaitInteractionState::NoInteraction
            || tracked.programmatic_until_ms != 0
            || tracked.fit_write_marks.iter().any(FitWriteMark::active)
        {
            return vec![skipped(
                Some(tracked.observed()),
                ObservationSkipReason::InteractionUnknown,
            )];
        }
        let attempt = self.try_build_gate(hwnd, tracked.identity.as_ref(), false);
        if attempt.interaction_signals.is_some()
            && attempt.sampled_tick != tracked.wait_baseline_tick
        {
            return vec![skipped(
                Some(tracked.observed()),
                ObservationSkipReason::InteractionUnknown,
            )];
        }
        if let Some(wait) = tracked.launch_wait {
            if attempt.visible_wait() && attempt.app_key == tracked.app_key {
                if let Some(current) = self.active.get_mut(&raw) {
                    current.launch_wait = Some(wait);
                }
                return Vec::new();
            }
        }
        if attempt.result.is_ok() && attempt.app_key != tracked.app_key {
            return vec![skipped(
                Some(tracked.observed()),
                ObservationSkipReason::IdentityChanged,
            )];
        }
        match attempt.result {
            Err(reason) => vec![skipped(Some(tracked.observed()), reason)],
            Ok(build) => {
                let window = tracked.observed();
                if let Some(current) = self.active.get_mut(&raw) {
                    current.announced_new = true;
                    current.last_rect = build.rect;
                }
                vec![ObservationEvent::NewWindowAppeared {
                    identity: attempt.identity.expect("门禁通过必带身份"),
                    app_key: attempt.app_key,
                    gate: super::gate::make_gate(window.window_id, window.generation, build.app_id),
                    window,
                    origin: NewWindowOrigin::NewlyAppeared,
                    rect: build.rect,
                    work_area: build.work_area,
                    display_state: build.display_state,
                    signals: build.signals,
                    appeared_at_ms,
                    observed_at_ms: self.api.tick_ms(),
                }]
            }
        }
    }

    fn on_hidden(&mut self, hwnd: HWND) -> Vec<ObservationEvent> {
        if let Some(tracked) = self.active.get_mut(&raw_hwnd(hwnd)) {
            tracked.hidden = true;
            tracked.hidden_create_at = None;
            tracked.launch_wait = None;
            tracked.wait_tracking = false;
        }
        Vec::new()
    }

    fn on_destroyed(&mut self, hwnd: HWND) -> Vec<ObservationEvent> {
        let raw = raw_hwnd(hwnd);
        self.unverified_baseline.remove(&raw);
        match self.active.remove(&raw) {
            Some(tracked) => vec![ObservationEvent::WindowDestroyed {
                window: tracked.observed(),
            }],
            None => Vec::new(),
        }
    }

    fn attempt_new_window(
        &mut self,
        hwnd: HWND,
        now_ms: u64,
        initial_input_tick: Option<u32>,
        created: Option<u32>,
    ) -> Vec<ObservationEvent> {
        let attempt = self.try_build_gate(hwnd, None, false);
        if let Some(stamp) = created {
            if let Some(events) =
                self.launch_wait(hwnd, now_ms, stamp, initial_input_tick, &attempt)
            {
                return events;
            }
        }
        // 以系统入队时间计龄，消息泵拥堵不能延长新窗资格。
        let appeared = created
            .and_then(|stamp| now_ms.checked_sub(u64::from((now_ms as u32).wrapping_sub(stamp))))
            .unwrap_or(now_ms);
        match attempt.result {
            Ok(build) => {
                // 事件需带同一份应用键供上层匹配存储，先复制再登记跟踪表。
                let event_app_key = attempt.app_key.clone();
                let window = self.insert_tracked(
                    hwnd,
                    attempt.identity,
                    attempt.app_key,
                    false,
                    true,
                    build.rect,
                );

                if let Some(tracked) = self.active.get_mut(&raw_hwnd(hwnd)) {
                    tracked.wait_tracking = true;
                    tracked.wait_baseline_tick = initial_input_tick;
                }
                vec![ObservationEvent::NewWindowAppeared {
                    identity: attempt.identity.expect("门禁通过必带已核实身份"),
                    app_key: event_app_key,
                    gate: super::gate::make_gate(window.window_id, window.generation, build.app_id),
                    window,
                    origin: NewWindowOrigin::NewlyAppeared,
                    rect: build.rect,
                    work_area: build.work_area,
                    display_state: build.display_state,
                    signals: build.signals,
                    appeared_at_ms: appeared,
                    observed_at_ms: self.api.tick_ms(),
                }]
            }
            Err(reason) => {
                let hidden = self.seeded
                    && initial_input_tick.is_some()
                    && attempt.hidden_idle_tick == initial_input_tick;
                let window = match attempt.identity {
                    Some(identity) => {
                        let observed = self.insert_tracked(
                            hwnd,
                            Some(identity),
                            attempt.app_key,
                            false,
                            false,
                            None,
                        );
                        if hidden {
                            if let Some(tracked) = self.active.get_mut(&raw_hwnd(hwnd)) {
                                tracked.hidden = true;
                                tracked.hidden_create_at = Some(appeared);
                                tracked.wait_tracking = true;
                                tracked.wait_baseline_tick = initial_input_tick;
                            }
                        }
                        Some(observed)
                    }
                    None => {
                        self.note_slot_generation(raw_hwnd(hwnd));
                        None
                    }
                };
                vec![skipped(window, reason)]
            }
        }
    }
}

/// 自写保护标记的统一落点：保护窗内几何变化归程序性，与手动周期重叠整轮作废。
fn apply_programmatic_mark(tracked: &mut TrackedWindow, until_ms: u64) {
    tracked.hidden_create_at = None;
    tracked.launch_wait = None;
    tracked.programmatic_until_ms = until_ms;
    if tracked.in_move_size {
        tracked.move_tainted_programmatic = true;
    }
}

pub(super) fn raw_hwnd(hwnd: HWND) -> usize {
    hwnd.0 as usize
}

pub(super) fn skipped(
    window: Option<ObservedWindow>,
    reason: ObservationSkipReason,
) -> ObservationEvent {
    ObservationEvent::Skipped { window, reason }
}
