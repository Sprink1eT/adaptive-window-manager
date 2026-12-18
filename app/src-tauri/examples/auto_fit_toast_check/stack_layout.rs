//! 只访问本场已核身的提示 WebView。期望身份只在文档内比较。
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use tauri::Manager;
use webview2_com::ExecuteScriptCompletedHandler;
use windows_core::PCWSTR;
use wm_core::frame_geometry::Rect;

use super::stack_gate::{self, LayoutDecision, Sample};
use super::ui;

pub(super) const ASSET_MARKER: &str = "__awmToastStackCheck";
const CALLBACK_MAX: Duration = Duration::from_millis(150);
static REQUEST: AtomicU32 = AtomicU32::new(1);

fn token() -> u64 {
    u64::from(REQUEST.fetch_add(1, Ordering::Relaxed))
}

fn mark(toast: &AutoFitToastSnapshot) -> (&str, &str, u64, u64) {
    (
        &toast.session_id,
        &toast.toast_id,
        toast.toast_seq,
        toast.revision,
    )
}

pub(super) struct Probe<'a> {
    pub(super) app: &'a tauri::AppHandle,
    pub(super) hwnd: usize,
    pub(super) host: Rect,
    pub(super) lower: usize,
    pub(super) scale: f64,
}

impl Probe<'_> {
    fn query<T: DeserializeOwned + Send + 'static>(
        &self,
        call: &str,
        deadline: Instant,
    ) -> Option<T> {
        let deadline = deadline.min(Instant::now() + CALLBACK_MAX);
        let view = self.app.get_webview_window("auto-fit-toast")?;
        if view.hwnd().ok()?.0 as usize != self.hwnd {
            return None;
        }
        let script = format!("globalThis.{ASSET_MARKER}?.{call} ?? null");
        let (send, reply) = channel();
        view.with_webview(move |platform| unsafe {
            if Instant::now() >= deadline {
                return;
            }
            let Ok(webview) = platform.controller().CoreWebView2() else {
                return;
            };
            let script: Vec<u16> = script.encode_utf16().chain(Some(0)).collect();
            let completed = ExecuteScriptCompletedHandler::create(Box::new(move |status, json| {
                let answer = status
                    .ok()
                    .and_then(|()| serde_json::from_str::<Option<T>>(&json).ok())
                    .flatten();
                let _ = send.send(answer);
                Ok(())
            }));
            let _ = webview.ExecuteScript(PCWSTR(script.as_ptr()), &completed);
        })
        .ok()?;
        let answer = reply
            .recv_timeout(deadline.checked_duration_since(Instant::now())?)
            .ok()??;
        (Instant::now() < deadline).then_some(answer)
    }

    pub(super) fn first_is_rendered(&self, old: &AutoFitToastSnapshot, deadline: Instant) -> bool {
        #[derive(Deserialize)]
        struct First {
            token: u64,
            #[serde(rename = "match")]
            matched: bool,
        }
        let token = token();
        let Ok(mark) = serde_json::to_string(&mark(old)) else {
            return false;
        };
        self.query::<First>(&format!("first({token},{mark})"), deadline)
            .is_some_and(|value| value.token == token && value.matched)
    }

    pub(super) fn sample(
        &self,
        old: &AutoFitToastSnapshot,
        current: &AutoFitToastSnapshot,
        deadline: Instant,
        undo_selected: bool,
    ) -> Option<LayoutDecision> {
        let start = Instant::now();
        let token = token();
        let marks = marks(old, current)?;
        let layout: Layout = self.query(&format!("measure({token},{marks})"), deadline)?;
        let host_matches = layout.matches_host(self.host, self.scale);
        let native_hit = layout.button_point.and_then(|point| self.hit(point)) == Some(self.hwnd);
        let evidence = Sample {
            token: layout.token,
            returned_at_ms: millis(start.elapsed()),
            cards: layout.cards,
            pending_revision: layout.pending_revision,
            complete: layout.complete,
            button_hit: layout.button_hit
                && layout.button_point.and_then(|point| self.hit(point)) == Some(self.hwnd),
            host_and_separation_valid: layout.matches_host(self.host, self.scale)
                && layout.separated,
            undo_selected,
            gap_lower_hit: !undo_selected
                && layout.gap_clear
                && self.hit(layout.gap) == Some(self.lower),
            pending_height: layout.pending_height,
            animating: layout.animating,
        };
        let remaining = millis(deadline.saturating_duration_since(start));
        let decision = stack_gate::decide_layout(Some(evidence), token, remaining);
        if let Some(code) = stack_gate::layout_failure(evidence, token, remaining) {
            println!(
                "OBSERVED stage=stack_layout_diagnostic code={code} host_height={} host_matches={host_matches} separated={} complete={} dom_button_hit={} native_button_hit={native_hit}",
                self.host.height, layout.separated, layout.complete, layout.button_hit
            );
        }
        if decision == LayoutDecision::PendingHeight {
            println!("OBSERVED stage=stack_layout_transition host_height={} viewport_short={} animating={}", self.host.height, layout.pending_height, layout.animating);
        }
        if decision == LayoutDecision::Ready {
            println!("OBSERVED stage=stack_dom older_shown_revision_matched=true older_superseded_role=true current_exact=true undo_hit=true");
            if undo_selected {
                println!("UNVERIFIED code=stack_gap_passthrough_not_tested_in_undo");
            }
            println!(
                "OBSERVED stage=stack_terminal older_terminal_seen={}",
                layout.terminal_seen
            );
        }
        Some(decision)
    }

    pub(super) fn arm(
        &self,
        old: &AutoFitToastSnapshot,
        current: &AutoFitToastSnapshot,
        layout_deadline: Instant,
        click_deadline: Instant,
    ) -> Option<u64> {
        let token = token();
        let marks = marks(old, current)?;
        let span = millis(click_deadline.checked_duration_since(Instant::now())?);
        let layout: Layout =
            self.query(&format!("arm({token},{marks},{span})"), layout_deadline)?;
        let native = layout.button_point.and_then(|point| self.hit(point)) == Some(self.hwnd);
        let matched = layout.matches_host(self.host, self.scale);
        if !(native && matched) {
            println!("OBSERVED stage=stack_arm_diagnostic host_matches={matched} native_button_hit={native}");
        }
        (layout.token == token
            && native
            && matched
            && layout.separated
            && layout.complete
            && layout.button_hit
            && !layout.pending_revision
            && !layout.pending_height
            && !layout.animating)
            .then_some(token)
    }

    pub(super) fn receipt(&self, token: u64, deadline: Instant) -> Option<stack_gate::Receipt> {
        let result: Click = self.query(&format!("read({token})"), deadline)?;
        Some(stack_gate::Receipt {
            token: result.token,
            down_ms: result.down_ms,
            down_revision: result.down_revision,
            down_shown: result.down_phase == Some(AutoFitToastPhase::Shown),
            up_ms: result.up_ms,
            invalid: result.invalid,
        })
    }

    fn hit(&self, point: [f64; 2]) -> Option<usize> {
        let [x, y] = point.map(|position| (position * self.scale).floor() as i32);
        if !(0..self.host.width).contains(&x) || !(0..self.host.height).contains(&y) {
            return None;
        }
        Some(ui::window_at(
            self.host.x.checked_add(x)?,
            self.host.y.checked_add(y)?,
        ))
    }
}

fn marks(old: &AutoFitToastSnapshot, current: &AutoFitToastSnapshot) -> Option<String> {
    Some(format!(
        "{},{}",
        serde_json::to_string(&mark(old)).ok()?,
        serde_json::to_string(&mark(current)).ok()?
    ))
}

fn millis(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    token: u64,
    cards: [[u32; 2]; 2],
    pending_revision: bool,
    separated: bool,
    pending_height: bool,
    animating: bool,
    terminal_seen: bool,
    viewport: [f64; 2],
    dpr: f64,
    gap: [f64; 2],
    gap_clear: bool,
    complete: bool,
    button_point: Option<[f64; 2]>,
    button_hit: bool,
}

impl Layout {
    fn matches_host(&self, host: Rect, scale: f64) -> bool {
        self.dpr == scale
            && (self.viewport[0] * scale - f64::from(host.width)).abs() <= 1.0
            && (self.viewport[1] * scale - f64::from(host.height)).abs() <= 1.0
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Click {
    token: u64,
    down_ms: Option<f64>,
    down_revision: Option<u64>,
    down_phase: Option<AutoFitToastPhase>,
    up_ms: Option<f64>,
    invalid: bool,
}
