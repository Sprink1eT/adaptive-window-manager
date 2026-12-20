//! 只访问本场已核身的提示 WebView。期望身份只在文档内比较。
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use tauri::Manager;
use webview2_com::ExecuteScriptCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, ICoreWebView2Controller3, COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS,
};
use windows_core::{Interface, PCWSTR};
use wm_core::frame_geometry::Rect;
use wm_win::window_snapshot::WindowIdentity;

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
    pub(super) identity: WindowIdentity,
    pub(super) host: Rect,
    pub(super) lower: usize,
    pub(super) scale: f64,
}

pub(super) struct Arm {
    pub(super) token: u64,
    pub(super) client: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NativeHit {
    Hit,
    Miss,
    Unverified,
}

impl NativeHit {
    fn as_str(self) -> &'static str {
        match self {
            Self::Hit => "true",
            Self::Miss => "false",
            Self::Unverified => "unverified",
        }
    }
}

impl std::fmt::Display for NativeHit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str((*self).as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CardCount {
    Zero,
    One,
    Many,
    Unverified,
}

impl CardCount {
    fn as_str(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Many => "many",
            Self::Unverified => "unverified",
        }
    }
}

impl std::fmt::Display for CardCount {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str((*self).as_str())
    }
}

#[derive(Clone, Copy)]
pub(super) struct SingleAttemptDiagnostic {
    pub(super) card_count: CardCount,
    pub(super) same_round: bool,
    pub(super) role: bool,
    pub(super) revision: bool,
    pub(super) unique_button: bool,
    pub(super) animating: bool,
    pub(super) card_complete: bool,
    pub(super) button_complete: bool,
    pub(super) client_match: bool,
    pub(super) dom_hit: bool,
    pub(super) native_hit: NativeHit,
    pub(super) host_identity: bool,
}

impl SingleAttemptDiagnostic {
    fn unverified(host_identity: bool) -> Self {
        Self {
            card_count: CardCount::Unverified,
            same_round: false,
            role: false,
            revision: false,
            unique_button: false,
            animating: false,
            card_complete: false,
            button_complete: false,
            client_match: false,
            dom_hit: false,
            native_hit: NativeHit::Unverified,
            host_identity,
        }
    }
}

