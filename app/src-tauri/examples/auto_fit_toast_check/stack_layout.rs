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

use super::stack_gate::{self, LayoutDecision, Sample, StageEvidence};
use super::ui;

pub(super) const ASSET_MARKER: &str = "__awmToastStackCheck";
pub(super) const PRESENTATION_MARKER: &str = "markDiagnosticPresentation";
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
    ) -> StageEvidence<()> {
        let token = token();
        let Some(marks) = marks(old, current) else {
            return StageEvidence::Reject("stack_layout_marks_unavailable");
        };
        self.measurement(
            &format!("measure({token},{marks})"),
            token,
            deadline,
            undo_selected,
            false,
        )
    }

    fn measurement(
        &self,
        call: &str,
        token: u64,
        deadline: Instant,
        undo_selected: bool,
        arm: bool,
    ) -> StageEvidence<()> {
        let start = Instant::now();
        let layout = match self.query::<LayoutReply>(call, deadline) {
            Some(LayoutReply::Measured(layout)) => layout,
            Some(LayoutReply::Rejected {
                failure: ArmFailure::CardCount,
            }) => {
                return StageEvidence::Reject("stack_arm_card_count");
            }
            None => {
                return StageEvidence::Reject(if arm {
                    "stack_arm_reply_missing_or_late"
                } else {
                    "stack_layout_sample_missing_or_late"
                })
            }
        };
        let host_matches = layout.matches_host(self.host, self.scale);
        let viewport_short = layout.viewport_short(self.host, self.scale);
        let native_hit = layout.button_point.and_then(|point| self.hit(point)) == Some(self.hwnd);
        let compatible = host_matches || viewport_short;
        let evidence = Sample {
            token: layout.token,
            returned_at_ms: millis(start.elapsed()),
            cards: layout.cards,
            pending_revision: layout.pending_revision,
            complete: layout.complete,
            button_hit: layout.button_hit && native_hit,
            host_and_separation_valid: compatible && layout.separated,
            undo_selected,
            gap_lower_hit: !undo_selected
                && layout.gap_clear
                && self.hit(layout.gap) == Some(self.lower),
            pending_height: compatible
                && !layout.ancestor_clipped
                && (layout.pending_height || viewport_short),
            animating: compatible && layout.animating,
        };
        let remaining = millis(deadline.saturating_duration_since(start));
        let failure = stack_gate::layout_failure(evidence, token, remaining);
        let decision = stack_gate::decide_layout(Some(evidence), token, remaining);
        let reason = match decision {
            LayoutDecision::PendingHeight if evidence.animating => "stack_layout_animation",
            LayoutDecision::PendingHeight if viewport_short => "stack_layout_viewport_short",
            LayoutDecision::PendingHeight => "stack_layout_card_bottom_outside_viewport",
            LayoutDecision::PendingRevision => "stack_layout_current_revision_pending",
            LayoutDecision::Unverified => failure.unwrap_or("stack_layout_unverified"),
            LayoutDecision::Ready if arm && !layout.armed => "stack_arm_dom_rejected",
            LayoutDecision::Ready => "stack_layout_ready",
        };
        layout.log(
            self.host,
            self.scale,
            Observation {
                arm,
                reason,
                host_matches,
                viewport_short,
                native_hit,
            },
        );
        if let Some(code) = failure {
            return StageEvidence::Reject(code);
        }
        match decision {
            LayoutDecision::Ready if arm && !layout.armed => {
                StageEvidence::Reject("stack_arm_dom_rejected")
            }
            LayoutDecision::Ready => {
                if !arm {
                    println!("OBSERVED stage=stack_dom older_shown_revision_matched=true older_superseded_role=true current_exact=true undo_hit=true");
                    println!(
                        "OBSERVED stage=stack_terminal older_terminal_seen={}",
                        layout.terminal_seen
                    );
                    if undo_selected {
                        println!("UNVERIFIED code=stack_gap_passthrough_not_tested_in_undo");
                    }
                }
                StageEvidence::Ready(())
            }
            LayoutDecision::PendingHeight | LayoutDecision::PendingRevision => {
                StageEvidence::Retry(reason)
            }
            LayoutDecision::Unverified => StageEvidence::Reject("stack_layout_unverified"),
        }
    }

    pub(super) fn arm(
        &self,
        old: &AutoFitToastSnapshot,
        current: &AutoFitToastSnapshot,
        layout_deadline: Instant,
        click_deadline: Instant,
    ) -> StageEvidence<u64> {
        let token = token();
        let Some((marks, remaining)) =
            marks(old, current).zip(click_deadline.checked_duration_since(Instant::now()))
        else {
            return StageEvidence::Reject("stack_arm_marks_or_deadline");
        };
        match self.measurement(
            &format!("arm({token},{marks},{})", millis(remaining)),
            token,
            layout_deadline,
            true,
            true,
        ) {
            StageEvidence::Ready(()) => StageEvidence::Ready(token),
            StageEvidence::Retry(reason) => StageEvidence::Retry(reason),
            StageEvidence::Reject(code) => StageEvidence::Reject(code),
        }
    }

    pub(super) fn open_after_draw(&self, token: u64, deadline: Instant) -> Option<u64> {
        self.query(&format!("{PRESENTATION_MARKER}({token})"), deadline)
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
#[serde(untagged)]
enum LayoutReply {
    Measured(Layout),
    Rejected { failure: ArmFailure },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ArmFailure {
    CardCount,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    token: u64,
    #[serde(default)]
    armed: bool,
    cards: [[u32; 2]; 2],
    pending_revision: bool,
    old_same_round: bool,
    current_same_round: bool,
    old_revision_matches: bool,
    current_revision_matches: bool,
    ancestor_clipped: bool,
    separated: bool,
    pending_height: bool,
    animating: bool,
    terminal_seen: bool,
    viewport: [f64; 2],
    card_rects: [[f64; 4]; 2],
    natural_height: Option<u32>,
    dpr: f64,
    gap: [f64; 2],
    gap_clear: bool,
    complete: bool,
    button_point: Option<[f64; 2]>,
    button_hit: bool,
}

struct Observation {
    arm: bool,
    reason: &'static str,
    host_matches: bool,
    viewport_short: bool,
    native_hit: bool,
}

impl Layout {
    fn log(&self, host: Rect, scale: f64, observation: Observation) {
        let Observation {
            arm,
            reason,
            host_matches,
            viewport_short,
            native_hit,
        } = observation;
        let [viewport_width, viewport_height] = self.viewport;
        let [old_rect, current_rect] = self.card_rects;
        let natural_height = self.natural_height;
        let computed_physical_height =
            natural_height.map(|logical| (f64::from(logical) * scale).ceil() as u32);
        println!(
            concat!("OBSERVED stage=stack_layout_diagnostic code={} arm={} armed={} ",
            "pending_height={} pending_revision={} animating={} viewport_short={} ",
            "old_same_round={} current_same_round={} old_revision_matches={} current_revision_matches={} ",
            "host_matches={} host={}x{} scale={} dpr={} viewport={:.4}x{:.4} ",
            "old_css_edges={:.4?} current_css_edges={:.4?} natural_logical_height={:?} computed_physical_height={:?} ",
            "ancestor_clipped={} separated={} complete={} dom_button_hit={} native_button_hit={}"),
            reason, arm, self.armed, self.pending_height, self.pending_revision, self.animating,
            viewport_short, self.old_same_round, self.current_same_round, self.old_revision_matches,
            self.current_revision_matches, host_matches, host.width, host.height, scale, self.dpr,
            viewport_width, viewport_height, old_rect, current_rect, natural_height,
            computed_physical_height, self.ancestor_clipped, self.separated, self.complete,
            self.button_hit, native_hit,
        );
    }

    fn matches_width(&self, host: Rect, scale: f64) -> bool {
        self.dpr == scale && (self.viewport[0] * scale - f64::from(host.width)).abs() <= 1.0
    }

    fn matches_host(&self, host: Rect, scale: f64) -> bool {
        self.matches_width(host, scale)
            && (self.viewport[1] * scale - f64::from(host.height)).abs() <= 1.0
    }

    fn viewport_short(&self, host: Rect, scale: f64) -> bool {
        self.matches_width(host, scale)
            && self.viewport[1] > 0.0
            && self.viewport[1] * scale + 1.0 < f64::from(host.height)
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
