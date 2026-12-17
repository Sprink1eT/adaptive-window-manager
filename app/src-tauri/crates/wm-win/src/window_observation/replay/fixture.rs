use windows::Win32::Foundation::HWND;
use wm_core::frame_geometry::Rect;

use super::{Role, Sample, State, Step, CLOCK_ORIGIN};
use crate::elevation::ElevationCheck;
use crate::process_privacy::PrivacyCheckVerdict;
use crate::window_observation::{AppKey, GuiSignals, ObservationApi};
use crate::window_snapshot::{
    SnapshotError, WindowFrame, WindowIdentity, WindowPlacement, WindowSnapshot, WindowState,
};

pub(super) const SLOT: HWND = HWND(std::ptr::without_provenance_mut(1));

/// 回放替身只接收脱敏样本。几何、进程键和句柄均为离线占位值。
#[derive(Default)]
pub(super) struct ReplayApi {
    now: u64,
    generation: u32,
    sample: Option<Sample>,
}

impl ReplayApi {
    pub(super) fn load(&mut self, step: &Step) {
        self.now = CLOCK_ORIGIN + u64::from(step.at_ms);
        self.generation = step.generation;
        self.sample = step.sample;
    }
}

impl ObservationApi for ReplayApi {
    fn independent_top_level(&self, _: HWND, _: &WindowIdentity) -> Option<bool> {
        self.sample
            .map(|sample| matches!(sample.role, Role::Independent))
    }

    fn snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError> {
        let sample = self.sample.ok_or(SnapshotError::WindowGone)?;
        assert_eq!(hwnd, SLOT);
        Ok(WindowSnapshot {
            identity: WindowIdentity::for_test(1, 1, 1, u64::from(self.generation)),
            placement: WindowPlacement {
                flags: 0,
                show_cmd: 0,
                min_pos: [0; 2],
                max_pos: [0; 2],
                normal_rect: [0; 4],
            },
            state: match sample.state {
                State::Normal => WindowState::Normal,
                State::Minimized => WindowState::Minimized,
                State::Maximized => WindowState::Maximized,
            },
            frame: WindowFrame::Minimized {
                raw_outer_edges: [0; 4],
            },
        })
    }

    fn owner_pid(&self, _: HWND) -> u32 {
        1
    }

    fn privacy_verdict(&self, _: HWND, _: &WindowIdentity, _: &[String]) -> PrivacyCheckVerdict {
        PrivacyCheckVerdict::Allowed
    }

    fn app_key(&self, _: HWND, _: &WindowIdentity) -> Option<AppKey> {
        Some(AppKey {
            text: String::from("app_00000000000000010000000000000000"),
        })
    }

    fn elevation(&self, _: HWND, _: &WindowIdentity) -> Result<ElevationCheck, SnapshotError> {
        Ok(ElevationCheck::Writable)
    }

    fn is_visible(&self, _: HWND) -> bool {
        self.sample.is_some_and(|sample| sample.visible)
    }

    fn is_cloaked(&self, _: HWND) -> Option<bool> {
        self.sample.map(|sample| sample.cloaked)
    }

    fn work_area(&self, _: HWND, _: &WindowIdentity) -> Option<Rect> {
        None
    }

    fn last_input_tick(&self) -> Option<u32> {
        self.sample?
            .input_ms
            .map(|offset| (CLOCK_ORIGIN as u32).wrapping_add_signed(offset))
    }

    fn tick_ms(&self) -> u64 {
        self.now
    }

    fn gui_signals(&self, _: HWND) -> Option<GuiSignals> {
        self.sample.map(|sample| GuiSignals {
            focused: sample.focused,
            caret_visible: sample.caret,
            in_move_size: sample.moving,
        })
    }

    fn top_level_windows(&self) -> Vec<HWND> {
        Vec::new()
    }
}
