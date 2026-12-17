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
