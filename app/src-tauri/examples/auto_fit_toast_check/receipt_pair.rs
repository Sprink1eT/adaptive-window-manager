//! 单次回执与退出判定的纯规则。不访问输入设备或窗口。
use std::time::Instant;

pub(crate) const ENTRY_CLICK_WINDOW_MS: u32 = 20_000;

pub(crate) struct Preparation {
    deadline: Instant,
    probe_started: bool,
    retry_used: bool,
}

impl Preparation {
    pub(crate) fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            probe_started: false,
            retry_used: false,
        }
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        (!self.probe_started).then_some(self.deadline)
    }

    pub(crate) fn retry(&mut self, now: Instant) -> Result<Instant, &'static str> {
        let deadline = self.deadline().ok_or("entry_probe_started")?;
        if now >= deadline {
            return Err("probe_input_idle_timeout");
        }
        if self.retry_used {
            return Err("entry_retry_used");
        }
        self.retry_used = true;
        Ok(deadline)
    }

    pub(crate) fn start_probe(&mut self) {
        self.probe_started = true;
    }
}

#[derive(Default)]
pub(crate) struct ReceiptPair {
    armed_at: u32,
    pressed: bool,
    unexpected_input: bool,
    entry_down: Option<u32>,
}

impl ReceiptPair {
    pub(crate) fn arm(&mut self, tick: u32) {
        self.armed_at = tick;
    }

    pub(crate) fn in_window_for(&self, tick: u32, millis: u32) -> bool {
        (1..=millis).contains(&tick.wrapping_sub(self.armed_at))
    }

    pub(crate) fn entry_button(
        &mut self,
        message: u32,
        on_receiver: bool,
        tick: u32,
    ) -> Result<Option<bool>, &'static str> {
        let Some(down) = self
            .classify_button(message, on_receiver, tick, ENTRY_CLICK_WINDOW_MS)
            .map_err(|()| {
                if !on_receiver && matches!(message, 0x0201 | 0x0202) {
                    "entry_wrong_window"
                } else {
                    "entry_unexpected_input"
                }
            })?
        else {
            return Ok(None);
        };
        if down {
            self.entry_down = Some(tick);
        } else if self
            .entry_down
            .is_some_and(|pressed| tick.wrapping_sub(pressed) > ENTRY_CLICK_WINDOW_MS)
        {
            return Err("entry_click_pair_invalid");
        }
        Ok(Some(down))
    }

    pub(crate) fn mouse_button(
        &mut self,
        message: u32,
        on_receiver: bool,
        tick: u32,
    ) -> Result<Option<bool>, &'static str> {
        self.classify_button(message, on_receiver, tick, 12_000)
            .map_err(|()| "outside_unexpected_input")
    }

    fn classify_button(
        &mut self,
        message: u32,
        on_receiver: bool,
        tick: u32,
        millis: u32,
    ) -> Result<Option<bool>, ()> {
        if self.unexpected_input {
            return Err(());
        }
        match message {
            // 只放行指定对照窗在布防后的客户端左键配对。提前的左键不能作证。
            0x0201 | 0x0202 if on_receiver => Ok(self
                .in_window_for(tick, millis)
                .then_some(message == 0x0201)),
            // WM_MOUSEMOVE、WM_NCMOUSEMOVE 和非输入消息不影响配对。
            // 其余按键、指针动作及输入消息只按种类拒绝，不读取负载。
            0x007b
            | 0x00a1..=0x00ad
            | 0x00ff
            | 0x0100..=0x0109
            | 0x010d..=0x010f
            | 0x0119
            | 0x0201..=0x020e
            | 0x0240..=0x0247
            | 0x024e
            | 0x024f
            | 0x0286
            | 0x0290
            | 0x0291
            | 0x0319 => {
                // 布防同 tick 的其他输入也拒绝，后续对照窗左键不能重置此错误。
                self.unexpected_input = true;
                Err(())
            }
            _ => Ok(None),
        }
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
    cleanup_backoff_ms(attempt)
}

pub(crate) fn cleanup_backoff_ms(attempt: usize) -> Option<u64> {
    [100, 200, 400, 800, 1400].get(attempt).copied()
}

pub(crate) fn after_hint_tick<E>(
    paint: impl FnOnce() -> Result<(), E>,
    clock: impl FnOnce() -> u32,
) -> Result<u32, E> {
    paint()?;
    Ok(clock())
}

pub(crate) fn baseline_status(foreground: bool, identity: bool) -> Result<(), &'static str> {
    if !foreground {
        return Err("baseline_foreground_changed");
    }
    if !identity {
        return Err("baseline_identity_changed");
    }
    Ok(())
}

pub(crate) fn observed_input(
    previous: u32,
    current: Option<u32>,
) -> Result<Option<u32>, &'static str> {
    let current = current.ok_or("baseline_input_read")?;
    if previous != current {
        return Err("baseline_input_changed");
    }
    Ok(None)
}

pub(crate) fn probe_deadline(now: Instant, deadline: Instant) -> Result<(), &'static str> {
    if now >= deadline {
        return Err("probe_input_idle_timeout");
    }
    Ok(())
}

pub(crate) fn probe_can_start(
    now: u32,
    accepted_release: u32,
    current_input: Option<u32>,
    production_idle_ms: u32,
) -> Result<bool, &'static str> {
    let current_input = current_input.ok_or("baseline_input_read")?;
    if current_input != accepted_release {
        return Err("baseline_input_changed");
    }
    let age = now.wrapping_sub(accepted_release);
    if age > i32::MAX as u32 {
        return Err("probe_input_clock_unverified");
    }
    Ok(age >= production_idle_ms.saturating_add(300))
}

#[derive(Default)]
pub(crate) struct ObservationCounts {
    pub(crate) auxiliary_candidate: u32,
    pub(crate) unexpected_candidate: u32,
    pub(crate) permission_denied: u32,
    pub(crate) permission_unknown: u32,
    pub(crate) interaction_unknown: u32,
    pub(crate) unknown_origin: u32,
    pub(crate) duplicate_event: u32,
    pub(crate) existing_at_startup: u32,
    pub(crate) other: u32,
}

impl ObservationCounts {
    pub(crate) fn candidate(
        &mut self,
        on_time: bool,
        expected: bool,
        known_auxiliary: bool,
    ) -> Result<bool, &'static str> {
        if !on_time {
            return Err("target_observation_timeout");
        }
        if expected {
            return Ok(true);
        }
        if known_auxiliary {
            self.auxiliary_candidate = self.auxiliary_candidate.saturating_add(1);
            return Ok(false);
        }
        self.unexpected_candidate = self.unexpected_candidate.saturating_add(1);
        Err("target_observation_wrong_candidate")
    }

    pub(crate) fn note(&mut self, code: &str) {
        let count = match code {
            "permission_denied" => &mut self.permission_denied,
            "permission_unknown" => &mut self.permission_unknown,
            "interaction_unknown" => &mut self.interaction_unknown,
            "unknown_origin" => &mut self.unknown_origin,
            "duplicate_event" => &mut self.duplicate_event,
            "existing_at_startup" => &mut self.existing_at_startup,
            _ => &mut self.other,
        };
        *count = count.saturating_add(1);
    }
}

pub(crate) fn cached_auxiliary_matches<T: Eq>(
    cached: &[T],
    candidate: &T,
    still_current: impl FnOnce(&T) -> bool,
) -> bool {
    cached.contains(candidate) && still_current(candidate)
}
