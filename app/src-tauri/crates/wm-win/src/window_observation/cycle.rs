//! 手动移动/缩放周期与几何来源状态机：拖动中、程序性写入与不明变化三分。
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::{DisplayState, GeometrySource};
use wm_core::frame_geometry::Rect;

use super::core::{raw_hwnd, skipped, ObservationCore};
use super::first_show::FirstShowChange;
use super::gate::{display_of, first_show_rect, make_gate, rect_visible};
use super::types::{ObservationApi, ObservationEvent, ObservationSkipReason};

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn clear_move_cycle(&mut self, hwnd: HWND) {
        if let Some(tracked) = self.active.get_mut(&raw_hwnd(hwnd)) {
            tracked.in_move_size = false;
            tracked.move_tainted_programmatic = false;
            for mark in &mut tracked.fit_write_marks {
                mark.overlaps_move = false;
            }
            tracked.move_start_rect = None;
            // 写入保护独立于单次手调周期，必须保留到自然过期。
        }
    }

    pub(super) fn snapshot_rect(&self, hwnd: HWND) -> Option<Rect> {
        self.api
            .snapshot(hwnd)
            .ok()
            .and_then(|snap| rect_visible(&snap))
    }

    pub(super) fn on_location_changed(
        &mut self,
        hwnd: HWND,
        now_ms: u64,
        event_ms: Option<u64>,
    ) -> Vec<ObservationEvent> {
        let Some(tracked) = self.tracked_cloned(hwnd) else {
            return Vec::new();
        };
        // 快照可能跨线程等待。同刻通知也要先核实，避免写线程在此期间抢先领取。
        if tracked.first_show.is_some() {
            for mark in &tracked.fit_write_marks {
                mark.state.checking_layout(true);
            }
        }
        let snapshot = match self.api.snapshot(hwnd) {
            Ok(snapshot) => snapshot,
            Err(_) => {
                self.note_first_show_change(hwnd, FirstShowChange::Unknown);
                return Vec::new();
            }
        };
        if tracked
            .identity
            .is_some_and(|identity| identity != snapshot.identity)
        {
            // 槽位已漂移（销毁被漏收）：退役旧实例并按身份变化跳过，绝不把新窗几何记到旧实例。
            tracked.revoke_pending_fit_marks();
            self.active.remove(&raw_hwnd(hwnd));
            return vec![skipped(
                Some(tracked.observed()),
                ObservationSkipReason::IdentityChanged,
            )];
        }
        let rect = rect_visible(&snapshot);
        if let Some(first) = tracked.first_show {
            let trusted = snapshot.state == crate::window_snapshot::WindowState::Normal
                && first_show_rect(&snapshot) == Some(first.rect);
            match event_ms {
                None => self.note_first_show_change(hwnd, FirstShowChange::Unknown),
                Some(at) if at > first.visible_at || !trusted => {
                    self.note_first_show_change(hwnd, FirstShowChange::Observed);
                }
                Some(_) => {
                    for mark in &tracked.fit_write_marks {
                        mark.state.checking_layout(false);
                    }
                }
            }
        }
        if tracked.last_rect == rect && rect.is_some() {
            return Vec::new();
        }
        let source = if tracked.in_move_size {
            GeometrySource::ManualInProgress
        } else if (tracked.programmatic_until_ms != 0 && now_ms <= tracked.programmatic_until_ms)
            || tracked
                .fit_write_marks
                .iter()
                .any(|mark| mark.suppresses(now_ms))
        {
            GeometrySource::Programmatic
        } else {
            GeometrySource::Unknown
        };
        if let Some(current) = self.active.get_mut(&raw_hwnd(hwnd)) {
            current.last_rect = rect;
        }
        let work_area = tracked
            .identity
            .as_ref()
            .and_then(|identity| self.api.work_area(hwnd, identity));
        vec![ObservationEvent::GeometryChanged {
            window: tracked.observed(),
            source,
            rect,
            work_area,
            display_state: display_of(&snapshot.state),
        }]
    }

    pub(super) fn on_move_size_start(&mut self, hwnd: HWND, now_ms: u64) -> Vec<ObservationEvent> {
        self.note_first_show_change(hwnd, FirstShowChange::Observed);
        let tracked = match self.tracked_cloned(hwnd) {
            Some(tracked) => tracked,
            None => return Vec::new(),
        };
        // 起点必须是同一已核实实例的实时正常矩形。
        let rect = self.api.snapshot(hwnd).ok().and_then(|snapshot| {
            (tracked.identity == Some(snapshot.identity)
                && display_of(&snapshot.state) == DisplayState::Normal)
                .then(|| rect_visible(&snapshot))
                .flatten()
                .filter(|rect| valid_rect(*rect))
        });
        if let Some(current) = self.active.get_mut(&raw_hwnd(hwnd)) {
            // 重复开始使来源不明，不能清掉既有程序写入污染。
            current.move_tainted_programmatic |= current.in_move_size
                || rect.is_none()
                || (current.programmatic_until_ms != 0 && now_ms <= current.programmatic_until_ms);
            // 独立记录每个适配标记对本周期的影响；已取消的标记不再污染结束事件。
            for mark in &mut current.fit_write_marks {
                mark.overlaps_move |= mark.suppresses(now_ms);
            }
            current.in_move_size = true;
            current.move_start_rect = rect;
            if rect.is_some() {
                current.last_rect = rect;
            }
        }
        Vec::new()
    }

    pub(super) fn on_move_size_end(&mut self, hwnd: HWND, now_ms: u64) -> Vec<ObservationEvent> {
        let Some(tracked) = self.tracked_cloned(hwnd) else {
            return Vec::new();
        };
        // 只收到 END 也不能证明等待期间没有拖动。
        self.note_first_show_change(hwnd, FirstShowChange::Observed);
        let window = tracked.observed();
        if !tracked.in_move_size {
            self.clear_move_cycle(hwnd);
            return vec![skipped(Some(window), ObservationSkipReason::UnknownOrigin)];
        }
        if tracked.move_tainted_programmatic
            || tracked
                .fit_write_marks
                .iter()
                .any(|mark| mark.overlaps_move && mark.active())
        {
            // 程序性写入与手动周期重叠：来源不可分离，整轮按不明失败关闭。
            let rect = self.snapshot_rect(hwnd).or(tracked.last_rect);
            self.clear_move_cycle(hwnd);
            return vec![ObservationEvent::GeometryChanged {
                window,
                source: GeometrySource::Unknown,
                rect,
                work_area: None,
                display_state: DisplayState::Unknown,
            }];
        }
        let attempt = self.try_build_gate(hwnd, tracked.identity.as_ref(), true);
        match attempt.result {
            Err(reason) => {
                self.clear_move_cycle(hwnd);
                vec![skipped(Some(window), reason)]
            }
            Ok(build) => {
                if build.display_state != DisplayState::Normal
                    || !build.rect.is_some_and(valid_rect)
                    || !build.work_area.is_some_and(valid_rect)
                    || !tracked.move_start_rect.is_some_and(valid_rect)
                {
                    self.clear_move_cycle(hwnd);
                    return vec![skipped(Some(window), ObservationSkipReason::UnknownOrigin)];
                }
                if build.rect == tracked.move_start_rect {
                    self.clear_move_cycle(hwnd);
                    return Vec::new(); // 周期无几何变化（如仅点标题栏）：不值得更新手动记忆。
                }
                if let Some(current) = self.active.get_mut(&raw_hwnd(hwnd)) {
                    current.last_rect = build.rect;
                }
                self.clear_move_cycle(hwnd);
                vec![ObservationEvent::ManualMoveSizeEnded {
                    identity: attempt.identity.expect("门禁通过必带已核实身份"),
                    app_key: attempt.app_key.clone(),
                    gate: make_gate(window.window_id, window.generation, build.app_id),
                    window,
                    source: GeometrySource::ManualCompleted,
                    rect: build.rect,
                    work_area: build.work_area,
                    display_state: build.display_state,
                    signals: build.signals,
                    ended_at_ms: now_ms,
                }]
            }
        }
    }
}

/// 拒绝空矩形及边界溢出。
fn valid_rect(rect: Rect) -> bool {
    rect.width > 0
        && rect.height > 0
        && rect.x.checked_add(rect.width).is_some()
        && rect.y.checked_add(rect.height).is_some()
}
