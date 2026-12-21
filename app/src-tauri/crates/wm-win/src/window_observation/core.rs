//! 观察状态机：种子基线、出现归类、手动周期与几何来源判定（纯状态逻辑，
//! 平台调用全走 `ObservationApi` 后端面，Fake 替身可全覆盖分支）。
//!
//! 不变量：`active` 以原始句柄数值为键（仅 crate 内流转，不进公开类型）；
//! 同一槽位销毁后代次只增不减；任何一门未通过都登记该实例（防重复通知
//! 改判）但绝不产出新窗/手动完成事件。
use std::collections::{HashMap, HashSet};

use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::{WaitInteractionState, WindowId};
use wm_core::frame_geometry::Rect;

use super::first_show::Block;
use super::fit_write_mark::{FitWriteMark, FitWriteState};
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
    pub(super) generation: u64,
    pub(super) identity: Option<WindowIdentity>,
    pub(super) app_key: Option<AppKey>,
    pub(super) known_existing: bool,
    pub(super) announced_new: bool,
    pub(super) hidden: bool,
    pub(super) hidden_create_at: Option<u64>,
    pub(super) in_move_size: bool,
    pub(super) move_tainted_programmatic: bool,
    pub(super) move_start_rect: Option<Rect>,
    pub(super) last_rect: Option<Rect>,
    pub(super) programmatic_until_ms: u64,
    pub(super) fit_write_marks: Vec<FitWriteMark>,
    pub(super) first_show: Option<super::first_show::FirstShow>,
}

impl TrackedWindow {
    pub(super) fn observed(&self) -> ObservedWindow {
        ObservedWindow {
            window_id: self.window_id,
            generation: self.generation,
            app_id: self.app_key.as_ref().map(AppKey::app_id),
        }
    }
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
}

