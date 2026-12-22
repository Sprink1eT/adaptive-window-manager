//! 窗口实例分配：序列号与同槽代次单调递增，登记跟踪窗内部态。
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::WindowId;
use wm_core::frame_geometry::Rect;

use super::core::{raw_hwnd, ObservationCore, TrackedWindow};
use super::types::ObservationApi;
use super::{AppKey, ObservedWindow};
use crate::window_snapshot::WindowIdentity;

impl TrackedWindow {
    /// 自写保护标记的统一落点：保护窗内几何变化归程序性，与手动周期重叠整轮作废。
    pub(super) fn apply_programmatic_mark(&mut self, until_ms: u64) {
        self.hidden_create_at = None;
        self.launch_wait = None;
        self.programmatic_until_ms = until_ms;
        if self.in_move_size {
            self.move_tainted_programmatic = true;
        }
    }

    pub(super) fn observed(&self) -> ObservedWindow {
        ObservedWindow {
            token: self.token,
            window_id: self.window_id,
            generation: self.generation,
            app_id: self.app_key.as_ref().map(AppKey::app_id),
        }
    }
}

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn bump_generation(&mut self, raw: usize) -> u64 {
        let generation = self
            .generation_by_slot
            .get(&raw)
            .copied()
            .unwrap_or(0)
            .saturating_add(1);
        self.generation_by_slot.insert(raw, generation);
        generation
    }

    pub(super) fn note_slot_generation(&mut self, raw: usize) {
        let _ = self.bump_generation(raw);
    }

    pub(super) fn allocate_serial(&mut self) -> WindowId {
        let raw = self.next_serial;
        self.next_serial = self.next_serial.saturating_add(1);
        WindowId::new(raw).unwrap_or_else(|| WindowId::new(1).expect("1 必为有效 WindowId"))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert_tracked(
        &mut self,
        hwnd: HWND,
        identity: Option<WindowIdentity>,
        app_key: Option<AppKey>,
        known_existing: bool,
        announced_new: bool,
        last_rect: Option<Rect>,
    ) -> ObservedWindow {
        let raw = raw_hwnd(hwnd);
        if let Some(tracked) = self.active.get(&raw) {
            return tracked.observed();
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
        let tracked = TrackedWindow {
            token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
            window_id: self.allocate_serial(),
            generation: self.bump_generation(raw),
            identity,
            app_key,
            known_existing,
            announced_new,
            hidden: false,
            hidden_create_at: None,
            launch_wait: None,
            move_started_at_ms: 0,
            in_move_size: false,
            move_tainted_programmatic: false,
            move_start_rect: None,
            manual: None,
            last_rect,
            programmatic_until_ms: 0,
            fit_write_marks: Vec::new(),
            wait_tracking: false,
            wait_baseline_tick: None,
            wait_movesize_seen: false,
        };
        let observed = tracked.observed();
        self.active.insert(raw, tracked);
        observed
    }
}
