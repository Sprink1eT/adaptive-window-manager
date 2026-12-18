//! #266 单卡场景。只从同进程空白对照窗的消息泵获取回执。
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use adaptive_wm::ipc::auto_fit::AutoFitToastPhase;
use adaptive_wm::ipc::types::UndoPhase;
use tauri::Manager;
use wm_core::frame_geometry::Rect;
use wm_win::window_actions::snapshot_for_identity;
use wm_win::window_snapshot::{WindowFrame, WindowIdentity, WindowSnapshot};

use super::receipt_pair::{
    click_hint_area, confirmed_release_tick, ClickSample, ClickTally, HeightLogCounts, ReceiptPair,
};
use super::{fail, foreground, is_visible, require, ui, visible_rect, Ctx};

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Outside,
    Undo,
    Stack(super::stack::Action),
    FailedCard { outside: bool, open_main: bool },
    Legacy,
}

const LOCK_PATH: &str = r"G:\Temp\awm-spike-measure.lock";

#[link(name = "kernel32")]
extern "system" {
    fn SetFileInformationByHandle(
        handle: *mut c_void,
        class: i32,
        data: *const c_void,
        size: u32,
    ) -> i32;
}

pub(super) struct RunLock(File);

impl RunLock {
    pub(super) fn acquire(root_name: &str) -> std::io::Result<Self> {
        let mut lock = Self(
            OpenOptions::new()
                .write(true)
                .access_mode(0x4001_0000) // GENERIC_WRITE | DELETE
                .create_new(true)
                .share_mode(1) // 只共享只读访问，以便核对异常退出后的锁归属。
                .open(LOCK_PATH)?,
        );
        if let Err(error) = writeln!(
            lock.0,
            "owner=auto_fit_toast_check pid={} isolated_root={root_name}",
            std::process::id()
        )
        .and_then(|()| lock.0.sync_all())
        {
            let _ = lock.release();
            return Err(error);
        }
        Ok(lock)
    }

    pub(super) fn release(self) -> bool {
        // FileDispositionInfo：由原持有句柄删除，避免关闭后按路径误删他人的锁。
        let delete = 1_u8;
        unsafe {
            SetFileInformationByHandle(
                self.0.as_raw_handle(),
                4,
                (&delete as *const u8).cast(),
                std::mem::size_of_val(&delete) as u32,
            ) != 0
        }
    }
}

pub(super) struct ReceiptWatch {
    pub(super) receiver: usize,
    lower: WindowIdentity,
    lower_rect: Rect,
    toast_hwnd: usize,
    toast: WindowIdentity,
    toast_rect: Rect,
    region: Rect,
    armed_at: Instant,
    not_after: Option<Instant>,
    pair: ReceiptPair,
    tally: Arc<Mutex<ClickTally>>,
    result: Sender<Result<u32, &'static str>>,
}

impl ReceiptWatch {
    pub(super) fn still_valid(&self) -> bool {
        self.not_after.is_none_or(|until| Instant::now() < until)
            && foreground() == self.receiver
            && self.frames_kept()
    }

    pub(super) fn clear_hint_after_receipt(&self) -> bool {
        self.not_after.is_some()
    }

    fn frames_kept(&self) -> bool {
        is_visible(self.receiver)
            && is_visible(self.toast_hwnd)
            && window_rect(&self.lower) == Some(self.lower_rect)
            && window_rect(&self.toast) == Some(self.toast_rect)
    }

    pub(super) fn hint_area(&self) -> Option<Rect> {
        click_hint_area(self.lower_rect, self.region)
    }

    pub(super) fn arm(&mut self, tick: u32) {
        self.pair.arm(tick);
        self.armed_at = Instant::now();
    }

