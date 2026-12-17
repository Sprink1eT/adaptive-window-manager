//! #266 单卡场景。只从同进程空白对照窗的消息泵获取回执。
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

use adaptive_wm::ipc::auto_fit::AutoFitToastPhase;
use adaptive_wm::ipc::types::UndoPhase;
use tauri::Manager;
use wm_core::frame_geometry::Rect;
use wm_win::window_actions::snapshot_for_identity;
use wm_win::window_snapshot::{WindowFrame, WindowIdentity, WindowSnapshot};

use super::receipt_pair::ReceiptPair;
use super::{foreground, is_visible, phases, ui, visible_rect, Ctx};

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Outside,
    Undo,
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
    pair: ReceiptPair,
    result: Sender<bool>,
}

impl ReceiptWatch {
    pub(super) fn still_valid(&self) -> bool {
        foreground() == self.receiver
            && is_visible(self.receiver)
            && is_visible(self.toast_hwnd)
            && window_rect(&self.lower) == Some(self.lower_rect)
            && window_rect(&self.toast) == Some(self.toast_rect)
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
        x: i32,
        y: i32,
    ) -> Option<bool> {
        const DOWN: u32 = 0x0201;
        const UP: u32 = 0x0202;
        if hwnd != self.receiver || !matches!(message, DOWN | UP) {
            return None;
        }
        if !self.pair.in_window(tick) {
            return None;
        }
        let valid = self.armed_at.elapsed() < Duration::from_secs(8)
            && contains(self.region, x, y)
            && ui::window_at(x, y) == self.receiver
            && self.still_valid();
        self.pair.advance(message == DOWN, valid)
    }

    pub(super) fn finish(self, passed: bool) {
        let _ = self.result.send(passed);
    }
}

fn contains(rect: Rect, x: i32, y: i32) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

fn window_rect(identity: &WindowIdentity) -> Option<Rect> {
    match snapshot_for_identity(identity).ok()?.frame {
        WindowFrame::Current(bounds) => Some(bounds.outer),
        WindowFrame::Minimized { .. } => None,
    }
}

fn former_toast_rect(handle: &tauri::AppHandle<tauri::Wry>) -> (Rect, f64) {
    let monitor = handle
        .primary_monitor()
        .ok()
        .flatten()
        .expect("主屏证据不足");
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    assert!(scale.is_finite() && scale > 0.0, "主屏缩放无效");
    let dip = |logical: f64| (logical * scale).round() as i32;
    let (width, height, margin) = (dip(320.0), dip(144.0), dip(12.0));
    let (work_w, work_h) = (area.size.width as i32, area.size.height as i32);
    assert!(work_w >= width + margin && work_h >= height + margin + dip(48.0));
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
    let (rect, scale) = former_toast_rect(handle);
    let extra = (48.0 * scale).round() as i32;
    let hwnd = ctx.create(
        0x0000_0080, // WS_EX_TOOLWINDOW：不参与生产业务窗适配。
        "BUTTON",
        "",
        0x8000_8000, // WS_POPUP | BS_FLAT：空白客户区能实际收到左键消息。
        rect.x,
        rect.y - extra,
        rect.width,
        rect.height + extra,
    );
    let identity = ui::owned_identity(hwnd).expect("对照窗核身失败");
    let initial = foreground();
    assert!(ctx.ui.show(hwnd, identity).is_some() && foreground() == initial);
    println!("请点击主屏右下角新出现的空白对照窗上部，之后等待本场景提示");
    phases::wait_foreground(ctx, hwnd);
    assert_eq!(ui::owned_identity(hwnd), Some(identity), "对照窗身份变化");
    hwnd
}

pub(super) fn run(
    ctx: &mut Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    baseline: usize,
    mode: Mode,
) {
    let lower = ui::owned_identity(baseline).expect("对照窗未核实");
    let (_, original) = ctx.create_target(Rect {
        x: 150,
        y: 150,
        width: 380,
        height: 280,
    });
    let (serial, _, _) = ctx.wait_new(original.identity);
    ctx.wait_adapted(serial);
    assert!(
        visible_rect(&original.identity).is_some_and(|r| {
            matches!(original.frame, WindowFrame::Current(before) if r != before.visible)
        }),
        "靶窗适配回读缺失"
    );
    ctx.require_quiet();
    let shown = ctx
        .runtime
        .auto_fit_toast_state_ipc()
        .expect("提示签发缺失");
    assert!(
        shown.phase == AutoFitToastPhase::Shown && shown.toast_seq == 1 && foreground() == baseline
    );
    assert!(
        ctx.runtime.undo_state_ipc().is_ok_and(|state| {
            state.phase == UndoPhase::Idle && state.history_depth == 1 && state.failed_count == 0
        }),
        "单卡场景没有恰好一组撤销记录"
    );

    match mode {
        Mode::Outside => outside(ctx, handle, baseline, lower, &shown.toast_id),
        Mode::Undo => undo(ctx, baseline, &shown.toast_id, original),
        Mode::Legacy => unreachable!(),
    }
}

