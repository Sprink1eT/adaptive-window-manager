//! 仅显式选中的一个实例保留上一份合格样本。退役或停用后，排队中的候选也不能发布。
use std::sync::{Arc, Mutex, Weak};
use windows::Win32::Foundation::HWND;
use wm_core::manual_preference::{PreferenceTolerance, WeakPreference};

use super::core::raw_hwnd;
use super::manual_sample::{Motion, Start};
use super::{
    ManualSample, ObservationApi, ObservationCore, ObservationEvent, ObservedWindow, WinEventKind,
};
use wm_core::frame_geometry::Rect;

pub(super) type SessionState = Mutex<Option<History>>;

pub(super) struct History {
    owner: Weak<()>,
    tolerance: PreferenceTolerance,
    recent: std::collections::VecDeque<ManualSample>,
    pending: Option<(Start, Motion)>,
    approved: Option<u64>,
    result: Option<WeakPreference>,
    latest: u64,
}

/// 局部会话由观察实例持有。调用方放下句柄即清除历史，句柄本身不会延长窗口寿命。
pub struct ManualPreferenceSession(Weak<SessionState>);

impl ManualPreferenceSession {
    /// 仅取走最近一对的历史参考，不代表当前桌面的实时状态。
    pub fn take(&self) -> Option<WeakPreference> {
        let state = self.0.upgrade()?;
        let mut slot = state.lock().ok()?;
        let history = slot.as_mut()?;
        // 接收线程可能仍有临时强引用。只检查正本令牌，不升级它。
        if history.owner.strong_count() == 0 {
            return None;
        }
        history.result.take()
    }
}