    pub(super) fn observe(
        &mut self,
        hwnd: usize,
        message: u32,
        tick: u32,
        point: impl FnOnce() -> (i32, i32),
    ) -> Option<Result<(), &'static str>> {
        let down = match self.pair.mouse_button(message, hwnd == self.receiver, tick) {
            Ok(down) => down?,
            Err(code) => return Some(Err(code)),
        };
        if self.armed_at.elapsed() >= Duration::from_secs(12)
            || self.not_after.is_some_and(|until| Instant::now() >= until)
        {
            return Some(Err("outside_click_timeout"));
        }
        let (x, y) = point();
        let sample = ClickSample {
            in_region: contains(self.region, x, y),
            root_hit: ui::window_at(x, y) == self.receiver,
            foreground_kept: foreground() == self.receiver,
            frames_kept: self.frames_kept(),
        };
        let recorded = self
            .tally
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .record(down, sample);
        if let Err(code) = recorded {
            return Some(Err(code));
        }
        self.pair
            .advance(down, true)
            .map(|paired| paired.then_some(()).ok_or("outside_click_order_invalid"))
    }

    pub(super) fn finish(self, paired: Result<(), &'static str>, released_at: u32) {
        self.tally
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .paired = paired.is_ok();
        let result = paired.and_then(|()| {
            if !self.still_valid() {
                return Err("outside_release_state_changed");
            }
            confirmed_release_tick(
                true,
                foreground() == self.receiver,
                released_at,
                ui::last_input_tick(),
            )
            .ok_or("outside_release_input_mismatch")
        });
        let _ = self.result.send(result);
    }
}

fn contains(rect: Rect, x: i32, y: i32) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

pub(super) fn window_rect(identity: &WindowIdentity) -> Option<Rect> {
    match snapshot_for_identity(identity).ok()?.frame {
        WindowFrame::Current(bounds) => Some(bounds.outer),
        WindowFrame::Minimized { .. } => None,
    }
}

pub(super) fn former_toast_rect(handle: &tauri::AppHandle<tauri::Wry>) -> (Rect, f64) {
    let monitor = handle
        .primary_monitor()
        .ok()
        .flatten()
        .unwrap_or_else(|| fail("primary_monitor_unverified"));
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    require(scale.is_finite() && scale > 0.0, "primary_scale_invalid");
    let dip = |logical: f64| (logical * scale).round() as i32;
    let (width, height, margin) = (dip(320.0), dip(144.0), dip(12.0));
    let (work_w, work_h) = (area.size.width as i32, area.size.height as i32);
    require(
        work_w >= width + margin && work_h >= height + margin + dip(48.0),
        "primary_work_area_small",
    );
    (
        Rect {
            x: area.position.x + work_w - margin - width,
            y: area.position.y + work_h - margin - height,
            width,
            height,
        },
        scale,
    )
}

pub(super) fn focus_baseline(ctx: &mut Ctx, handle: &tauri::AppHandle<tauri::Wry>) -> usize {
    focus_baseline_at(ctx, former_toast_rect(handle))
}

pub(super) fn focus_baseline_at(ctx: &mut Ctx, (rect, scale): (Rect, f64)) -> usize {
    let extra = (48.0 * scale).round() as i32;
    let hwnd = ctx.create(
        0x0000_0080, // WS_EX_TOOLWINDOW：不参与生产业务窗适配。
        "BUTTON",
        "",
        0x8000_8400, // WS_POPUP | BS_FLAT | BS_TOP：文字放在提示宿主上方。
        rect.x,
        rect.y - extra,
        rect.width,
        rect.height + extra,
    );
    let identity = ui::owned_identity(hwnd).unwrap_or_else(|| fail("entry_identity_read"));
    let initial = foreground();
    let original = ctx
        .ui
        .show(hwnd, identity)
        .unwrap_or_else(|code| fail(code));
    require(foreground() == initial, "entry_show_changed_foreground");
    let WindowFrame::Current(frame) = original.frame else {
        fail("entry_physical_frame");
    };
    println!(
        "OBSERVED stage=entry primary_dpi={} lower={:?} foreground=false",
        (scale * 96.0).round() as i32,
        frame.outer
    );
    ctx.seat(hwnd, identity);
    hwnd
}