impl Probe<'_> {
    pub(super) fn client(&self) -> Option<Rect> {
        let own =
            || ui::is_visible(self.hwnd) && ui::owned_identity(self.hwnd) == Some(self.identity);
        if !own() {
            return None;
        }
        let client = super::stack_draw::client_rect(self.hwnd)?;
        own().then_some(client)
    }

    pub(super) fn client_matches(&self, client: Rect) -> bool {
        self.client() == Some(client)
    }

    fn query<T: DeserializeOwned + Send + 'static>(
        &self,
        call: &str,
        deadline: Instant,
        client: Option<Rect>,
    ) -> Option<T> {
        let deadline = deadline.min(Instant::now() + CALLBACK_MAX);
        if client.is_some_and(|expected| !self.client_matches(expected)) {
            return None;
        }
        let view = self.app.get_webview_window("auto-fit-toast")?;
        if view.hwnd().ok()?.0 as usize != self.hwnd {
            return None;
        }
        let script = format!("globalThis.{ASSET_MARKER}?.{call} ?? null");
        let (send, reply) = channel();
        let (hwnd, identity) = (self.hwnd, self.identity);
        view.with_webview(move |platform| unsafe {
            if Instant::now() >= deadline || ui::owned_identity(hwnd) != Some(identity) {
                return;
            }
            let controller = platform.controller();
            if client.is_some_and(|expected| !owns_viewport(&controller, hwnd, identity, expected))
            {
                return;
            }
            let Ok(webview) = controller.CoreWebView2() else {
                return;
            };
            let script: Vec<u16> = script.encode_utf16().chain(Some(0)).collect();
            let completed = ExecuteScriptCompletedHandler::create(Box::new(move |status, json| {
                let valid = Instant::now() < deadline
                    && client.is_none_or(|expected| {
                        owns_viewport(&controller, hwnd, identity, expected)
                    });
                let answer = status
                    .ok()
                    .filter(|()| valid)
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
        (Instant::now() < deadline && client.is_none_or(|expected| self.client_matches(expected)))
            .then_some(answer)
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
        self.query::<First>(&format!("first({token},{mark})"), deadline, None)
            .is_some_and(|value| value.token == token && value.matched)
    }

    pub(super) fn first_ready(
        &self,
        shot: &AutoFitToastSnapshot,
        deadline: Instant,
    ) -> Option<(Rect, [f64; 4])> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct FirstReady {
            token: u64,
            card_rect: [f64; 4],
        }
        let token = token();
        let mark = serde_json::to_string(&mark(shot)).ok()?;
        let client = self.client()?;
        let (width, height, scale) = (client.width, client.height, self.scale);
        let reply = self.query::<FirstReady>(
            &format!("firstReady({token},{mark},[{width},{height},{scale}])"),
            deadline,
            Some(client),
        )?;
        (reply.token == token && cards_inside_client([reply.card_rect], client, scale))
            .then_some((client, reply.card_rect))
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
        let Some(client) = self.client() else {
            return StageEvidence::Reject("stack_client_unverified");
        };
        self.measurement(
            client,
            &format!("measure({token},{marks})"),
            token,
            deadline,
            undo_selected,
            false,
        )
    }

    fn measurement(
        &self,
        client: Rect,
        call: &str,
        token: u64,
        deadline: Instant,
        undo_selected: bool,
        arm: bool,
    ) -> StageEvidence<()> {
        let start = Instant::now();
        let layout = match self.query::<LayoutReply>(call, deadline, Some(client)) {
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
        let host_matches = layout.matches_host(client, self.scale);
        let viewport_short = layout.viewport_short(client, self.scale);
        let native_hit = layout
            .button_point
            .and_then(|point| self.hit(client, point))
            == Some(self.hwnd);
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
                && self.hit(client, layout.gap) == Some(self.lower),
            pending_height: compatible
                && !layout.ancestor_clipped
                && (layout.pending_height || viewport_short),
            animating: compatible && layout.animating,
        };
        let remaining = millis(deadline.saturating_duration_since(start));
        let failure = stack_gate::layout_failure(evidence, token, remaining);
        let decision = stack_gate::decide_layout(Some(evidence), token, remaining);
        let client_contains = layout.client_contains(client, self.scale);
        let reason = match decision {
            LayoutDecision::PendingHeight if evidence.animating => "stack_layout_animation",
            LayoutDecision::PendingHeight if viewport_short => "stack_layout_viewport_short",
            LayoutDecision::PendingHeight => "stack_layout_card_bottom_outside_viewport",
            LayoutDecision::PendingRevision => "stack_layout_current_revision_pending",
            LayoutDecision::Unverified => failure.unwrap_or("stack_layout_unverified"),
            LayoutDecision::Ready if !client_contains => "stack_cards_outside_client",
            LayoutDecision::Ready if arm && !layout.armed => "stack_arm_dom_rejected",
            LayoutDecision::Ready => "stack_layout_ready",
        };
        layout.log(
            client,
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
            LayoutDecision::Ready if !client_contains => StageEvidence::Reject(reason),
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
    ) -> StageEvidence<Arm> {
        let token = token();
        let Some((marks, remaining)) =
            marks(old, current).zip(click_deadline.checked_duration_since(Instant::now()))
        else {
            return StageEvidence::Reject("stack_arm_marks_or_deadline");
        };
        let Some(client) = self.client() else {
            return StageEvidence::Reject("stack_client_unverified");
        };
        let Ok(physical) = serde_json::to_string(&(client.width, client.height, self.scale)) else {
            return StageEvidence::Reject("stack_client_unverified");
        };
        match self.measurement(
            client,
            &format!("arm({token},{marks},{},{physical})", millis(remaining)),
            token,
            layout_deadline,
            true,
            true,
        ) {
            StageEvidence::Ready(()) => StageEvidence::Ready(Arm { token, client }),
            StageEvidence::Retry(reason) => StageEvidence::Retry(reason),
            StageEvidence::Reject(code) => StageEvidence::Reject(code),
        }
    }

    pub(super) fn open_after_draw(
        &self,
        token: u64,
        deadline: Instant,
        client: Rect,
    ) -> Option<u64> {
        self.query(
            &format!("{PRESENTATION_MARKER}({token})"),
            deadline,
            Some(client),
        )
    }

    pub(super) fn arm_single(
        &self,
        current: &AutoFitToastSnapshot,
        opening: bool,
        deadline: Instant,
    ) -> Option<Arm> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Single {
            token: u64,
            button_point: [f64; 2],
        }
        let token = token();
        let client = self.client()?;
        let mark = serde_json::to_string(&mark(current)).ok()?;
        let role = if opening { "failed" } else { "shown" };
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let (width, height, scale) = (client.width, client.height, self.scale);
        let call = format!(
            "armSingle({token},{mark},{role:?},{},[{width},{height},{scale}])",
            millis(remaining),
        );
        let reply: Single = self.query(&call, deadline, Some(client))?;
        (reply.token == token && self.hit(client, reply.button_point) == Some(self.hwnd))
            .then_some(Arm { token, client })
    }

    pub(super) fn diagnose_single_attempt(
        &self,
        current: &AutoFitToastSnapshot,
        opening: bool,
        deadline: Instant,
    ) -> SingleAttemptDiagnostic {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Reply {
            card_count: String,
            same_round: bool,
            role: bool,
            revision: bool,
            unique_button: bool,
            animating: bool,
            card_complete: bool,
            button_complete: bool,
            client_match: bool,
            dom_hit: bool,
            host_identity: bool,
            #[serde(default)]
            native_hit: Option<String>,
        }
        let host_identity = ui::owned_identity(self.hwnd) == Some(self.identity);
        let Some(client) = self.client() else {
            return SingleAttemptDiagnostic::unverified(host_identity);
        };
        let Ok(mark) = serde_json::to_string(&mark(current)) else {
            return SingleAttemptDiagnostic::unverified(host_identity);
        };
        let role = if opening { "failed" } else { "shown" };
        let Some(raw) = self.query::<Reply>(
            &format!(
                "diagnoseSingleAttempt({mark},{role:?},[{},{},{}],{host_identity})",
                client.width, client.height, self.scale,
            ),
            deadline,
            Some(client),
        ) else {
            return SingleAttemptDiagnostic::unverified(host_identity);
        };
        let card_count = match raw.card_count.as_str() {
            "zero" => CardCount::Zero,
            "one" => CardCount::One,
            "many" => CardCount::Many,
            _ => CardCount::Unverified,
        };
        let native_hit = match raw.native_hit.as_deref() {
            Some("true") => NativeHit::Hit,
            Some("false") => NativeHit::Miss,
            _ => NativeHit::Unverified,
        };
        SingleAttemptDiagnostic {
            card_count,
            same_round: raw.same_round,
            role: raw.role,
            revision: raw.revision,
            unique_button: raw.unique_button,
            animating: raw.animating,
            card_complete: raw.card_complete,
            button_complete: raw.button_complete,
            client_match: raw.client_match,
            dom_hit: raw.dom_hit,
            native_hit,
            host_identity: host_identity && raw.host_identity,
        }
    }

    pub(super) fn single_receipt(
        &self,
        token: u64,
        deadline: Instant,
        expected: &AutoFitToastSnapshot,
    ) -> Option<(stack_gate::Receipt, Option<f64>)> {
        // 正确抬起时 DOM 已按布防的客户区核验。后续产品消费可先调整宿主尺寸。
        let click: Click = self.query(&format!("read({token})"), deadline, None)?;
        let revision_ok = if expected.phase == AutoFitToastPhase::UndoFailed {
            click.down_revision == Some(expected.revision)
        } else {
            click
                .down_revision
                .is_some_and(|revision| revision >= expected.revision)
        };
        Some((
            stack_gate::Receipt {
                token: click.token,
                down_ms: click.down_ms,
                down_revision: click.down_revision,
                down_shown: revision_ok
                    && click.down_phase.as_deref()
                        == Some(if expected.phase == AutoFitToastPhase::UndoFailed {
                            "failed"
                        } else {
                            "shown"
                        }),
                up_ms: click.up_ms.filter(|_| click.dispatched == Some(true)),
                invalid: click.invalid,
            },
            click.dispatch_after_draw_ms,
        ))
    }

    pub(super) fn receipt(
        &self,
        token: u64,
        deadline: Instant,
        client: Rect,
    ) -> Option<stack_gate::Receipt> {
        let result: Click = self.query(&format!("read({token})"), deadline, Some(client))?;
        Some(stack_gate::Receipt {
            token: result.token,
            down_ms: result.down_ms,
            down_revision: result.down_revision,
            down_shown: result.down_phase.as_deref() == Some("shown"),
            up_ms: result.up_ms,
            invalid: result.invalid,
        })
    }

    fn hit(&self, client: Rect, point: [f64; 2]) -> Option<usize> {
        let [x, y] = point.map(|position| (position * self.scale).floor() as i32);
        if !(0..client.width).contains(&x) || !(0..client.height).contains(&y) {
            return None;
        }
        Some(ui::window_at(
            client.x.checked_add(x)?,
            client.y.checked_add(y)?,
        ))
    }
}

#[link(name = "user32")]
extern "system" {
    fn IsChild(parent: *mut std::ffi::c_void, candidate: *mut std::ffi::c_void) -> i32;
}

fn owns_viewport(
    controller: &ICoreWebView2Controller,
    hwnd: usize,
    identity: WindowIdentity,
    client: Rect,
) -> bool {
    if ui::owned_identity(hwnd) != Some(identity)
        || super::stack_draw::client_rect(hwnd) != Some(client)
    {
        return false;
    }
    let Ok(geometry) = controller.cast::<ICoreWebView2Controller3>() else {
        return false;
    };
    let mut mode = Default::default();
    let mut parent = Default::default();
    let mut bounds = Default::default();
    let mut zoom = 0.0;
    let read = unsafe {
        geometry.BoundsMode(&mut mode).is_ok()
            && controller.ParentWindow(&mut parent).is_ok()
            && controller.Bounds(&mut bounds).is_ok()
            && controller.ZoomFactor(&mut zoom).is_ok()
    };
    if !read
        || mode != COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS
        || zoom != 1.0
        || bounds.left != 0
        || bounds.top != 0
        || bounds.right != client.width
        || bounds.bottom != client.height
    {
        return false;
    }
    let known_parent =
        parent.0 as usize == hwnd || unsafe { IsChild(hwnd as *mut _, parent.0) != 0 };
    known_parent && super::stack_draw::client_rect(parent.0 as usize) == Some(client)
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
    button_point: Option<[f64; 2]>,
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

    fn client_contains(&self, client: Rect, scale: f64) -> bool {
        cards_inside_client(self.card_rects, client, scale)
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

fn cards_inside_client<const N: usize>(cards: [[f64; 4]; N], client: Rect, scale: f64) -> bool {
    if !scale.is_finite() || scale <= 0.0 || client.width <= 0 || client.height <= 0 {
        return false;
    }
    cards.iter().all(|edges| {
        let [left, top, right, bottom] = edges.map(|edge| edge * scale);
        left < right
            && top < bottom
            && within_client_axis(left, right, client.width)
            && within_client_axis(top, bottom, client.height)
    })
}

// Blink 的布局边经单精度坐标输出。允许一次 f32 相对尾差，
// 上限为 1/4096 物理像素，任何实际的整像素裁切都不在预算内。
fn within_client_axis(start: f64, end: f64, extent: i32) -> bool {
    let tail = |edge: f64| (edge.abs().max(1.0) * f64::from(f32::EPSILON)).min(1.0 / 4096.0);
    start.is_finite()
        && end.is_finite()
        && start >= -tail(start)
        && end <= f64::from(extent) + tail(end)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Click {
    token: u64,
    down_ms: Option<f64>,
    down_revision: Option<u64>,
    down_phase: Option<String>,
    up_ms: Option<f64>,
    invalid: bool,
    dispatched: Option<bool>,
    dispatch_after_draw_ms: Option<f64>,
}

#[cfg(test)]
mod client_edges_tests {
    use super::*;

    #[test]
    fn actual_105_tail_and_107_fit_but_106_crops() {
        let client = |height| Rect {
            x: 2050,
            y: 980,
            width: 480,
            height,
        };
        let edges = |bottom| [[0.0, 2.0, 320.0, 30.0], [0.0, 34.0, 320.0, bottom]];
        assert!(cards_inside_client(
            edges(70.00000381469727),
            client(105),
            1.5
        ));
        assert!(cards_inside_client(edges(107.0 / 1.5), client(107), 1.5));
        assert!(cards_inside_client(edges(106.0 / 1.5), client(106), 1.5));
        assert!(!cards_inside_client(edges(107.0 / 1.5), client(106), 1.5));
        assert!(!cards_inside_client(edges(106.125 / 1.5), client(106), 1.5));
    }

    #[test]
    fn either_card_can_cross_any_client_edge() {
        let client = Rect {
            x: -480,
            y: 20,
            width: 480,
            height: 105,
        };
        for card in 0..2 {
            for (edge, value) in [-0.1, -0.1, 320.1, 70.1].into_iter().enumerate() {
                let mut valid = [[0.0, 0.0, 320.0, 32.0], [0.0, 34.0, 320.0, 70.0]];
                valid[card][edge] = value;
                assert!(!cards_inside_client(valid, client, 1.5));
            }
        }
    }
}

#[cfg(test)]
mod native_hit_tests {
    use super::{CardCount, NativeHit};

    #[test]
    fn distinguishes_a_real_miss_from_missing_native_evidence() {
        assert_eq!(NativeHit::Hit.to_string(), "true");
        assert_eq!(NativeHit::Miss.to_string(), "false");
        assert_eq!(NativeHit::Unverified.to_string(), "unverified");
    }

    #[test]
    fn keeps_card_count_states_anonymous_and_explicit() {
        assert_eq!(CardCount::Zero.to_string(), "zero");
        assert_eq!(CardCount::One.to_string(), "one");
        assert_eq!(CardCount::Many.to_string(), "many");
        assert_eq!(CardCount::Unverified.to_string(), "unverified");
    }
}