fn outside(
    ctx: &mut Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    baseline: usize,
    lower: WindowIdentity,
    toast_id: &str,
) {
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
        assert!(
            Instant::now() < deadline && foreground() == baseline,
            "宿主收缩或焦点证据缺失"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    let lower_rect = window_rect(&lower).expect("对照窗矩形缺失");
    assert!(rect.x == former.x && rect.width == former.width);
    assert!(rect.y + rect.height == former.y + former.height);
    let region = Rect {
        height: rect.y - former.y,
        ..former
    };
    assert!(contains(lower_rect, region.x, region.y));
    assert!(contains(
        lower_rect,
        region.x + region.width - 1,
        region.y + region.height - 1
    ));
    ctx.require_quiet();
    assert!(
        ui::window_at(region.x + region.width / 2, region.y + region.height / 2) == baseline,
        "预期点位当前未命中自建对照窗"
    );
    let (result, received) = channel();
    let watch = ReceiptWatch {
        receiver: baseline,
        lower,
        lower_rect,
        toast_hwnd,
        toast,
        toast_rect: rect,
        region,
        armed_at: Instant::now(),
        pair: ReceiptPair::default(),
        result,
    };
    assert!(ctx.ui.watch(watch), "对照窗回执布防失败");
    println!("主屏缩放 {scale:.2}；宿主 {rect:?}；对照窗 {lower_rect:?}；预期点按区 {region:?}");
    println!("请立即在单卡正上方的预期区域按下并抬起左键");
    let deadline = Instant::now() + Duration::from_secs(8);
    let pair = loop {
        ctx.require_active();
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break false;
        };
        if foreground() != baseline || !is_visible(toast_hwnd) {
            break false;
        }
        match received.recv_timeout(left.min(Duration::from_millis(25))) {
            Ok(pair) => break pair && Instant::now() < deadline,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break false,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    ctx.require_active();
    let current = ctx.runtime.auto_fit_toast_state_ipc();
    ctx.check(
        "single_card_outside",
        pair && current
            .is_some_and(|s| s.toast_id == toast_id && s.phase == AutoFitToastPhase::Shown)
            && foreground() == baseline
            && is_visible(toast_hwnd)
            && window_rect(&toast) == Some(rect),
        "同一提示仍显示；对照窗在预期区收到按下和抬起，前台及宿主位置保持",
    );
}

fn undo(ctx: &mut Ctx, baseline: usize, toast_id: &str, original: WindowSnapshot) {
    println!("本轮仅验证另行授权的真实“撤销”按钮点击，请现在点击一次");
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut stable = 0;
    while Instant::now() < deadline && foreground() == baseline {
        ctx.require_active();
        if let Some(state) = ctx.runtime.auto_fit_toast_state_ipc() {
            if state.toast_id != toast_id {
                break;
            }
            let settled = ctx.runtime.undo_state_ipc().is_ok_and(|state| {
                state.phase == UndoPhase::Idle
                    && state.history_depth == 0
                    && state.failed_count == 0
                    && state.last_failure.is_none()
            });
            let restored = snapshot_for_identity(&original.identity).is_ok_and(|snapshot| {
                let same_frames = match (snapshot.frame, original.frame) {
                    (WindowFrame::Current(now), WindowFrame::Current(before)) => {
                        now.outer == before.outer && now.visible == before.visible
                    }
                    _ => false,
                };
                same_frames && snapshot.placement.show_cmd == original.placement.show_cmd
            });
            if settled && restored && state.phase == AutoFitToastPhase::Consumed {
                stable += 1;
            } else {
                stable = 0;
            }
            if stable == 3 {
                ctx.require_active();
                println!("记录到前端动作消费同一提示，靶窗可见框恢复；维持对照窗前台");
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    ctx.check(
        "single_card_undo",
        false,
        "缺当前提示消费、靶窗回读或前台保持证据",
    );
}
