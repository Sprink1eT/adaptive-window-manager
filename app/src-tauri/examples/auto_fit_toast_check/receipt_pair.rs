//! 单次回执与退出判定的纯规则。不访问输入设备或窗口。
#[derive(Default)]
pub(crate) struct ReceiptPair {
    armed_at: u32,
    pressed: bool,
}

impl ReceiptPair {
    pub(crate) fn arm(&mut self, tick: u32) {
        self.armed_at = tick;
    }

    pub(crate) fn in_window_for(&self, tick: u32, millis: u32) -> bool {
        (1..=millis).contains(&tick.wrapping_sub(self.armed_at))
    }

    pub(crate) fn advance(&mut self, is_down: bool, valid: bool) -> Option<bool> {
        match (valid, is_down, self.pressed) {
            (true, true, false) => {
                self.pressed = true;
                None
            }
            (true, false, true) => Some(true),
            _ => Some(false),
        }
    }
}

pub(crate) fn exit_requests_cancel(requested_code: Option<i32>, phase_ready: bool) -> bool {
    requested_code.is_none() || !phase_ready
}

pub(crate) fn confirmed_exit(app_code: i32, phase_code: Option<i32>, cancelled: bool) -> i32 {
    match phase_code {
        // 阶段证实清理后，取消只改变验收结论，仍可释放本轮测量锁。
        Some(code @ (0 | 1)) if app_code == code => i32::from(cancelled || code != 0),
        _ => 2,
    }
}

pub(crate) fn confirmed_release_tick(
    complete_pair: bool,
    foreground_matches: bool,
    released_at: u32,
    last_input: Option<u32>,
) -> Option<u32> {
    (complete_pair && foreground_matches && last_input == Some(released_at)).then_some(released_at)
}

#[derive(Default, PartialEq, Eq)]
pub(crate) struct HeightLogCounts {
    pub(crate) verified: usize,
    pub(crate) internal: usize,
    pub(crate) epoch: usize,
}

impl HeightLogCounts {
    pub(crate) fn observe(&mut self, line: &str) {
        self.epoch += line.matches("surfaceEpoch").count();
        let outcome = line
            .split_once("] ")
            .and_then(|(_, message)| message.strip_prefix("toast surface height outcome="))
            .and_then(|message| message.split_ascii_whitespace().next());
        match outcome {
            Some("Applied" | "Limited") => self.verified += 1,
            Some("internal") => self.internal += 1,
            _ => {}
        }
    }
}

pub(crate) fn click_hint_area(
    lower: wm_core::frame_geometry::Rect,
    region: wm_core::frame_geometry::Rect,
) -> Option<wm_core::frame_geometry::Rect> {
    let right = region.x.checked_add(region.width)?;
    let bottom = region.y.checked_add(region.height)?;
    if region.width > 0
        && region.height > 0
        && region.x >= lower.x
        && region.y >= lower.y
        && right <= lower.x.checked_add(lower.width)?
        && bottom <= lower.y.checked_add(lower.height)?
    {
        Some(region)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ClickSample {
    pub(crate) in_region: bool,
    pub(crate) root_hit: bool,
    pub(crate) foreground_kept: bool,
    pub(crate) frames_kept: bool,
}

#[derive(Default)]
pub(crate) struct ClickTally {
    pub(crate) down: u32,
    pub(crate) up: u32,
    pub(crate) inside: u32,
    pub(crate) root_hit: u32,
    pub(crate) foreground_kept: u32,
    pub(crate) frames_kept: u32,
    pub(crate) paired: bool,
}

impl ClickTally {
    pub(crate) fn record(&mut self, down: bool, sample: ClickSample) -> Result<(), &'static str> {
        if down {
            self.down += 1;
        } else {
            self.up += 1;
        }
        self.inside += u32::from(sample.in_region);
        self.root_hit += u32::from(sample.root_hit);
        self.foreground_kept += u32::from(sample.foreground_kept);
        self.frames_kept += u32::from(sample.frames_kept);

        if !sample.in_region {
            Err("outside_click_outside_region")
        } else if !sample.root_hit {
            Err("outside_click_root_mismatch")
        } else if !sample.foreground_kept {
            Err("outside_click_foreground_changed")
        } else if !sample.frames_kept {
            Err("outside_click_frame_changed")
        } else {
            Ok(())
        }
    }
}

pub(crate) fn cleanup_retry_ms(
    attempt: usize,
    error: Option<i32>,
    directory_not_empty: bool,
) -> Option<u64> {
    if !directory_not_empty && !matches!(error, Some(5 | 32 | 33 | 145)) {
        return None;
    }
    [100, 200, 400, 800, 1400].get(attempt).copied()
}

pub(crate) fn after_hint_tick<E>(
    paint: impl FnOnce() -> Result<(), E>,
    clock: impl FnOnce() -> u32,
) -> Result<u32, E> {
    paint()?;
    Ok(clock())
}
