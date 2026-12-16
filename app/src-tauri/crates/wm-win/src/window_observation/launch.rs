//! 只对 CREATE 前已有的启动输入等待一次。不会刷新基线、续期或绕过写前探针。
use super::core::{raw_hwnd, skipped, ObservationCore};
use super::gate::GateAttempt;
use super::{ObservationApi, ObservationEvent, ObservationSkipReason as Skip};
use windows::Win32::Foundation::HWND;

#[derive(Clone, Copy)]
pub(super) struct LaunchWait {
    pub(super) appeared: u64,
    due: u64,
}

impl GateAttempt {
    pub(super) fn visible_wait(&self) -> bool {
        self.can_wait() && !matches!(self.result, Err(Skip::PermissionDenied))
    }
    // 隐藏之外的权限拒绝没有交互采样，不能借此路径重试。
    fn can_wait(&self) -> bool {
        self.interaction_signals.is_some_and(|signals| {
            signals.signals_complete && signals.gui.is_some_and(|gui| !gui.in_move_size)
        }) && matches!(
            self.result,
            Ok(_)
                | Err(Skip::InteractionUnknown
                    | Skip::UserInteractingTyping
                    | Skip::PermissionDenied)
        )
    }
}

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn launch_wait(
        &mut self,
        hwnd: HWND,
        now: u64,
        created: u32,
        input: Option<u32>,
        attempt: &GateAttempt,
    ) -> Option<Vec<ObservationEvent>> {
        let identity = attempt.identity?;
        if !self.seeded || !attempt.can_wait() {
            return None;
        }
        let hidden = matches!(attempt.result, Err(Skip::PermissionDenied));
        let age = (now as u32).wrapping_sub(input.unwrap_or(now as u32));
        let latency = (now as u32).wrapping_sub(created);
        // dwTime 与 WinEvent 都是 32 位开机毫秒。只比较距同一时刻的短差，
        // 同刻、逆序、丢失或排队时发生输入都不能推断为启动点击。
        let valid = input.is_some()
            && input == attempt.sampled_tick
            && input == self.api.last_input_tick()
            && u64::from(age) <= now
            && created != 0
            && latency < age
            && age <= i32::MAX as u32;
        if valid && age >= self.config.typing_idle_ms {
            return None;
        }
        let window = self.insert_tracked(
            hwnd,
            Some(identity),
            attempt.app_key.clone(),
            false,
            false,
            None,
        );
        if !valid || (hidden && !attempt.hidden_normal) {
            return Some(vec![skipped(Some(window), Skip::InteractionUnknown)]);
        }
        let tracked = self.active.get_mut(&raw_hwnd(hwnd))?;
        tracked.wait_tracking = true;
        tracked.wait_baseline_tick = input;
        tracked.hidden = hidden;
        tracked.hidden_create_at = hidden.then_some(now - u64::from(latency));
        tracked.launch_wait = Some(LaunchWait {
            appeared: now - u64::from(latency),
            due: now.saturating_add(u64::from(self.config.typing_idle_ms - age)),
        });
        self.timer_needed = true;
        Some(Vec::new())
    }

    // 同线程消息泵驱动。隐藏窗到期仍须等首次 SHOW，绝不由计时器补造 SHOW。
    pub(super) fn poll_launches(&mut self) -> Vec<ObservationEvent> {
        let now = self.api.tick_ms();
        self.timer_needed = false;
        let mut due = Vec::new();
        for (&raw, tracked) in &mut self.active {
            let Some(wait) = tracked.launch_wait else {
                continue;
            };
            if now < wait.due {
                self.timer_needed = true;
                continue;
            }
            tracked.launch_wait = None;
            if !tracked.hidden {
                due.push((HWND(raw as *mut _), tracked.clone(), wait.appeared));
            }
        }
        due.into_iter()
            .flat_map(|(hwnd, tracked, appeared)| self.first_show(hwnd, tracked, appeared))
            .collect()
    }

    pub(super) fn cancel_launches(&mut self) {
        self.timer_needed = false;
        for tracked in self.active.values_mut() {
            if tracked.launch_wait.take().is_some() {
                tracked.hidden_create_at = None;
            }
        }
    }
}
