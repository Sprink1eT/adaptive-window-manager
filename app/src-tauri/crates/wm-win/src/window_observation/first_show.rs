//! 首显只发出一次候选。使用系统事件时钟，后续重显和队列延迟无法续期。
use super::core::{raw_hwnd, skipped, ObservationCore, TrackedWindow};
use super::gate::{first_show_rect, make_gate, GateAttempt};
use super::{ObservationApi, ObservationEvent, ObservationSkipReason as Skip};
use crate::window_snapshot::WindowState;
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::{DisplayState, NewWindowOrigin};
use wm_core::frame_geometry::Rect;

#[derive(Clone, Copy, Debug)]
pub(super) enum Block {
    LayoutEvent,
    MoveSize,
    Geometry,
    Deadline,
    Unknown,
}

impl Block {
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::LayoutEvent => "first_show_layout_event",
            Self::MoveSize => "first_show_move_size",
            Self::Geometry => "first_show_geometry",
            Self::Deadline => "first_show_deadline",
            Self::Unknown => "interaction_unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FirstShowChange {
    Observed,
    Unknown,
}

#[derive(Clone, Copy)]
pub(super) struct FirstShow {
    pub(super) rect: Rect,
    pub(super) visible_at: u64,
    change: Option<FirstShowChange>,
}

pub(super) fn event_time(now: u64, stamp: u32) -> Option<u64> {
    let age = (now as u32).wrapping_sub(stamp);
    // 只解码无歧义的短差。零以及时钟逆序视为缺失。
    (stamp != 0 && age <= i32::MAX as u32)
        .then(|| now.checked_sub(u64::from(age)))
        .flatten()
}

fn valid_rect(rect: Rect) -> bool {
    rect.width > 0 && rect.height > 0
}

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn attempt_new_window(
        &mut self,
        hwnd: HWND,
        created: Option<u64>,
    ) -> Vec<ObservationEvent> {
        let attempt = self.try_build_first_show_gate(hwnd, None);
        // 无可核实身份的 CREATE 也占住槽位，等 DESTROY 后才接受下一代。
        let window = self.insert_tracked(
            hwnd,
            attempt.identity,
            attempt.app_key.clone(),
            false,
            false,
            None,
        );
        let tracked = self.active.get_mut(&raw_hwnd(hwnd)).expect("刚登记");
        if attempt.hidden_normal {
            tracked.hidden = true;
            if self.seeded {
                tracked.hidden_create_at = created;
            }
            return vec![skipped(Some(window), Skip::PermissionDenied)];
        }
        let Some(created) = created else {
            return vec![skipped(Some(window), Skip::UnknownOrigin)];
        };
        self.announce_first_show(hwnd, attempt, created, created)
    }

    /// 首个 SHOW 无条件消费资格，失败后不再追认。
    pub(super) fn first_show(
        &mut self,
        hwnd: HWND,
        tracked: TrackedWindow,
        created: u64,
        shown: Option<u64>,
    ) -> Vec<ObservationEvent> {
        let current = self.active.get_mut(&raw_hwnd(hwnd)).expect("同一观察线程");
        current.hidden_create_at = None;
        current.hidden = false;
        let window = Some(tracked.observed());
        let Some(shown) = shown.filter(|shown| *shown >= created) else {
            return vec![skipped(window, Skip::UnknownOrigin)];
        };
        let Some(identity) = tracked.identity else {
            return vec![skipped(window, Skip::IdentityUnverifiable)];
        };
        if tracked.in_move_size || tracked.programmatic_until_ms != 0 {
            return vec![skipped(window, Skip::InteractionUnknown)];
        }
        let attempt = self.try_build_first_show_gate(hwnd, Some(&identity));
        if attempt.result.is_ok() && attempt.app_key != tracked.app_key {
            return vec![skipped(window, Skip::IdentityChanged)];
        }
        self.announce_first_show(hwnd, attempt, created, shown)
    }

    fn announce_first_show(
        &mut self,
        hwnd: HWND,
        attempt: GateAttempt,
        created: u64,
        visible_at: u64,
    ) -> Vec<ObservationEvent> {
        let tracked = self.active.get_mut(&raw_hwnd(hwnd)).expect("已登记");
        let window = tracked.observed();
        let build = match attempt.result {
            Ok(build) => build,
            Err(reason) => return vec![skipped(Some(window), reason)],
        };
        let observed_at = self.api.tick_ms();
        if !wm_core::auto_fit_policy::within_first_show_deadline(visible_at, observed_at) {
            return vec![skipped(Some(window), Skip::FirstShowDeadline)];
        }
        let Some(rect) = build.rect.filter(|rect| valid_rect(*rect)) else {
            return vec![skipped(Some(window), Skip::FirstShowGeometry)];
        };
        if !build.work_area.is_some_and(valid_rect) || build.display_state != DisplayState::Normal {
            return vec![skipped(Some(window), Skip::FirstShowGeometry)];
        }
        tracked.first_show = Some(FirstShow {
            rect,
            visible_at,
            change: None,
        });
        tracked.announced_new = true;
        tracked.last_rect = Some(rect);
        vec![ObservationEvent::NewWindowAppeared {
            identity: attempt.identity.expect("门禁通过必带身份"),
            app_key: attempt.app_key,
            gate: make_gate(window.window_id, window.generation, build.app_id),
            window,
            origin: NewWindowOrigin::NewlyAppeared,
            rect: Some(rect),
            work_area: build.work_area,
            display_state: build.display_state,
            signals: build.signals,
            created_at_ms: created,
            appeared_at_ms: visible_at,
            observed_at_ms: observed_at,
        }]
    }

    pub(super) fn note_first_show_change(&mut self, hwnd: HWND, change: FirstShowChange) {
        if let Some(tracked) = self.active.get_mut(&raw_hwnd(hwnd)) {
            tracked.revoke_pending_fit_marks();
            if let Some(first) = tracked.first_show.as_mut() {
                first.change.get_or_insert(change);
            }
        }
    }

    pub(super) fn first_show_state(
        &self,
        hwnd: HWND,
        tracked: &TrackedWindow,
    ) -> Result<(), Block> {
        let Some(first) = tracked.first_show else {
            return Err(Block::Unknown);
        };
        match first.change {
            Some(FirstShowChange::Observed) => return Err(Block::LayoutEvent),
            Some(FirstShowChange::Unknown) => return Err(Block::Unknown),
            None => {}
        }
        let Ok(snapshot) = self.api.snapshot(hwnd) else {
            return Err(Block::Unknown);
        };
        if tracked.identity != Some(snapshot.identity)
            || snapshot.state != WindowState::Normal
            || !self.api.is_visible(hwnd)
            || self.api.is_cloaked(hwnd) != Some(false)
        {
            return Err(Block::Unknown);
        }
        let Some(rect) = first_show_rect(&snapshot).filter(|rect| valid_rect(*rect)) else {
            return Err(Block::Unknown);
        };
        match self.api.gui_signals(hwnd) {
            Some(gui) if gui.in_move_size => Err(Block::MoveSize),
            Some(_) if rect != first.rect => Err(Block::Geometry),
            Some(_)
                if wm_core::auto_fit_policy::within_first_show_deadline(
                    first.visible_at,
                    self.api.tick_ms(),
                ) =>
            {
                Ok(())
            }
            Some(_) => Err(Block::Deadline),
            None => Err(Block::Unknown),
        }
    }
}