impl<A: ObservationApi> ObservationCore<A> {
    /// 新建核心（尚未种子；运行时在装钩子后、泵消息前调用 `seed_baseline`）。
    pub fn new(config: ObservationConfig, api: A) -> Self {
        Self {
            config,
            api,
            active: HashMap::new(),
            generation_by_slot: HashMap::new(),
            unverified_baseline: HashSet::new(),
            next_serial: 1,
            seeded: false,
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

    /// 原始钩子只接收窗口对象自身的通知，首显资格依赖系统事件时刻。
    pub(super) fn timed_event(
        &mut self,
        event: u32,
        hwnd: HWND,
        object: i32,
        child: i32,
        stamp: u32,
    ) -> Vec<ObservationEvent> {
        if object != OBJID_WINDOW || child != CHILDID_SELF {
            return Vec::new();
        }
        self.dispatch_event(WinEventKind::from_event_id(event), hwnd, stamp)
    }

    #[cfg(test)]
    pub(super) fn handle_raw_event(
        &mut self,
        event: u32,
        hwnd: HWND,
        object: i32,
        child: i32,
    ) -> Vec<ObservationEvent> {
        self.timed_event(event, hwnd, object, child, self.api.tick_ms() as u32)
    }

    #[cfg(test)]
    pub(super) fn handle_win_event(
        &mut self,
        kind: WinEventKind,
        hwnd: HWND,
    ) -> Vec<ObservationEvent> {
        self.dispatch_event(kind, hwnd, self.api.tick_ms() as u32)
    }

    fn dispatch_event(
        &mut self,
        kind: WinEventKind,
        hwnd: HWND,
        stamp: u32,
    ) -> Vec<ObservationEvent> {
        if hwnd.0.is_null()
            || (kind != WinEventKind::Destroyed && !self.matches_watched_pid_loose(hwnd))
        {
            return Vec::new();
        }
        let now_ms = self.api.tick_ms();
        let time = super::first_show::event_time(now_ms, stamp);
        match kind {
            WinEventKind::Created => self.on_created(hwnd, time),
            WinEventKind::Destroyed => self.on_destroyed(hwnd),
            WinEventKind::Shown => self.on_shown(hwnd, time),
            WinEventKind::Hidden => self.on_hidden(hwnd),
            WinEventKind::LocationChanged => self.on_location_changed(hwnd, now_ms, time),
            WinEventKind::MoveSizeStart => self.on_move_size_start(hwnd, now_ms),
            WinEventKind::MoveSizeEnd => self.on_move_size_end(hwnd, now_ms),
            WinEventKind::Reordered | WinEventKind::Other => Vec::new(),
        }
    }

    pub(super) fn mark_if_idle(
        &mut self,
        window: &ObservedWindow,
        state: FitWriteState,
    ) -> Result<(), Block> {
        if !state.pending() {
            return Err(Block::Unknown);
        }
        self.check_first_show(window)?;
        let now_ms = self.api.tick_ms();
        for tracked in self.active.values_mut() {
            if tracked.window_id == window.window_id && tracked.generation == window.generation {
                tracked.hidden_create_at = None;
                tracked.fit_write_marks.retain(|mark| {
                    let retain = mark.active() && (mark.overlaps_move || mark.until_ms >= now_ms);
                    if !retain {
                        mark.state.revoke();
                    }
                    retain
                });
                tracked.fit_write_marks.push(FitWriteMark {
                    state,
                    until_ms: now_ms.saturating_add(self.config.programmatic_suppress_ms),
                    overlaps_move: tracked.in_move_size,
                });
                return Ok(());
            }
        }
        Err(Block::Unknown)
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

    /// 按原实例复查首显后拖动、位置和截止。
    pub fn wait_interaction_state(&self, window: &ObservedWindow) -> WaitInteractionState {
        match self.check_first_show(window) {
            Ok(()) => WaitInteractionState::NoInteraction,
            Err(Block::LayoutEvent | Block::MoveSize | Block::Geometry) => {
                WaitInteractionState::Observed
            }
            Err(Block::Unknown | Block::Deadline) => WaitInteractionState::Unknown,
        }
    }
    // 首轮供策略作粗判，领写入许可时必须保留同次检查的具体拒因。
    fn check_first_show(&self, window: &ObservedWindow) -> Result<(), Block> {
        self.active
            .iter()
            .find(|(_, tracked)| tracked.observed() == *window)
            .map_or(Err(Block::Unknown), |(&raw, tracked)| {
                self.first_show_state(HWND(raw as *mut _), tracked)
            })
    }

    /// 清理一个实例的登记（上层确认关闭后调用；销毁事件已自动清理时为空操作）。
    pub fn forget(&mut self, window: &ObservedWindow) {
        self.active.retain(|_, tracked| {
            if tracked.observed() != *window {
                return true;
            }
            tracked.revoke_pending_fit_marks();
            false
        });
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

    fn on_created(&mut self, hwnd: HWND, created: Option<u64>) -> Vec<ObservationEvent> {
        let raw = raw_hwnd(hwnd);
        if let Some(tracked) = self.tracked_cloned(hwnd) {
            return self.on_created_tracked(hwnd, tracked, created);
        }
        if self.unverified_baseline.contains(&raw) {
            return vec![skipped(None, ObservationSkipReason::ExistingAtStartup)];
        }
        self.attempt_new_window(hwnd, created)
    }

    /// 已登记槽位又收到 CREATE：先复核身份，漂移即「销毁被漏收、同槽重建」，
    /// 退役旧实例并按新窗尝试；未漂移则按既有/重复通知跳过。
    fn on_created_tracked(
        &mut self,
        hwnd: HWND,
        tracked: TrackedWindow,
        created: Option<u64>,
    ) -> Vec<ObservationEvent> {
        if let Some(current) = self.active.get_mut(&raw_hwnd(hwnd)) {
            current.hidden_create_at = None;
            current.first_show = None;
            current.revoke_pending_fit_marks();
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
                events.extend(self.attempt_new_window(hwnd, created));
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

    fn on_shown(&mut self, hwnd: HWND, shown: Option<u64>) -> Vec<ObservationEvent> {
        let raw = raw_hwnd(hwnd);
        if let Some(tracked) = self.tracked_cloned(hwnd) {
            if let Some(created_at_ms) = tracked.hidden_create_at {
                return self.first_show(hwnd, tracked, created_at_ms, shown);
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

    fn on_hidden(&mut self, hwnd: HWND) -> Vec<ObservationEvent> {
        if let Some(tracked) = self.active.get_mut(&raw_hwnd(hwnd)) {
            tracked.hidden = true;
            tracked.hidden_create_at = None;
            tracked.first_show = None;
            tracked.revoke_pending_fit_marks();
        }
        Vec::new()
    }

    fn on_destroyed(&mut self, hwnd: HWND) -> Vec<ObservationEvent> {
        let raw = raw_hwnd(hwnd);
        self.unverified_baseline.remove(&raw);
        match self.active.remove(&raw) {
            Some(tracked) => {
                tracked.revoke_pending_fit_marks();
                vec![ObservationEvent::WindowDestroyed {
                    window: tracked.observed(),
                }]
            }
            None => Vec::new(),
        }
    }
}

impl TrackedWindow {
    pub(super) fn revoke_pending_fit_marks(&self) {
        for mark in &self.fit_write_marks {
            mark.state.revoke();
        }
    }
}

/// 自写保护标记的统一落点：保护窗内几何变化归程序性，与手动周期重叠整轮作废。
fn apply_programmatic_mark(tracked: &mut TrackedWindow, until_ms: u64) {
    tracked.hidden_create_at = None;
    tracked.first_show = None;
    tracked.revoke_pending_fit_marks();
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