pub(super) fn run(
    ctx: &mut Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    baseline: usize,
    mode: Mode,
) {
    let lower = ui::owned_identity(baseline).unwrap_or_else(|| fail("baseline_identity_read"));
    let (_, original) = ctx.create_target(Rect {
        x: 150,
        y: 150,
        width: 380,
        height: 280,
    });
    let (serial, _, _) = ctx.wait_new(original.identity);
    ctx.wait_adapted(serial);
    require(
        visible_rect(&original.identity).is_some_and(
            |r| matches!(original.frame, WindowFrame::Current(before) if r != before.visible),
        ),
        "target_adapted_frame_missing",
    );
    ctx.require_quiet();
    let shown = ctx
        .runtime
        .auto_fit_toast_state_ipc()
        .unwrap_or_else(|| fail("single_toast_missing"));
    require(
        shown.phase == AutoFitToastPhase::Shown && shown.toast_seq == 1,
        "single_toast_state_mismatch",
    );
    require(foreground() == baseline, "baseline_foreground_changed");
    require(
        ctx.runtime.undo_state_ipc().is_ok_and(|state| {
            state.phase == UndoPhase::Idle && state.history_depth == 1 && state.failed_count == 0
        }),
        "single_toast_undo_depth",
    );

    match mode {
        Mode::Outside => outside(ctx, handle, baseline, lower, &shown.toast_id),
        Mode::Undo => {
            let expected = UndoExpectation {
                original,
                history_depth: 0,
                deadline: Instant::now() + Duration::from_secs(12),
                failure: "single_card_undo",
            };
            undo(ctx, baseline, lower, &shown.toast_id, expected);
        }
        Mode::Legacy | Mode::Stack(_) | Mode::FailedCard { .. } => unreachable!(),
    }
}