impl Drop for ManualPreferenceSession {
    fn drop(&mut self) {
        if let Some(state) = self.0.upgrade() {
            *state.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}

/// 原通道只传弱引用和操作号，不能让排队事件留住已停用会话的几何。
pub struct PendingManualSample {
    session: Weak<SessionState>,
    serial: u64,
}

/// 弱引用证据只在对应手调会话仍有效且显示器上下文一致时可用。
#[derive(Clone)]
pub struct VerifiedPreference {
    session: Weak<SessionState>,
    serial: u64,
    app: wm_core::auto_fit_policy::AppId,
    monitor: crate::monitor::MonitorInfo,
    preference: WeakPreference,
}

impl VerifiedPreference {
    pub fn for_context(
        &self,
        app: wm_core::auto_fit_policy::AppId,
        monitor: &crate::monitor::MonitorInfo,
    ) -> Option<WeakPreference> {
        if self.app != app || self.monitor != *monitor {
            return None;
        }
        let state = self.session.upgrade()?;
        let slot = state.lock().ok()?;
        let history = slot.as_ref()?;
        (history.owner.strong_count() > 0
            && history.latest == self.serial
            && history.approved == Some(self.serial))
        .then_some(self.preference)
    }
}

impl PendingManualSample {
    /// 使用运行时同一次来源检查和显示器复核。拒绝或工作区漂移时丢弃前次证据。
    pub fn finish(self, verified: Option<(&str, Rect, i32)>) {
        self.finish_verified(verified);
    }

    pub fn finish_verified(
        self,
        verified: Option<(&str, Rect, i32)>,
    ) -> Option<VerifiedPreference> {
        let state = self.session.upgrade()?;
        let mut slot = state.lock().ok()?;
        let history = slot.as_mut()?;
        if history.owner.strong_count() == 0 {
            return None;
        }
        let index = history
            .recent
            .iter()
            .position(|s| s.adjustment.operation_id == self.serial)?;
        let monitor = &history.recent[index].monitor;
        if !verified.is_some_and(|(key, area, dpi)| {
            key == monitor.monitor_key && area == monitor.work_area && Some(dpi) == monitor.dpi
        }) {
            history.recent.drain(..=index);
            history.approved = None;
            history.result = None;
            return None;
        }
        // 更晚的手调已经开始时，旧队列只可补足前样本，不能再发布旧参考。
        if index == 1 {
            let previous = history.recent.pop_front().unwrap();
            if self.serial == history.latest
                && history.approved == Some(previous.adjustment.operation_id)
            {
                history.result = previous.infer_with(&history.recent[0], history.tolerance);
            }
        }
        history.approved = Some(self.serial);
        let current = history.recent.front()?;
        Some(VerifiedPreference {
            session: self.session,
            serial: self.serial,
            app: current.adjustment.gate.app_id,
            monitor: current.monitor.clone(),
            preference: history.result?,
        })
    }
}

impl History {
    fn clear_results(&mut self) {
        self.recent.clear();
        self.approved = None;
        self.result = None;
    }
}

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn arm_learning(&mut self, hwnd: HWND, kind: WinEventKind) {
        if !self.config.learn_manual_preferences || kind != WinEventKind::MoveSizeStart {
            return;
        }
        let Some(tracked) = self.active.get(&raw_hwnd(hwnd)) else {
            return;
        };
        if tracked.manual.is_some() || !self.api.is_manual_drag_target(hwnd) {
            return;
        }
        let window = tracked.observed();
        self.learning_session = self.start_preferences(
            window,
            PreferenceTolerance {
                size: 12,
                position: 8,
            },
        );
        if let Some(cycle) = self
            .active
            .get_mut(&raw_hwnd(hwnd))
            .and_then(|t| t.manual.as_mut())
        {
            // START 自身明确开启采样，仍拒绝观察器启用前排队的事件。
            cycle.enabled_at_ms = Some(self.started_at_ms);
        }
    }

    pub(super) fn start_preferences(
        &mut self,
        window: ObservedWindow,
        tolerance: PreferenceTolerance,
    ) -> Option<ManualPreferenceSession> {
        let target = self.active.iter().find_map(|(key, t)| {
            (t.observed() == window && t.identity.is_some()).then_some(*key)
        })?;
        // 替换目标也清除未完成周期的样本证据，不影响现有的保存周期。
        for tracked in self.active.values_mut() {
            tracked.manual = None;
        }
        let tracked = self.active.get_mut(&target)?;
        let owner = Arc::new(());
        let state = Arc::new(Mutex::new(Some(History {
            owner: Arc::downgrade(&owner),
            tolerance,
            recent: std::collections::VecDeque::with_capacity(2),
            pending: None,
            approved: None,
            result: None,
            latest: 0,
        })));
        let session = ManualPreferenceSession(Arc::downgrade(&state));
        let cycle = tracked.manual.get_or_insert_with(Default::default);
        cycle.enabled_at_ms = Some(self.api.tick_ms());
        cycle.owner = Some(owner);
        cycle.session = Some(state);
        Some(session)
    }

    pub(super) fn sampling_enabled(&mut self, hwnd: HWND) -> bool {
        let Some(tracked) = self.active.get_mut(&raw_hwnd(hwnd)) else {
            return false;
        };
        let Some(cycle) = tracked.manual.as_mut() else {
            return false;
        };
        let Some(state) = cycle.session.clone() else {
            return false;
        };
        // 周期证据只借给本次同步分发，避免停用时仍有 START 留在窗口登记中。
        if let Ok(mut slot) = state.try_lock() {
            if let Some(history) = slot.as_mut() {
                cycle.pending = history.pending.take();
                return true;
            }
        }
        tracked.manual = None;
        false
    }

    /// 同框通知也可能是任务栏、DPI 或屏幕变化。仅复核选中实例尚有的历史，
    /// 复用本次 LOCATION 的快照，所有平台调用均放在锁外。
    pub(super) fn check_idle_context(
        &mut self,
        hwnd: HWND,
        tracked: &super::core::TrackedWindow,
        snapshot: Option<crate::window_snapshot::WindowSnapshot>,
    ) {
        let Some(state) = tracked
            .manual
            .as_ref()
            .and_then(|cycle| cycle.session.as_ref())
        else {
            return;
        };
        let has_history = match state.try_lock() {
            Ok(slot) => slot
                .as_ref()
                .is_some_and(|history| !history.recent.is_empty()),
            Err(_) => return self.reset_sampling(hwnd),
        };
        if !has_history {
            return;
        }
        let current = snapshot.and_then(|snapshot| {
            let identity = tracked.identity?;
            if !super::gate::is_dwm(&snapshot)
                || snapshot.state != crate::window_snapshot::WindowState::Normal
            {
                return None;
            }
            let (_, app, _) = self.check_snapshot(hwnd, Some(&identity), snapshot).ok()?;
            Some((app, self.api.manual_monitor(hwnd, &identity)?))
        });
        let Ok(mut slot) = state.try_lock() else {
            return self.reset_sampling(hwnd);
        };
        if let Some(history) = slot.as_mut() {
            let same = current.is_some_and(|(app, monitor)| {
                history
                    .recent
                    .back()
                    .is_some_and(|sample| sample.app == app && sample.monitor == monitor)
            });
            if !same {
                history.clear_results();
            }
        }
    }

    pub(super) fn update_session(
        &mut self,
        hwnd: HWND,
        kind: WinEventKind,
        events: &[ObservationEvent],
        sample: Option<ManualSample>,
    ) -> Option<PendingManualSample> {
        let tracked = self.active.get_mut(&raw_hwnd(hwnd))?;
        let cycle = tracked.manual.as_mut()?;
        let state = cycle.session.clone()?;
        // 消息泵绝不等待接收线程，争用时放弃本次局部会话，原保存链路不变。
        let Ok(mut slot) = state.try_lock() else {
            tracked.manual = None;
            return None;
        };
        let pending = cycle.pending.take();
        let history = slot.as_mut()?;
        history.pending = pending;
        if let Some(sample) = sample {
            // 至多两次相邻操作。即使接收线程积压，也不无限保存候选。
            if history.recent.len() == 2 {
                history.recent.pop_front();
            }
            history.recent.push_back(sample);
            return Some(PendingManualSample {
                session: Arc::downgrade(&state),
                serial: cycle.serial,
            });
        }
        match kind {
            WinEventKind::MoveSizeStart if history.pending.is_some() => {
                history.latest = cycle.serial;
                history.result = None;
            }
            WinEventKind::LocationChanged
                if history.pending.is_some() || (!tracked.in_move_size && events.is_empty()) => {}
            WinEventKind::Reordered | WinEventKind::Other => {}
            _ => history.clear_results(),
        }
        None
    }
}
