//! 手动移动/缩放周期与几何来源状态机：拖动中、程序性写入与不明变化三分。
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::{DisplayState, GeometrySource};
use wm_core::frame_geometry::Rect;

use super::core::{raw_hwnd, skipped, ObservationCore};
use super::gate::{display_of, make_gate, rect_visible};
use super::types::{ObservationApi, ObservationEvent, ObservationSkipReason};

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn clear_move_cycle(&mut self, hwnd: HWND) {
        if let Some(tracked) = self.active.get_mut(&raw_hwnd(hwnd)) {
            tracked.move_started_at_ms = 0;
            tracked.in_move_size = false;
            tracked.move_tainted_programmatic = false;
            for mark in &mut tracked.fit_write_marks {
                mark.overlaps_move = false;
            }
            tracked.move_start_rect = None;
            if let Some(cycle) = &mut tracked.manual {
                cycle.clear();
            }
            // 写入保护独立于单次手调周期，必须保留到自然过期。
        }
    }

    pub(super) fn snapshot_rect(&self, hwnd: HWND) -> Option<Rect> {
        self.api
            .snapshot(hwnd)
            .ok()
            .and_then(|snap| rect_visible(&snap))
    }

    pub(super) fn on_location_changed(&mut self, hwnd: HWND, now_ms: u64) -> Vec<ObservationEvent> {
        let Some(tracked) = self.tracked_cloned(hwnd) else {
            return Vec::new();
        };
        let result = self.api.snapshot(hwnd);
        self.check_sample_progress(hwnd, &tracked, result.ok());
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(_) => {
                if !tracked.in_move_size {
                    self.check_idle_context(hwnd, &tracked, None);
                }
                return Vec::new();
            }
        };
        if tracked
            .identity
            .is_some_and(|identity| identity != snapshot.identity)
        {
            // 槽位已漂移（销毁被漏收）：退役旧实例并按身份变化跳过，绝不把新窗几何记到旧实例。
            self.active.remove(&raw_hwnd(hwnd));
            return vec![skipped(
                Some(tracked.observed()),
                ObservationSkipReason::IdentityChanged,
            )];
        }
        let rect = rect_visible(&snapshot);
        if tracked.last_rect == rect && rect.is_some() {
            if !tracked.in_move_size {
                self.check_idle_context(hwnd, &tracked, Some(snapshot));
            }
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
            identity: tracked.identity,
            observed_at_ms: now_ms,
            source,
            rect,
            work_area,
            display_state: display_of(&snapshot.state),
        }]
    }

    pub(super) fn on_move_size_start(
        &mut self,
        hwnd: HWND,
        now_ms: u64,
        stamp: Option<u32>,
        sample: bool,
    ) -> Vec<ObservationEvent> {
        let tracked = match self.tracked_cloned(hwnd) {
            Some(tracked) => tracked,
            None => return Vec::new(),
        };
        // 回调可能排在保护期之后。低 32 位跨回绕时按差值还原，半圈以上无法分辨先后。
        let started = match stamp {
            None => Some(now_ms),
            Some(stamp) => {
                let age = (now_ms as u32).wrapping_sub(stamp);
                now_ms
                    .checked_sub(u64::from(age))
                    .filter(|_| stamp != 0 && age < (1 << 31))
            }
        };
        let start_ms = started.unwrap_or_default();
        // 起点必须是同一已核实实例的实时正常矩形。
        let start = self.api.snapshot(hwnd).ok();
        let rect = start.and_then(|snapshot| {
            (tracked.identity == Some(snapshot.identity)
                && display_of(&snapshot.state) == DisplayState::Normal)
                .then(|| rect_visible(&snapshot))
                .flatten()
                .filter(|rect| valid_rect(*rect))
        });
        // 启用前已排队的 START（含同一时钟刻度）仍可保存，不拿来学习。
        let enabled_at = tracked
            .manual
            .as_ref()
            .and_then(|cycle| cycle.enabled_at_ms)
            .or_else(|| {
                self.config
                    .learn_manual_preferences
                    .then_some(self.started_at_ms)
            });
        let evidence = if sample
            && started.is_some()
            && enabled_at.is_none_or(|at| start_ms > at)
            && !tracked.in_move_size
            && rect.is_some()
        {
            start.and_then(|s| self.sample_start(hwnd, &tracked, s))
        } else {
            None
        };
        // 另一窗口的无效 START 不能清空原窗口的手调历史。这里只使用一次 GUI 核验。
        if evidence.is_some() && self.config.learn_manual_preferences && tracked.manual.is_none() {
            self.arm_learning(tracked.observed());
        }
        if let Some(current) = self.active.get_mut(&raw_hwnd(hwnd)) {
            if let Some(start) = evidence {
                current
                    .manual
                    .get_or_insert_with(Default::default)
                    .start(start);
            } else if let Some(cycle) = &mut current.manual {
                cycle.clear();
            }
            // 重复开始使来源不明，不能清掉既有程序写入污染。
            current.move_tainted_programmatic |= started.is_none()
                || current.in_move_size
                || rect.is_none()
                || (current.programmatic_until_ms != 0
                    && start_ms <= current.programmatic_until_ms);
            // 独立记录每个适配标记对本周期的影响；已取消的标记不再污染结束事件。
            for mark in &mut current.fit_write_marks {
                mark.overlaps_move |= mark.suppresses(start_ms);
            }
            current.move_started_at_ms = start_ms;
            current.in_move_size = true;
            current.move_start_rect = rect;
            if rect.is_some() {
                current.last_rect = rect;
            }
            if current.wait_tracking {
                current.wait_movesize_seen = true;
            }
        }
        Vec::new()
    }

    pub(super) fn on_move_size_end(
        &mut self,
        hwnd: HWND,
        now_ms: u64,
        sample: Option<&mut Option<super::ManualSample>>,
    ) -> Vec<ObservationEvent> {
        let Some(tracked) = self.tracked_cloned(hwnd) else {
            return Vec::new();
        };
        // 只收到 END 也不能证明等待期间没有拖动。
        if let Some(current) = self.active.get_mut(&raw_hwnd(hwnd)) {
            current.wait_movesize_seen |= current.wait_tracking;
        }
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
                identity: tracked.identity,
                observed_at_ms: now_ms,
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
                let event = ObservationEvent::ManualMoveSizeEnded {
                    identity: attempt.identity.expect("门禁通过必带已核实身份"),
                    app_key: attempt.app_key.clone(),
                    gate: make_gate(window.window_id, window.generation, build.app_id),
                    window,
                    started_at_ms: tracked.move_started_at_ms,
                    source: GeometrySource::ManualCompleted,
                    rect: build.rect,
                    work_area: build.work_area,
                    display_state: build.display_state,
                    signals: build.signals,
                    ended_at_ms: now_ms,
                };
                if let Some(out) = sample.filter(|_| build.dwm) {
                    *out = self.sample_end(&tracked, &event);
                }
                vec![event]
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