fn outside(
    ctx: &mut Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    baseline: usize,
    lower: WindowIdentity,
    toast_id: &str,
) {
    println!("STAGE name=surface");
    let (former, scale) = former_toast_rect(handle);
    let deadline = Instant::now() + Duration::from_secs(4);
    let (toast_hwnd, toast, rect) = loop {
        ctx.require_quiet();
        let host = handle
            .get_webview_window("auto-fit-toast")
            .and_then(|w| w.hwnd().ok())
            .map_or(0, |h| h.0 as usize);
        if let Some((identity, rect)) =
            ui::owned_identity(host).and_then(|id| window_rect(&id).map(|r| (id, r)))
        {
            if is_visible(host) && rect.height < former.height && rect.y > former.y {
                break (host, identity, rect);
            }
        }
        require(Instant::now() < deadline, "surface_shrink_unverified");
        std::thread::sleep(Duration::from_millis(25));
    };
    let lower_rect = window_rect(&lower).unwrap_or_else(|| fail("baseline_frame_read"));
    println!(
        "OBSERVED stage=surface primary_dpi={} host={rect:?} lower={lower_rect:?} foreground={}",
        (scale * 96.0).round() as i32,
        foreground() == baseline
    );
    require(
        rect.x == former.x && rect.width == former.width,
        "surface_width_or_x_mismatch",
    );
    require(
        rect.y + rect.height == former.y + former.height,
        "surface_bottom_mismatch",
    );
    let region = Rect {
        height: rect.y - former.y,
        ..former
    };
    require(
        contains(lower_rect, region.x, region.y),
        "outside_region_not_covered",
    );
    require(
        contains(
            lower_rect,
            region.x + region.width - 1,
            region.y + region.height - 1,
        ),
        "outside_region_not_covered",
    );
    ctx.require_quiet();
    require(
        ui::window_at(region.x + region.width / 2, region.y + region.height / 2) == baseline,
        "outside_region_hit_mismatch",
    );
    let released_at = wait_outside_click(
        ctx, baseline, lower, lower_rect, toast_hwnd, toast, rect, region, None,
    );
    ctx.require_active();
    let current = ctx.runtime.auto_fit_toast_state_ipc();
    require(
        is_visible(baseline) && window_rect(&lower) == Some(lower_rect),
        "outside_lower_frame_or_identity_changed",
    );
    let valid = current
        .is_some_and(|s| s.toast_id == toast_id && s.phase == AutoFitToastPhase::Shown)
        && foreground() == baseline
        && is_visible(toast_hwnd)
        && window_rect(&toast) == Some(rect);
    // 操作员可以把光标移动到预期区域。这里只拒绝已经送达的 UP 之后出现的新输入。
    require(
        confirmed_release_tick(
            true,
            foreground() == baseline,
            released_at,
            ui::last_input_tick(),
        )
        .is_some(),
        "outside_input_after_release",
    );
    ctx.check(
        "single_card_outside",
        valid,
        "同一提示仍显示；对照窗在预期区收到按下和抬起，前台及宿主位置保持",
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn wait_outside_click(
    ctx: &mut Ctx,
    baseline: usize,
    lower: WindowIdentity,
    lower_rect: Rect,
    toast_hwnd: usize,
    toast: WindowIdentity,
    rect: Rect,
    region: Rect,
    not_after: Option<Instant>,
) -> u32 {
    require(
        not_after.is_none_or(|until| Instant::now() < until),
        "outside_click_timeout",
    );
    let (result, received) = channel();
    let tally = Arc::new(Mutex::new(ClickTally::default()));
    let watch = ReceiptWatch {
        receiver: baseline,
        lower,
        lower_rect,
        toast_hwnd,
        toast,
        toast_rect: rect,
        region,
        armed_at: Instant::now(),
        not_after,
        pair: ReceiptPair::default(),
        tally: tally.clone(),
        result,
    };
    ctx.require_quiet();
    let (_, _, quiet_tick) = ctx
        .permit
        .filter(|(hwnd, identity, _)| *hwnd == baseline && *identity == lower)
        .unwrap_or_else(|| fail("outside_permit_missing"));
    ctx.ui
        .present_click(watch, quiet_tick)
        .unwrap_or_else(|code| fail(code));
    println!("STAGE name=outside_click");
    let deadline = Instant::now() + Duration::from_secs(12);
    let deadline = not_after.map_or(deadline, |until| deadline.min(until));
    let surface = ReceiptSurface {
        hwnd: toast_hwnd,
        exact_frame: not_after.map(|_| (toast, rect)),
    };
    let result = receive_outside_click(
        ctx, baseline, lower, lower_rect, surface, received, deadline,
    );
    let tally = tally.lock().unwrap_or_else(|error| error.into_inner());
    println!("OBSERVED stage=outside_receipt down={} up={} in_region={} root_hit={} foreground_kept={} frames_kept={} paired={}",
        tally.down, tally.up, tally.inside, tally.root_hit, tally.foreground_kept, tally.frames_kept, tally.paired);
    result.unwrap_or_else(|code| fail(code))
}

struct ReceiptSurface {
    hwnd: usize,
    exact_frame: Option<(WindowIdentity, Rect)>,
}

fn receive_outside_click(
    ctx: &Ctx,
    baseline: usize,
    lower: WindowIdentity,
    lower_rect: Rect,
    surface: ReceiptSurface,
    received: std::sync::mpsc::Receiver<Result<u32, &'static str>>,
    deadline: Instant,
) -> Result<u32, &'static str> {
    loop {
        if ctx.cancelled.load(Ordering::Acquire) {
            return Err("exit_requested");
        }
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or("outside_click_timeout")?;
        if foreground() != baseline {
            return Err("outside_foreground_changed");
        }
        if !is_visible(baseline) || window_rect(&lower) != Some(lower_rect) {
            return Err("outside_lower_frame_or_identity_changed");
        }
        if !is_visible(surface.hwnd) {
            return Err("outside_surface_not_visible");
        }
        if surface
            .exact_frame
            .is_some_and(|(identity, rect)| window_rect(&identity) != Some(rect))
        {
            return Err("outside_surface_frame_or_identity_changed");
        }
        match received.recv_timeout(left.min(Duration::from_millis(25))) {
            Ok(result) if Instant::now() < deadline => return result,
            Ok(_) => return Err("outside_click_timeout"),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("outside_receipt_disconnected")
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

pub(super) struct UndoExpectation {
    pub(super) original: WindowSnapshot,
    pub(super) history_depth: u32,
    pub(super) deadline: Instant,
    pub(super) failure: &'static str,
}

pub(super) fn undo(
    ctx: &mut Ctx,
    baseline: usize,
    lower: WindowIdentity,
    toast_id: &str,
    expected: UndoExpectation,
) {
    ctx.require_quiet();
    let (_, _, before) = ctx.permit.unwrap_or_else(|| fail("undo_permit_missing"));
    require(
        ctx.ui.prompt(baseline, lower, ui::Prompt::Undo),
        "undo_prompt_write",
    );
    ctx.require_quiet();
    require(
        Instant::now() < expected.deadline,
        "undo_action_window_elapsed",
    );
    let armed = ui::input_clock();
    println!("STAGE name=undo_click");
    let mut action_seen = false;
    let mut stable = 0;
    while Instant::now() < expected.deadline && foreground() == baseline {
        ctx.require_active();
        ui::verify_baseline(baseline, lower).unwrap_or_else(|code| fail(code));
        if let Some(state) = ctx.runtime.auto_fit_toast_state_ipc() {
            if state.toast_id != toast_id {
                break;
            }
            if state.phase == AutoFitToastPhase::Consumed && !action_seen {
                let tick =
                    super::failed_rules::action_boundary(before, armed, ui::last_input_tick())
                        .unwrap_or_else(|| fail("undo_input_boundary"));
                println!("OBSERVED stage=undo_progress same_round=true consumed=true input_boundary=true click_pair_unverified=true");
                ctx.permit = Some((baseline, lower, tick));
                action_seen = true;
            }
            if action_seen {
                ctx.require_quiet();
            }
            let settled = ctx.runtime.undo_state_ipc().is_ok_and(|state| {
                state.phase == UndoPhase::Idle
                    && state.history_depth == expected.history_depth
                    && state.failed_count == 0
                    && state.last_failure.is_none()
            });
            if settled
                && state.phase == AutoFitToastPhase::Consumed
                && restored_both_frames(&expected.original)
            {
                stable += 1;
            } else {
                stable = 0;
            }
            if stable == 3 {
                ctx.require_quiet();
                println!("OBSERVED stage=undo_restored same_round=true visible_frame=true outer_frame=true show_cmd=true foreground=true");
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    super::unverified(expected.failure);
}

fn restored_both_frames(original: &WindowSnapshot) -> bool {
    snapshot_for_identity(&original.identity).is_ok_and(|snapshot| {
        let same_frames = match (snapshot.frame, original.frame) {
            (WindowFrame::Current(now), WindowFrame::Current(before)) => {
                now.outer == before.outer && now.visible == before.visible
            }
            _ => false,
        };
        same_frames && snapshot.placement.show_cmd == original.placement.show_cmd
    })
}

pub(super) fn summarize_height_log(root: &super::fixture_cleanup::OwnedRoot) -> i32 {
    use super::run_verdict::{FAIL, PASS, PHASE_UNVERIFIED};

    let Ok(mut file) = root.open_height_log() else {
        println!("UNVERIFIED code=height_log_unavailable");
        return PHASE_UNVERIFIED;
    };
    let first = read_height_log(&mut file);
    // 高度日志由异步阻塞线程写盘，停机没有 drain 屏障。只以同一文件句柄有限复读。
    std::thread::sleep(Duration::from_millis(150));
    if root.verify_runtime_paths().is_err() {
        println!("UNVERIFIED code=height_log_identity_changed");
        return PHASE_UNVERIFIED;
    }
    let Some(last) = read_height_log(&mut file) else {
        println!("UNVERIFIED code=height_log_unreadable");
        return PHASE_UNVERIFIED;
    };
    let stable = first.as_ref() == Some(&last);
    let counts = last.0;
    println!(
        "OBSERVED stage=post_shutdown_height_log_snapshot verified={} internal={} surface_epoch={} stable={stable}",
        counts.verified, counts.internal, counts.epoch
    );
    if counts.internal != 0
        || counts.epoch != 0
        || first.is_some_and(|(counts, _)| counts.internal != 0 || counts.epoch != 0)
    {
        eprintln!("FAIL code=height_log_invalid");
        return FAIL;
    }
    if !stable {
        println!("UNVERIFIED code=height_log_snapshot_changed");
        return PHASE_UNVERIFIED;
    }
    if counts.verified == 0 {
        println!("UNVERIFIED code=height_log_no_verified_outcomes");
        return PHASE_UNVERIFIED;
    }
    PASS
}

fn read_height_log(file: &mut File) -> Option<(HeightLogCounts, u64)> {
    use std::io::{BufRead, Seek};
    file.rewind().ok()?;
    let bytes = file.metadata().ok()?.len();
    let mut counts = HeightLogCounts::default();
    for line in std::io::BufReader::new(file).lines() {
        counts.observe(&line.ok()?);
    }
    Some((counts, bytes))
}
