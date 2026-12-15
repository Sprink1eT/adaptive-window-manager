//! 焦点闸门与 phase_focus（#168 第 3 轮）：观察 tap 一次性有界闸门截住
//! 新窗事件，回读确认前台与焦点在放行适配之前已落到对照窗。

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{within, Ctx};
use crate::ffi::TestWindow;

/// 观察 tap 有界闸门上限：超时自动放行并置超时标志（焦点阶段专用）。
#[cfg(windows)]
const GATE_TIMEOUT: Duration = Duration::from_secs(5);

/// 一次性有界闸门（第 3 轮）：布防后仅第一条 NewWindowAppeared 被截住——
/// tap 先转发事件给夹具再阻塞观察线程，生产工作线程收不到该事件即不会
/// 写窗；放行或超时后自动解除。默认未布防时 tap 完全不阻塞。
#[cfg(windows)]
pub(crate) struct FocusGate {
    state: Mutex<FocusGateState>,
    released: Condvar,
}

#[cfg(windows)]
#[derive(Clone, Copy, Default)]
struct FocusGateState {
    armed: bool,
    intercepted: bool,
    timed_out: bool,
    released: bool,
}

#[cfg(windows)]
impl FocusGate {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(FocusGateState::default()),
            released: Condvar::new(),
        }
    }

    pub(crate) fn arm(&self) {
        let mut state = self.state.lock().expect("闸门锁中毒");
        *state = FocusGateState {
            armed: true,
            ..FocusGateState::default()
        };
    }

    /// 有界等待“已截住”标记（转发与标记间的竞态窗口收敛于此）。
    pub(crate) fn wait_intercepted(&self, timeout: Duration) -> bool {
        let mut state = self.state.lock().expect("闸门锁中毒");
        let deadline = std::time::Instant::now() + timeout;
        while !state.intercepted {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (guard, _) = self
                .released
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
        }
        true
    }

    pub(crate) fn timed_out(&self) -> bool {
        self.state.lock().expect("闸门锁中毒").timed_out
    }

    pub(crate) fn release(&self) {
        let mut state = self.state.lock().expect("闸门锁中毒");
        state.released = true;
        self.released.notify_all();
    }

    /// tap 侧截住逻辑：仅布防后的第一条新窗事件有界等待放行。
    pub(super) fn intercept_once(&self) {
        let mut state = self.state.lock().expect("闸门锁中毒");
        if !state.armed || state.intercepted {
            return;
        }
        state.armed = false;
        state.intercepted = true;
        self.released.notify_all();
        let deadline = std::time::Instant::now() + GATE_TIMEOUT;
        while !state.released {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                state.timed_out = true;
                break;
            }
            let (guard, result) = self
                .released
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
            if result.timed_out() && !state.released {
                state.timed_out = true;
                break;
            }
        }
    }
}

/// 一次前台/焦点采样（仅句柄相等性，绝不输出数值）。
struct FgSample {
    fg: crate::ffi::Wnd,
    focus: crate::ffi::Wnd,
}

fn sample_fg() -> FgSample {
    FgSample {
        fg: crate::ffi::foreground_window(),
        focus: crate::ffi::focus_window(),
    }
}

/// 焦点回读有界上限：每次真实回读（GetForegroundWindow/GetFocus），不以睡眠代替。
const FOCUS_READBACK_TIMEOUT: Duration = Duration::from_secs(1);
/// 回读重试间隔（毫秒级短歇，仅控制重试频率）。
const FOCUS_READBACK_INTERVAL: Duration = Duration::from_millis(10);

/// 把前台与键盘焦点切到对照窗并有界回读确认；失败返回脱敏原因码。
fn confirm_active_focus(
    active: &crate::ffi::TestWindow,
    win: &TestWindow,
) -> Result<(), &'static str> {
    let set_ok = crate::ffi::try_activate(active.handle());
    let deadline = Instant::now() + FOCUS_READBACK_TIMEOUT;
    loop {
        let fg = crate::ffi::foreground_window();
        let focus = crate::ffi::focus_window();
        let fg_on_active = fg.same(&active.handle()) && !fg.same(&win.handle());
        let focus_on_active = focus.same(&active.handle()) && !focus.same(&win.handle());
        if fg_on_active && focus_on_active {
            return if set_ok {
                Ok(())
            } else {
                Err("activate_rejected")
            };
        }
        if Instant::now() >= deadline {
            return Err(if fg.is_null() || focus.is_null() {
                "readback_null"
            } else if !set_ok {
                "activate_rejected"
            } else if !fg.same(&active.handle()) {
                "fg_not_active"
            } else {
                "focus_not_active"
            });
        }
        std::thread::sleep(FOCUS_READBACK_INTERVAL);
    }
}

/// 前台/焦点不被适配夺走（第 3 轮）：先建目标并以观察闸门截住其事件，
/// 把前台与焦点切到对照窗并回读确认后才放行真实适配，写后复核全套证据。
pub(super) fn phase_focus(ctx: &mut Ctx) {
    let mut active = crate::ffi::TestWindow::create_button(900, 120, 220, 80);
    let button_info = ctx.wait_new_window("活跃靶窗出现");
    let _ = ctx.wait_outcome(button_info.serial, Duration::from_secs(10), "活跃靶窗判定");
    // 布防一次性闸门后建目标窗：夹具拿到事件时生产侧尚未收到该事件。
    ctx.gate.arm();
    let mut win = TestWindow::create_target(300, 200, 520, 360);
    let edges_before = win.edges();
    let info = ctx.wait_new_window("焦点对照新窗");
    let intercepted = ctx.gate.wait_intercepted(Duration::from_secs(1));
    let activate_fail: Option<String> = if !intercepted {
        Some("gate_not_intercepted".to_owned())
    } else {
        confirm_active_focus(&active, &win).err().map(str::to_owned)
    };
    // 确认通过与否都放行闸门；截住时长不计入 <100ms 统计（uncounted 等待）。
    ctx.gate.release();
    println!(
        "focus gate intercepted={intercepted} timed_out={} activate_fail={activate_fail:?} (gate-held time excluded from <100ms stats)",
        ctx.gate.timed_out()
    );
    let outcome = ctx.wait_outcome_uncounted(info.serial, Duration::from_secs(10), "焦点对照判定");
    let timed_out = ctx.gate.timed_out();
    let target = ctx.good_target.expect("良好目标几何");
    let s2 = sample_fg();
    let fg_ok = s2.fg.same(&active.handle()) && !s2.fg.same(&win.handle());
    let focus_ok = s2.focus.same(&active.handle()) && !s2.focus.same(&win.handle());
    let geom_ok = within(ctx.visible(&info.identity), target);
    let edges_changed = win.edges() != edges_before;
    let all_ok = activate_fail.is_none()
        && !timed_out
        && outcome.adapted
        && outcome.changed
        && outcome.reason_code == "succeeded"
        && geom_ok
        && edges_changed
        && fg_ok
        && focus_ok;
    ctx.check(
        "focus_kept",
        all_ok,
        &format!(
            "gate_intercepted={intercepted} gate_timed_out={timed_out} \
             activate_fail={activate_fail:?} adapted={} changed={} reason={} \
             geom_ok={geom_ok} edges_changed={edges_changed} fg_active={fg_ok} focus_active={focus_ok}",
            outcome.adapted, outcome.changed, outcome.reason_code
        ),
    );
    let _ = ctx.rt().execute_auto_fit_undo_last();
    win.destroy();
    active.destroy();
    ctx.drain_events_quiet(Duration::from_millis(400));
}
